//! Local HTTP/JSON API for the UI and CLI.
//!
//! * Binds to 127.0.0.1 only.
//! * Every request must carry the per-run token from `daemon.json` (owner-readable only) in
//!   `X-BetterRGB-Token` (or `?token=`), so web pages in a browser cannot drive the daemon.
//! * Requests are handled on one small thread; anything touching the engine is executed on the
//!   engine thread through [`EngineHandle`].

use crate::canvas::CanvasSize;
use crate::engine::EngineHandle;
use betterrgb_presets::ParamMap;
use serde_json::{json, Value};
use std::io::Read;
use std::sync::Arc;
use tiny_http::{Header, Method, Request, Response, Server};

pub struct ApiServer {
    server: Arc<Server>,
    pub port: u16,
}

impl ApiServer {
    /// Binds `127.0.0.1:port`, trying the next 10 ports if it is busy.
    pub fn bind(port: u16) -> Result<ApiServer, String> {
        let mut last = String::new();
        for p in port..port.saturating_add(10) {
            match Server::http(("127.0.0.1", p)) {
                Ok(s) => return Ok(ApiServer { server: Arc::new(s), port: p }),
                Err(e) => last = e.to_string(),
            }
        }
        Err(format!("could not bind 127.0.0.1:{port}..{}: {last}", port + 9))
    }

    pub fn unblock(&self) {
        self.server.unblock();
    }

    pub fn spawn(&self, engine: EngineHandle, token: String) -> std::thread::JoinHandle<()> {
        let server = self.server.clone();
        let port = self.port;
        std::thread::Builder::new()
            .name("api".into())
            .stack_size(512 * 1024)
            .spawn(move || {
                for req in server.incoming_requests() {
                    handle(req, &engine, &token, port);
                }
            })
            .expect("spawn api thread")
    }
}

fn header(k: &str, v: &str) -> Header {
    Header::from_bytes(k.as_bytes(), v.as_bytes()).unwrap()
}

fn respond(req: Request, status: u16, body: Value) {
    let data = serde_json::to_vec(&body).unwrap_or_default();
    let resp = Response::from_data(data)
        .with_status_code(status)
        .with_header(header("Content-Type", "application/json"))
        .with_header(header("Cache-Control", "no-store"))
        .with_header(header("Access-Control-Allow-Origin", "*"))
        .with_header(header("Access-Control-Allow-Headers", "content-type, x-betterrgb-token"))
        .with_header(header("Access-Control-Allow-Methods", "GET, POST, PUT, PATCH, DELETE, OPTIONS"));
    let _ = req.respond(resp);
}

fn err(msg: impl Into<String>) -> Value {
    json!({ "error": msg.into() })
}

fn query(url: &str) -> Vec<(String, String)> {
    url.split_once('?')
        .map(|(_, q)| {
            q.split('&')
                .filter_map(|kv| {
                    let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
                    Some((k.to_string(), percent_decode(v)))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => {
                if let Ok(v) = u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("zz"), 16) {
                    out.push(v);
                    i += 3;
                    continue;
                }
                out.push(b'%');
            }
            b'+' => out.push(b' '),
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn q<'a>(qs: &'a [(String, String)], k: &str) -> Option<&'a str> {
    qs.iter().find(|(kk, _)| kk == k).map(|(_, v)| v.as_str())
}

fn handle(mut req: Request, engine: &EngineHandle, token: &str, port: u16) {
    if req.method() == &Method::Options {
        return respond(req, 204, Value::Null);
    }
    // DNS-rebinding guard: only accept our own host names.
    let host_ok = req
        .headers()
        .iter()
        .find(|h| h.field.equiv("Host"))
        .map(|h| {
            let v = h.value.as_str();
            v == format!("127.0.0.1:{port}") || v == format!("localhost:{port}")
        })
        .unwrap_or(true);
    let url = req.url().to_string();
    let qs = query(&url);
    let given = req
        .headers()
        .iter()
        .find(|h| h.field.equiv("X-BetterRGB-Token"))
        .map(|h| h.value.as_str().to_string())
        .or_else(|| q(&qs, "token").map(|s| s.to_string()));
    let path = url.split('?').next().unwrap_or("").trim_end_matches('/').to_string();
    if path == "/api/ping" {
        return respond(req, 200, json!({ "app": "betterrgb", "version": env!("CARGO_PKG_VERSION") }));
    }
    if !host_ok {
        return respond(req, 403, err("bad Host header"));
    }
    if given.as_deref() != Some(token) {
        return respond(req, 401, err("missing or wrong X-BetterRGB-Token (see daemon.json)"));
    }
    let mut body = String::new();
    if req.as_reader().take(512 * 1024 + 1).read_to_string(&mut body).is_err() || body.len() > 512 * 1024 {
        return respond(req, 413, err("body too large or not UTF-8"));
    }
    let json_body: Value = if body.trim().is_empty() { Value::Null } else {
        match serde_json::from_str(&body) {
            Ok(v) => v,
            Err(e) => return respond(req, 400, err(format!("invalid JSON: {e}"))),
        }
    };
    let method = req.method().clone();
    let segs: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    let (status, out) = route(&method, &segs, &qs, json_body, engine);
    respond(req, status, out);
}

fn ok_or(r: Option<Result<Value, String>>) -> (u16, Value) {
    match r {
        Some(Ok(v)) => (200, v),
        Some(Err(e)) => (400, err(e)),
        None => (503, err("engine is busy or stopped")),
    }
}

fn some(r: Option<Value>) -> (u16, Value) {
    match r {
        Some(v) => (200, v),
        None => (503, err("engine is busy or stopped")),
    }
}

fn route(m: &Method, segs: &[&str], qs: &[(String, String)], body: Value, e: &EngineHandle) -> (u16, Value) {
    use Method::*;
    let num = |k: &str, d: f64| q(qs, k).and_then(|v| v.parse::<f64>().ok()).unwrap_or(d);
    let params_from = |v: Option<&Value>| -> Result<Option<ParamMap>, String> {
        match v {
            None | Some(Value::Null) => Ok(None),
            Some(v) => serde_json::from_value(v.clone()).map(Some).map_err(|e| format!("params: {e}")),
        }
    };
    match (m, segs) {
        (Get, ["api", "status"]) => some(e.call(|e| e.status_json())),
        (Get, ["api", "devices"]) => some(e.call(|e| e.devices_json())),
        (Patch, ["api", "devices", key]) => {
            let key = percent_decode(key);
            ok_or(e.call(move |e| e.update_device(&key, &body)))
        }
        (Get, ["api", "layout"]) => some(e.call(|e| e.layout_json())),
        (Put, ["api", "layout", "canvas"]) => match serde_json::from_value::<CanvasSize>(body) {
            Ok(c) => some(e.call(move |e| e.set_canvas(c))),
            Err(x) => (400, err(x.to_string())),
        },
        (Post, ["api", "layout", "auto"]) => some(e.call(|e| e.auto_layout())),
        (Get, ["api", "frame"]) => some(e.call(|e| e.frame_json())),
        (Get, ["api", "presets"]) => some(e.call(|e| e.presets_json())),
        (Get, ["api", "presets", id, "source"]) => {
            let id = id.to_string();
            ok_or(e.call(move |e| e.preset_source(&id)))
        }
        (Put, ["api", "presets", id, "source"]) => {
            let id = id.to_string();
            let Some(src) = body.get("source").and_then(|s| s.as_str()).map(|s| s.to_string()) else {
                return (400, err("body must be {\"source\": \"...\"}"));
            };
            ok_or(e.call(move |e| e.save_preset(&id, &src)))
        }
        (Post, ["api", "presets", id, "favorite"]) => {
            let id = id.to_string();
            let fav = body.get("favorite").and_then(|f| f.as_bool()).unwrap_or(true);
            some(e.call(move |e| {
                e.set_favorite(&id, fav);
                json!({ "id": id, "favorite": fav })
            }))
        }
        (Post, ["api", "active"]) => {
            let Some(id) = body.get("id").and_then(|s| s.as_str()).map(|s| s.to_string()) else {
                return (400, err("body must be {\"id\": \"preset-id\"}"));
            };
            let params = match params_from(body.get("params")) {
                Ok(p) => p,
                Err(x) => return (400, err(x)),
            };
            // Picking a preset by hand ends random play.
            ok_or(e.call(move |e| {
                e.stop_shuffle();
                e.activate(&id, params).map(|_| e.status_json())
            }))
        }
        (Get, ["api", "shuffle"]) => some(e.call(|e| e.shuffle_json())),
        (Post, ["api", "shuffle"]) | (Put, ["api", "shuffle"]) => ok_or(e.call(move |e| e.set_shuffle(&body))),
        (Post, ["api", "shuffle", "next"]) => ok_or(e.call(|e| e.shuffle_skip())),
        (Get, ["api", "playlists"]) => some(e.call(|e| e.playlists_json())),
        (Post, ["api", "playlists"]) => ok_or(e.call(move |e| e.create_playlist(&body))),
        (Patch, ["api", "playlists", id]) => {
            let id = id.to_string();
            ok_or(e.call(move |e| e.update_playlist(&id, &body)))
        }
        (Delete, ["api", "playlists", id]) => {
            let id = id.to_string();
            ok_or(e.call(move |e| e.delete_playlist(&id)))
        }
        (Patch, ["api", "active", "params"]) => {
            let params = match params_from(Some(body.get("params").unwrap_or(&body))) {
                Ok(Some(p)) => p,
                Ok(None) => ParamMap::new(),
                Err(x) => return (400, err(x)),
            };
            ok_or(e.call(move |e| e.set_params(&params)))
        }
        (Post, ["api", "active", "reset"]) => ok_or(e.call(|e| e.reset_params())),
        (Post, ["api", "trigger"]) => {
            let x = body.get("x").and_then(|v| v.as_f64()).unwrap_or(0.5);
            let y = body.get("y").and_then(|v| v.as_f64()).unwrap_or(0.5);
            ok_or(e.call(move |e| e.trigger(x, y).map(|_| json!({ "ok": true }))))
        }
        (Get, ["api", "previews"]) => {
            let ids = q(qs, "ids").filter(|s| !s.is_empty()).map(|s| s.split(',').map(|x| x.to_string()).collect());
            let (w, h, t) = (num("w", 32.0) as u32, num("h", 18.0) as u32, num("t", 0.0));
            some(e.call(move |e| e.previews_json(ids, w, h, t)))
        }
        // The same with everything in the body. The UI polls this one: a new `t` in the URL every time would
        // need a new CORS preflight, and WebKit keeps each one in memory until the window closes.
        (Post, ["api", "previews"]) => {
            let ids = body
                .get("ids")
                .and_then(|v| v.as_array())
                .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect::<Vec<_>>())
                .filter(|ids| !ids.is_empty());
            let n = |k: &str, d: f64| body.get(k).and_then(|v| v.as_f64()).unwrap_or(d);
            let (w, h, t) = (n("w", 32.0) as u32, n("h", 18.0) as u32, n("t", 0.0));
            some(e.call(move |e| e.previews_json(ids, w, h, t)))
        }
        (Post, ["api", "studio", "compile"]) => {
            let src = body.get("source").and_then(|s| s.as_str()).unwrap_or("").to_string();
            let params = match params_from(body.get("params")) {
                Ok(p) => p,
                Err(x) => return (400, err(x)),
            };
            some(e.call(move |e| e.studio_compile(&src, params)))
        }
        (Post, ["api", "studio", "frame"]) => {
            let w = body.get("w").and_then(|v| v.as_u64()).unwrap_or(48) as u32;
            let h = body.get("h").and_then(|v| v.as_u64()).unwrap_or(27) as u32;
            let t = body.get("t").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let params = match params_from(body.get("params")) {
                Ok(p) => p,
                Err(x) => return (400, err(x)),
            };
            some(e.call(move |e| e.studio_frame(w, h, t, params)))
        }
        (Post, ["api", "studio", "validate"]) => {
            // Runs on the API thread with its own throw-away runtime: never blocks rendering.
            let src = body.get("source").and_then(|s| s.as_str()).unwrap_or("");
            let id = body.get("id").and_then(|s| s.as_str()).unwrap_or("studio");
            let rep = betterrgb_presets::validate_source(id, src, &Default::default());
            (200, serde_json::to_value(rep).unwrap_or(Value::Null))
        }
        (Get, ["api", "authoring"]) => (
            200,
            json!({ "template": betterrgb_presets::PRESET_TEMPLATE, "spec": betterrgb_presets::AUTHORING_SPEC, "categories": betterrgb_presets::CATEGORIES }),
        ),
        (Post, ["api", "settings"]) => ok_or(e.call(move |e| e.settings(&body))),
        (Post, ["api", "openrgb", "start"]) => ok_or(e.call(|e| e.start_server())),
        (Post, ["api", "resync"]) => ok_or(e.call(|e| e.resync())),
        (Post, ["api", "identify"]) => {
            let Some(key) = body.get("device").and_then(|s| s.as_str()).map(|s| s.to_string()) else {
                return (400, err("body must be {\"device\": \"key\", \"zone\": \"name\" (optional), \"seconds\": 6 (optional)}"));
            };
            let zone = body.get("zone").and_then(|s| s.as_str()).map(|s| s.to_string());
            let secs = body.get("seconds").and_then(|v| v.as_f64());
            ok_or(e.call(move |e| e.identify(&key, zone.as_deref(), secs)))
        }
        (Delete, ["api", "identify"]) | (Post, ["api", "identify", "stop"]) => some(e.call(|e| e.stop_identify())),
        (Post, ["api", "shutdown"]) => {
            e.send(|e| e.request_shutdown());
            (200, json!({ "ok": true }))
        }
        _ => (404, err("not found")),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn decode() {
        assert_eq!(super::percent_decode("a%20b+c%2"), "a b c%2");
        let q = super::query("/x?ids=a,b&t=1.5&token=abc");
        assert_eq!(super::q(&q, "t"), Some("1.5"));
        assert_eq!(super::q(&q, "ids"), Some("a,b"));
    }
}
