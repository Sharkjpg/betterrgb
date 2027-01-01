//! HTTP API tests: token auth, Host-header guard and a few round trips through the engine.

use betterrgb_daemon::api::ApiServer;
use betterrgb_daemon::config::{BackendKind, Config};
use betterrgb_daemon::engine::{self, Engine, EngineOptions};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpStream;

fn http(port: u16, method: &str, path: &str, token: Option<&str>, host: Option<&str>, body: Option<Value>) -> (u16, Value) {
    let mut c = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let data = body.map(|b| b.to_string()).unwrap_or_default();
    let mut req = format!("{method} {path} HTTP/1.0\r\nHost: {}\r\nContent-Length: {}\r\n", host.map(String::from).unwrap_or(format!("127.0.0.1:{port}")), data.len());
    if let Some(t) = token {
        req.push_str(&format!("X-BetterRGB-Token: {t}\r\n"));
    }
    req.push_str("\r\n");
    req.push_str(&data);
    c.write_all(req.as_bytes()).unwrap();
    let mut resp = String::new();
    c.read_to_string(&mut resp).unwrap();
    let (head, body) = resp.split_once("\r\n\r\n").unwrap();
    let status = head.split_whitespace().nth(1).unwrap().parse().unwrap();
    (status, serde_json::from_str(body).unwrap_or(Value::Null))
}

#[test]
fn api_round_trip() {
    let presets = std::env::temp_dir().join(format!("brgb-api-{}", std::process::id()));
    std::fs::create_dir_all(&presets).unwrap();
    betterrgb_daemon::paths::seed_presets(&presets).unwrap();

    let (handle, rx) = engine::channel();
    let dir = presets.clone();
    let engine_thread = std::thread::spawn(move || {
        let cfg = Config { backend: BackendKind::Mock, ..Default::default() };
        Engine::new(cfg, EngineOptions { config_path: None, presets_dir: dir, force_fps: None }).unwrap().run(rx);
    });
    let api = ApiServer::bind(47900 + (std::process::id() % 50) as u16).unwrap();
    let port = api.port;
    let token = "test-token-123";
    let api_thread = api.spawn(handle.clone(), token.into());

    // ping needs no token
    let (s, v) = http(port, "GET", "/api/ping", None, None, None);
    assert_eq!((s, v["app"].as_str()), (200, Some("betterrgb")));
    // everything else does
    assert_eq!(http(port, "GET", "/api/status", None, None, None).0, 401);
    assert_eq!(http(port, "GET", "/api/status", Some("wrong"), None, None).0, 401);
    // DNS rebinding guard
    assert_eq!(http(port, "GET", "/api/status", Some(token), Some("evil.example:80"), None).0, 403);

    let (s, st) = http(port, "GET", "/api/status", Some(token), None, None);
    assert_eq!(s, 200);
    assert_eq!(st["active"]["id"], "cyber-blue-purple");

    let (s, presets_list) = http(port, "GET", "/api/presets", Some(token), None, None);
    assert_eq!(s, 200);
    // Seeding should expose every built-in preset, even as the shipped inventory grows.
    assert_eq!(presets_list.as_array().unwrap().len(), betterrgb_presets::BUILTIN_PRESETS.len());

    let (s, _) = http(port, "POST", "/api/active", Some(token), None, Some(json!({ "id": "plasma", "params": { "palette": "Ice" } })));
    assert_eq!(s, 200);
    let (_, st) = http(port, "GET", "/api/status", Some(token), None, None);
    assert_eq!(st["active"]["id"], "plasma");
    assert_eq!(st["active"]["params"]["palette"], "Ice");

    // Invalid parameter values are rejected or coerced, never crash the engine.
    let (s, _) = http(port, "PATCH", "/api/active/params", Some(token), None, Some(json!({ "speed": 999 })));
    assert!(s == 200 || s == 400);

    let (s, d) = http(port, "PATCH", "/api/devices/mock%3Agpu-bar", Some(token), None, Some(json!({ "fps_cap": 12, "brightness": 40 })));
    assert_eq!(s, 200, "{d}");
    let (_, devs) = http(port, "GET", "/api/devices", Some(token), None, None);
    let gpu = devs.as_array().unwrap().iter().find(|d| d["key"] == "mock:gpu-bar").unwrap();
    assert_eq!((gpu["fps_cap"].as_u64(), gpu["brightness"].as_u64()), (Some(12), Some(40)));

    let (s, prev) = http(port, "GET", "/api/previews?w=16&h=10&ids=fire,matrix", Some(token), None, None);
    assert_eq!(s, 200);
    assert_eq!(prev["frames"]["fire"].as_str().map(|s| s.len()), Some(16 * 10 * 3 / 3 * 4), "{prev}");
    // The UI sends the same request as a body.
    let (s, posted) = http(port, "POST", "/api/previews", Some(token), None, Some(json!({ "w": 16, "h": 10, "t": 1.5, "ids": ["fire", "matrix"] })));
    assert_eq!(s, 200);
    assert_eq!((posted["w"].as_u64(), posted["h"].as_u64()), (Some(16), Some(10)), "{posted}");
    assert_eq!(posted["frames"].as_object().map(|f| f.len()), Some(2), "{posted}");
    assert_eq!(posted["frames"]["fire"].as_str().map(|s| s.len()), Some(16 * 10 * 3 / 3 * 4), "{posted}");

    // Playlists: create, add a preset, play, delete.
    let (s, p) = http(port, "POST", "/api/playlists", Some(token), None, Some(json!({ "name": "Evening", "presets": ["fire"] })));
    assert_eq!(s, 200, "{p}");
    let path = format!("/api/playlists/{}", p["id"].as_str().unwrap());
    let (s, p) = http(port, "PATCH", &path, Some(token), None, Some(json!({ "add": ["candle"] })));
    assert_eq!((s, &p["presets"]), (200, &json!(["fire", "candle"])));
    assert_eq!(http(port, "POST", "/api/playlists", Some(token), None, Some(json!({ "name": "evening" }))).0, 400);
    let (s, v) = http(port, "POST", "/api/shuffle", Some(token), None, Some(json!({ "enabled": true, "mode": "playlist", "playlist": p["id"] })));
    assert_eq!((s, v["pool"].as_u64()), (200, Some(2)), "{v}");
    assert_eq!(http(port, "DELETE", &path, Some(token), None, None).0, 200);
    let (_, v) = http(port, "GET", "/api/playlists", Some(token), None, None);
    assert_eq!(v, json!([]));

    let (s, v) = http(port, "POST", "/api/studio/validate", Some(token), None, Some(json!({ "source": "return 1" })));
    assert_eq!(s, 200);
    assert_eq!(v["ok"], false);

    assert_eq!(http(port, "GET", "/api/nope", Some(token), None, None).0, 404);

    let (s, _) = http(port, "POST", "/api/shutdown", Some(token), None, None);
    assert_eq!(s, 200);
    engine_thread.join().unwrap();
    api.unblock();
    api_thread.join().unwrap();
}
