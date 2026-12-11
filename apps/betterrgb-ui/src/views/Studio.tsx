import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { EditorState } from "@codemirror/state";
import { EditorView, keymap, lineNumbers, highlightActiveLine, drawSelection } from "@codemirror/view";
import { defaultKeymap, history, historyKeymap, indentWithTab } from "@codemirror/commands";
import { StreamLanguage, bracketMatching, indentOnInput, syntaxHighlighting, HighlightStyle } from "@codemirror/language";
import { searchKeymap } from "@codemirror/search";
import { lua } from "@codemirror/legacy-modes/mode/lua";
import { tags as t } from "@lezer/highlight";
import {
  api,
  b64ToBytes,
  get,
  paintRgb,
  type Control,
  type ParamValue,
  type Params,
  type PresetError,
  type PresetInfo,
  type ValidationReport,
} from "../api";
import { Btn, Icon, Panel, ParamControls } from "../components/ui";

const highlight = HighlightStyle.define([
  { tag: t.keyword, color: "#c4b5fd" },
  { tag: [t.string, t.special(t.string)], color: "#86efac" },
  { tag: t.number, color: "#fcd34d" },
  { tag: t.comment, color: "#64748b", fontStyle: "italic" },
  { tag: [t.function(t.variableName), t.variableName], color: "#e2e8f0" },
  { tag: [t.bool, t.null, t.atom], color: "#f9a8d4" },
  { tag: t.operator, color: "#67e8f9" },
]);

type Compile =
  | { ok: true; meta: { name: string; category?: string; tags?: string[] }; controls: Control[]; params: Params; logs: string[] }
  | { ok: false; error: PresetError; logs: string[] };

const PW = 96;
const PH = 54;

export default function Studio({ initialId, refreshStatus }: { initialId: string | null; refreshStatus: () => void }) {
  const host = useRef<HTMLDivElement>(null);
  const view = useRef<EditorView | null>(null);
  const canvas = useRef<HTMLCanvasElement>(null);
  const [presets, setPresets] = useState<PresetInfo[]>([]);
  const [id, setId] = useState(initialId ?? "my-preset");
  const [compile, setCompile] = useState<Compile | null>(null);
  const [params, setParams] = useState<Params>({});
  const [perf, setPerf] = useState<{ us: number; ns: number } | null>(null);
  const [frameErr, setFrameErr] = useState<string | null>(null);
  const [logs, setLogs] = useState<string[]>([]);
  const [report, setReport] = useState<ValidationReport | null>(null);
  const [flash, setFlash] = useState<string | null>(null);
  const [dirty, setDirty] = useState(false);
  const paramsRef = useRef<Params>({});
  const compiledOk = compile?.ok === true;

  const say = (m: string) => {
    setFlash(m);
    setTimeout(() => setFlash((f) => (f === m ? null : f)), 2500);
  };

  const source = () => view.current?.state.doc.toString() ?? "";

  const runCompile = useCallback(async (src: string) => {
    try {
      const r = await api<Compile>("POST", "/api/studio/compile", { source: src, params: paramsRef.current });
      setCompile(r);
      if (r.ok) {
        paramsRef.current = r.params;
        setParams(r.params);
      }
      if (r.logs.length) setLogs((l) => [...l, ...r.logs].slice(-50));
    } catch (e) {
      setCompile({ ok: false, error: { kind: "syntax", message: String(e) }, logs: [] });
    }
  }, []);

  const compileSoon = useMemo(() => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    return (src: string) => {
      clearTimeout(timer);
      timer = setTimeout(() => runCompile(src), 350);
    };
  }, [runCompile]);

  const setDoc = useCallback(
    (text: string) => {
      const v = view.current;
      if (!v) return;
      v.dispatch({ changes: { from: 0, to: v.state.doc.length, insert: text } });
      setDirty(false);
      setReport(null);
      paramsRef.current = {};
      runCompile(text);
    },
    [runCompile],
  );

  // Editor setup (once).
  useEffect(() => {
    if (!host.current) return;
    const v = new EditorView({
      parent: host.current,
      state: EditorState.create({
        doc: "",
        extensions: [
          lineNumbers(),
          history(),
          drawSelection(),
          highlightActiveLine(),
          bracketMatching(),
          indentOnInput(),
          StreamLanguage.define(lua),
          syntaxHighlighting(highlight),
          keymap.of([indentWithTab, ...defaultKeymap, ...historyKeymap, ...searchKeymap]),
          EditorView.updateListener.of((u) => {
            if (u.docChanged) {
              setDirty(true);
              compileSoon(u.state.doc.toString());
            }
          }),
          EditorView.theme({ "&": { height: "100%" } }, { dark: true }),
        ],
      }),
    });
    view.current = v;
    return () => {
      v.destroy();
      view.current = null;
    };
  }, [compileSoon]);

  // Load the preset list and the first document.
  useEffect(() => {
    get<PresetInfo[]>("/api/presets").then(setPresets).catch(() => {});
    if (initialId) openPreset(initialId);
    else newFromTemplate();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const openPreset = async (pid: string) => {
    try {
      const r = await get<{ id: string; source: string }>(`/api/presets/${encodeURIComponent(pid)}/source`);
      setId(pid);
      setDoc(r.source);
    } catch (e) {
      say(`Couldn't open ${pid}: ${e}`);
    }
  };

  const newFromTemplate = async () => {
    try {
      const r = await get<{ template: string }>("/api/authoring");
      setId(uniqueId("my-preset"));
      setDoc(r.template);
    } catch (e) {
      say(String(e));
    }
  };

  const uniqueId = (base: string) => {
    const ids = new Set(presets.map((p) => p.id));
    if (!ids.has(base)) return base;
    for (let i = 2; ; i++) if (!ids.has(`${base}-${i}`)) return `${base}-${i}`;
  };

  // Live preview loop (~20 fps) while a compiled module exists and the page is visible.
  useEffect(() => {
    if (!compiledOk) return;
    let alive = true;
    let busy = false;
    const t0 = performance.now();
    const tick = async () => {
      if (!alive || busy || document.hidden) return;
      busy = true;
      try {
        const r = await api<
          { ok: true; w: number; h: number; frame: string; render_us: number; per_led_ns: number; logs: string[] } | { ok: false; error: PresetError; logs?: string[] }
        >("POST", "/api/studio/frame", { w: PW, h: PH, t: (performance.now() - t0) / 1000 });
        if (!alive) return;
        if (r.ok) {
          if (canvas.current) paintRgb(canvas.current, b64ToBytes(r.frame), r.w, r.h);
          setPerf((p) => (p && Math.abs(p.us - r.render_us) < 3 ? p : { us: r.render_us, ns: r.per_led_ns }));
          setFrameErr(null);
        } else {
          setFrameErr(`${r.error.kind}: ${r.error.message}`);
        }
        if (r.logs?.length) setLogs((l) => [...l, ...(r.logs ?? [])].slice(-50));
      } catch {
        /* daemon briefly unavailable */
      } finally {
        busy = false;
      }
    };
    const timer = setInterval(tick, 50);
    return () => {
      alive = false;
      clearInterval(timer);
    };
  }, [compiledOk, compile]);

  const onParam = (k: string, v: ParamValue) => {
    const next = { ...paramsRef.current, [k]: v };
    paramsRef.current = next;
    setParams(next);
    api("POST", "/api/studio/frame", { w: PW, h: PH, t: 0, params: { [k]: v } }).catch(() => {});
  };

  const save = async () => {
    if (!/^[a-z0-9_-]{1,48}$/.test(id)) {
      say("Use 1-48 lowercase letters, digits, - or _ for the file name.");
      return;
    }
    try {
      const r = await api<{ path: string; loaded: boolean; error: PresetError | null }>(
        "PUT",
        `/api/presets/${encodeURIComponent(id)}/source`,
        { source: source() },
      );
      setDirty(false);
      say(r.loaded ? `Saved to ${r.path}` : `Saved, but it doesn't load yet: ${r.error?.message ?? ""}`);
      get<PresetInfo[]>("/api/presets").then(setPresets).catch(() => {});
      refreshStatus();
    } catch (e) {
      say(`Save failed: ${e}`);
    }
  };

  const applyToRig = async () => {
    await save();
    await api("POST", "/api/active", { id, params: paramsRef.current }).catch((e) => say(String(e)));
    refreshStatus();
  };

  const validate = async () => {
    setReport(null);
    try {
      setReport(await api<ValidationReport>("POST", "/api/studio/validate", { id, source: source() }));
    } catch (e) {
      say(String(e));
    }
  };

  const copyPrompt = async () => {
    try {
      const a = await get<{ template: string; spec: string; categories: string[] }>("/api/authoring");
      const text = aiPrompt(a.spec, a.template, a.categories);
      try {
        await navigator.clipboard.writeText(text);
      } catch {
        const ta = document.createElement("textarea");
        ta.value = text;
        document.body.appendChild(ta);
        ta.select();
        document.execCommand("copy");
        ta.remove();
      }
      say("AI prompt template copied. Paste it into any chat assistant and describe your effect.");
    } catch (e) {
      say(String(e));
    }
  };

  const err = compile && !compile.ok ? compile.error : null;
  const controls = compile?.ok ? compile.controls : [];

  return (
    <div className="flex h-full gap-4">
      <div className="flex min-w-0 flex-1 flex-col gap-3">
        <Panel className="flex flex-wrap items-center gap-2 p-2">
          <select
            value=""
            onChange={(e) => e.target.value && openPreset(e.target.value)}
            className="rounded-lg border border-white/10 bg-ink-800 px-2 py-1.5 text-sm"
            aria-label="Open preset"
          >
            <option value="">Open preset…</option>
            {presets.map((p) => (
              <option key={p.id} value={p.id}>
                {p.name}
              </option>
            ))}
          </select>
          <Btn onClick={newFromTemplate}>
            <Icon name="plus" className="h-4 w-4" /> New
          </Btn>
          <span className="ml-2 text-xs text-slate-400">presets/</span>
          <input
            value={id}
            onChange={(e) => setId(e.target.value.toLowerCase())}
            className="w-44 rounded-lg border border-white/10 bg-ink-800 px-2 py-1.5 font-mono text-sm"
            aria-label="File name"
          />
          <span className="text-xs text-slate-400">.lua{dirty ? " · unsaved" : ""}</span>
          <div className="ml-auto flex gap-2">
            <Btn onClick={copyPrompt} title="Copy a prompt that teaches an AI assistant the preset format">
              <Icon name="wand" className="h-4 w-4" /> Copy AI Prompt Template
            </Btn>
            <Btn onClick={validate}>
              <Icon name="check" className="h-4 w-4" /> Validate
            </Btn>
            <Btn onClick={save}>
              <Icon name="save" className="h-4 w-4" /> Save
            </Btn>
            <Btn kind="primary" onClick={applyToRig} disabled={!compiledOk}>
              <Icon name="play" className="h-4 w-4" /> Save & apply
            </Btn>
          </div>
        </Panel>
        <Panel className="min-h-0 flex-1 overflow-hidden">
          <div ref={host} className="h-full" />
        </Panel>
        {(err || frameErr) && (
          <div className="rounded-xl border border-rose-400/30 bg-rose-500/10 px-3 py-2 font-mono text-xs text-rose-200">
            {err ? `${err.kind}: ${err.message}` : frameErr}
          </div>
        )}
        {flash && <div className="rounded-xl bg-cyan-400/10 px-3 py-2 text-xs text-cyan-100">{flash}</div>}
      </div>

      <div className="flex w-[360px] shrink-0 flex-col gap-3 overflow-y-auto">
        <Panel className="p-3">
          <canvas ref={canvas} width={PW} height={PH} className="aspect-video w-full rounded-xl bg-black [image-rendering:pixelated]" />
          <div className="mt-2 flex justify-between text-xs text-slate-400">
            <span>{compile?.ok ? compile.meta.name : "Not compiled"}</span>
            <span className="font-mono">
              {perf ? `${perf.ns.toFixed(0)} ns/LED · ~${((perf.ns * 500) / 1000).toFixed(0)} µs per 500 LEDs` : ""}
            </span>
          </div>
        </Panel>
        <Panel className="p-4">
          <h3 className="mb-3 text-sm font-semibold">Controls</h3>
          <ParamControls controls={controls} params={params} onChange={onParam} />
        </Panel>
        {report && (
          <Panel className="p-4 text-xs">
            <h3 className={`mb-2 text-sm font-semibold ${report.ok ? "text-emerald-300" : "text-rose-300"}`}>
              {report.ok ? "Passes validation" : "Fails validation"}
            </h3>
            {report.bench && (
              <p className="mb-2 text-slate-300">
                {report.bench.leds} LEDs: mean {report.bench.mean_us.toFixed(0)} µs, p99 {report.bench.p99_us.toFixed(0)} µs (budget{" "}
                {report.bench.budget_us.toFixed(0)} µs)
              </p>
            )}
            {report.errors.map((e, i) => (
              <p key={`e${i}`} className="text-rose-200">
                ✗ {e}
              </p>
            ))}
            {report.warnings.map((w, i) => (
              <p key={`w${i}`} className="text-amber-200">
                ! {w}
              </p>
            ))}
          </Panel>
        )}
        <Panel className="min-h-24 p-4">
          <div className="mb-2 flex items-center justify-between">
            <h3 className="text-sm font-semibold">Log</h3>
            <button className="text-xs text-slate-400 hover:text-slate-200" onClick={() => setLogs([])}>
              Clear
            </button>
          </div>
          <pre className="max-h-48 overflow-y-auto whitespace-pre-wrap font-mono text-[11px] text-slate-400">
            {logs.length ? logs.join("\n") : "print() output appears here."}
          </pre>
        </Panel>
      </div>
    </div>
  );
}

function aiPrompt(spec: string, template: string, categories: string[]) {
  return `You are writing a lighting effect ("preset") for BetterRGB, an open-source RGB lighting app.
Follow the specification below exactly. Reply with ONE complete .lua file and nothing else.

## What I want
<describe the effect here: colors, motion, speed, mood, which controls you want>

## Rules that matter most
- render(x, y, t, params, state) returns r, g, b in 0..1. x and y are normalized canvas coordinates (0..1, y down), t is seconds.
- It runs for every LED every frame: no table allocation, string building or print inside render. Precompute in update(t, params, state).
- Must render 500 LEDs in under 0.5 ms total. No io/os/require/network; only math, string, table and the brgb helpers.
- Category must be one of: ${categories.join(", ")}.
- Expose useful settings as typed controls (color, slider, toggle, dropdown) with sensible defaults.

## Specification
${spec}

## Starting template
\`\`\`lua
${template}
\`\`\`

After I save it, I will check it with: betterrgb-cli validate-preset <file>
`;
}
