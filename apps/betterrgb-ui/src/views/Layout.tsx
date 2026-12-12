import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api, b64ToBytes, get, identify, paintRgb, type Layout, type LayoutItem, type Placement, type ShapeChoice, type Status } from "../api";
import { Btn, Panel, Switch } from "../components/ui";
import { ZoneWiring } from "../components/ZoneWiring";

const MIN_SCALE = 0.1;
const MAX_SCALE = 10;

/** One undo step: the placements of these items before the change. */
type Snap = { key: string; placement: Placement }[];

const MAX_HISTORY = 100;

const samePlacement = (a: Placement, b: Placement) =>
  a.x === b.x && a.y === b.y && a.rotation === b.rotation && a.scale_x === b.scale_x && a.scale_y === b.scale_y;

type Drag =
  | { mode: "move"; key: string; dx: number; dy: number }
  | { mode: "rotate"; key: string; cx: number; cy: number; start: number; base: number }
  /** Resize from an edge (one axis) or the corner (both axes, aspect kept). */
  | { mode: "scale"; key: string; axis: "x" | "y" | "xy"; base: Placement; startLx: number; startLy: number };

const SHAPES: { value: ShapeChoice | ""; label: string }[] = [
  { value: "", label: "As reported" },
  { value: "linear", label: "Strip" },
  { value: "ring", label: "Fan ring" },
  { value: "single", label: "Single LED" },
];

export default function LayoutView({ status }: { status: Status | null }) {
  const [layout, setLayout] = useState<Layout | null>(null);
  const [sel, setSel] = useState<string | null>(null);
  const [drag, setDrag] = useState<Drag | null>(null);
  const [lockAspect, setLockAspect] = useState(false);
  const [nameDraft, setNameDraft] = useState("");
  const svg = useRef<SVGSVGElement>(null);
  const colors = useRef<Uint8Array>(new Uint8Array());
  const [, setTick] = useState(0);
  const bg = useRef<HTMLCanvasElement>(null);
  const lastSend = useRef(0);
  const layoutRef = useRef<Layout | null>(null);
  layoutRef.current = layout;
  const undoStack = useRef<Snap[]>([]);
  const redoStack = useRef<Snap[]>([]);
  /** Placement of the item being dragged / slid, captured when the gesture starts. */
  const gesture = useRef<{ key: string; before: Placement } | null>(null);
  const [, setHistTick] = useState(0);

  const load = useCallback(() => get<Layout>("/api/layout").then(setLayout).catch(() => {}), []);
  useEffect(() => {
    load();
  }, [load, status?.devices]);

  // Live LED colors (~20 FPS) and a soft full-canvas preview of the active preset (~8 FPS).
  useEffect(() => {
    let stop = false;
    let lastColors: string | undefined;
    let lastPreview = -Infinity;
    const t0 = performance.now();
    const loop = async () => {
      while (!stop) {
        if (!document.hidden) {
          try {
            const f = await get<{ preset_time?: number; colors: string }>("/api/frame");
            if (stop) return;
            if (lastColors !== f.colors) {
              lastColors = f.colors;
              colors.current = b64ToBytes(f.colors);
              setTick((x) => x + 1);
            }
            const id = status?.active?.id;
            // Use the LED frame clock, even if Layout opened mid-sweep.
            const t = f.preset_time ?? (performance.now() - t0) / 1000;
            if (id && (t < lastPreview || t - lastPreview >= 0.125) && bg.current) {
              const r = await get<{ w: number; h: number; frames: Record<string, string> }>(
                `/api/previews?w=50&h=30&t=${t}&ids=${id}`,
              );
              if (stop || !bg.current) return;
              lastPreview = t;
              if (r.frames[id]) paintRgb(bg.current, b64ToBytes(r.frames[id]), r.w, r.h);
            }
          } catch {
            /* ignore */
          }
        }
        await new Promise((r) => setTimeout(r, 50));
      }
    };
    loop();
    return () => {
      stop = true;
    };
  }, [status?.active?.id]);

  const W = layout?.canvas.width ?? 1000;
  const H = layout?.canvas.height ?? 600;
  const items = layout?.items ?? [];
  const selItem = items.find((d) => d.key === sel) ?? null;

  useEffect(() => {
    setNameDraft(selItem?.zone_name ?? "");
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [selItem?.key, selItem?.zone_name]);

  const toSvg = (e: { clientX: number; clientY: number }) => {
    const s = svg.current!;
    const pt = s.createSVGPoint();
    pt.x = e.clientX;
    pt.y = e.clientY;
    const m = s.getScreenCTM();
    const p = m ? pt.matrixTransform(m.inverse()) : pt;
    return { x: p.x, y: p.y };
  };

  /** Pointer position in the item's own (unrotated) frame, relative to its center. */
  const toLocal = (p: { x: number; y: number }, pl: Placement) => {
    const a = (pl.rotation * Math.PI) / 180;
    const dx = p.x - pl.x;
    const dy = p.y - pl.y;
    return { lx: dx * Math.cos(a) + dy * Math.sin(a), ly: -dx * Math.sin(a) + dy * Math.cos(a) };
  };

  /** PATCH body for an item: whole devices own `placement`, split zones live under `zones`. */
  const itemPatch = (it: LayoutItem, body: Record<string, unknown>) =>
    it.zone === null ? body : { zones: { [it.zone]: body } };

  const sendItem = (it: LayoutItem, body: Record<string, unknown>) =>
    api("PATCH", `/api/devices/${encodeURIComponent(it.device_key)}`, itemPatch(it, body));

  const setPlacement = (key: string, pl: Placement, send: "throttle" | "now" = "throttle") => {
    const it = layout?.items.find((d) => d.key === key);
    if (!it) return;
    setLayout((l) => (l ? { ...l, items: l.items.map((d) => (d.key === key ? { ...d, placement: pl } : d)) } : l));
    const now = performance.now();
    if (send === "now" || now - lastSend.current > 60) {
      lastSend.current = now;
      sendItem(it, { placement: pl }).catch(() => {});
    }
  };

  const snapOf = (keys: string[]): Snap =>
    (layoutRef.current?.items ?? []).filter((i) => keys.includes(i.key)).map((i) => ({ key: i.key, placement: i.placement }));

  const pushUndo = (snap: Snap) => {
    if (!snap.length) return;
    undoStack.current = [...undoStack.current.slice(-(MAX_HISTORY - 1)), snap];
    redoStack.current = [];
    setHistTick((x) => x + 1);
  };

  const beginGesture = (key: string) => {
    const it = layoutRef.current?.items.find((d) => d.key === key);
    if (it && !gesture.current) gesture.current = { key, before: it.placement };
  };

  const endGesture = () => {
    const g = gesture.current;
    gesture.current = null;
    if (!g) return;
    const it = layoutRef.current?.items.find((d) => d.key === g.key);
    if (it && !samePlacement(it.placement, g.before)) pushUndo([{ key: g.key, placement: g.before }]);
  };

  /** One-shot change (buttons) that can be undone. */
  const applyPlacement = (key: string, pl: Placement) => {
    pushUndo(snapOf([key]));
    setPlacement(key, pl, "now");
  };

  /** Pops a step from one stack, pushes the current state onto the other, and applies it. */
  const travel = (from: React.MutableRefObject<Snap[]>, to: React.MutableRefObject<Snap[]>) => {
    if (drag) return;
    const snap = from.current.pop();
    if (!snap) return;
    const live = snap.filter((s) => layoutRef.current?.items.some((i) => i.key === s.key));
    to.current.push(snapOf(live.map((s) => s.key)));
    for (const s of live) setPlacement(s.key, s.placement, "now");
    if (live.length === 1) setSel(live[0].key);
    setHistTick((x) => x + 1);
  };
  const undo = () => travel(undoStack, redoStack);
  const redo = () => travel(redoStack, undoStack);

  const keys = useRef({ undo, redo });
  keys.current = { undo, redo };
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!(e.ctrlKey || e.metaKey) || e.altKey) return;
      const t = e.target as HTMLElement | null;
      // Leave text fields their own undo.
      if (t && (t.isContentEditable || t.tagName === "TEXTAREA" || (t.tagName === "INPUT" && (t as HTMLInputElement).type !== "range")))
        return;
      const k = e.key.toLowerCase();
      if (k === "z" && !e.shiftKey) {
        e.preventDefault();
        keys.current.undo();
      } else if (k === "y" || (k === "z" && e.shiftKey)) {
        e.preventDefault();
        keys.current.redo();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  /** Structural changes (split, shape, name) rebuild the items, so reload the layout. */
  const patchAndReload = async (deviceKey: string, body: object) => {
    await api("PATCH", `/api/devices/${encodeURIComponent(deviceKey)}`, body).catch(() => {});
    await load();
  };

  const onMove = (e: React.PointerEvent) => {
    if (!drag || !layout) return;
    const p = toSvg(e);
    const d = layout.items.find((x) => x.key === drag.key);
    if (!d) return;
    if (drag.mode === "move") {
      let x = Math.round(p.x - drag.dx);
      let y = Math.round(p.y - drag.dy);
      if (!e.altKey) {
        x = Math.round(x / 10) * 10;
        y = Math.round(y / 10) * 10;
      }
      setPlacement(d.key, { ...d.placement, x: clamp(x, 0, W), y: clamp(y, 0, H) });
    } else if (drag.mode === "rotate") {
      const a = (Math.atan2(p.y - drag.cy, p.x - drag.cx) * 180) / Math.PI;
      let r = drag.base + a - drag.start;
      if (!e.altKey) r = Math.round(r / 15) * 15;
      setPlacement(d.key, { ...d.placement, rotation: ((r % 360) + 360) % 360 });
    } else {
      const { lx, ly } = toLocal(p, drag.base);
      const fx = Math.abs(lx) / Math.max(1, Math.abs(drag.startLx));
      const fy = Math.abs(ly) / Math.max(1, Math.abs(drag.startLy));
      const snap = (v: number) => (e.altKey ? v : Math.round(v * 20) / 20);
      const sc = (v: number) => clamp(snap(v), MIN_SCALE, MAX_SCALE);
      let { scale_x, scale_y } = drag.base;
      if (drag.axis === "x") {
        scale_x = sc(drag.base.scale_x * fx);
        if (lockAspect) scale_y = sc(drag.base.scale_y * fx);
      } else if (drag.axis === "y") {
        scale_y = sc(drag.base.scale_y * fy);
        if (lockAspect) scale_x = sc(drag.base.scale_x * fy);
      } else {
        const f = Math.max(fx, fy);
        scale_x = sc(drag.base.scale_x * f);
        scale_y = sc(drag.base.scale_y * f);
      }
      setPlacement(d.key, { ...d.placement, scale_x, scale_y });
    }
  };

  const endDrag = () => {
    if (drag && layout) {
      const d = layout.items.find((x) => x.key === drag.key);
      if (d) setPlacement(d.key, d.placement, "now");
    }
    endGesture();
    setDrag(null);
  };

  const startScale = (e: React.PointerEvent, d: LayoutItem, axis: "x" | "y" | "xy") => {
    e.stopPropagation();
    svg.current?.setPointerCapture(e.pointerId);
    const { lx, ly } = toLocal(toSvg(e), d.placement);
    beginGesture(d.key);
    setDrag({ mode: "scale", key: d.key, axis, base: d.placement, startLx: lx, startLy: ly });
  };

  const rgbOf = (d: LayoutItem, i: number) => {
    const c = colors.current;
    const j = (d.offset + i) * 3;
    if (j + 2 >= c.length) return "rgb(40,44,60)";
    return `rgb(${c[j]},${c[j + 1]},${c[j + 2]})`;
  };

  const grid = useMemo(() => {
    const lines = [];
    for (let x = 0; x <= W; x += 50) lines.push(<line key={`x${x}`} x1={x} y1={0} x2={x} y2={H} />);
    for (let y = 0; y <= H; y += 50) lines.push(<line key={`y${y}`} x1={0} y1={y} x2={W} y2={y} />);
    return lines;
  }, [W, H]);

  /** Sets one scale axis from a slider, keeping the aspect ratio when locked. */
  const setScale = (it: LayoutItem, axis: "scale_x" | "scale_y", v: number, send: "throttle" | "now" = "throttle") => {
    const pl = it.placement;
    if (!lockAspect) return setPlacement(it.key, { ...pl, [axis]: v }, send);
    const f = v / Math.max(MIN_SCALE, pl[axis]);
    const other = axis === "scale_x" ? "scale_y" : "scale_x";
    setPlacement(it.key, { ...pl, [axis]: v, [other]: clamp(pl[other] * f, MIN_SCALE, MAX_SCALE) }, send);
  };

  const H_COLOR = "rgb(62,230,255)";

  return (
    <div className="flex h-full gap-4">
      <Panel className="relative flex min-w-0 flex-1 items-center justify-center overflow-hidden p-4">
        <div className="relative w-full" style={{ aspectRatio: `${W} / ${H}`, maxHeight: "100%" }}>
          <canvas ref={bg} className="absolute inset-0 h-full w-full rounded-xl opacity-25 blur-xl" />
          <svg
            ref={svg}
            viewBox={`0 0 ${W} ${H}`}
            className="absolute inset-0 h-full w-full rounded-xl border border-white/10 bg-black/30"
            onPointerMove={onMove}
            onPointerUp={endDrag}
            onPointerLeave={endDrag}
            onPointerDown={(e) => {
              if (e.target === svg.current) setSel(null);
            }}
            onDoubleClick={(e) => {
              if (e.target !== svg.current) return;
              const p = toSvg(e);
              api("POST", "/api/trigger", { x: p.x / W, y: p.y / H }).catch(() => {});
            }}
          >
            <g stroke="rgba(255,255,255,0.04)" strokeWidth={1}>
              {grid}
            </g>
            {/* The selected item is drawn last so it stays on top: it can be grabbed, scaled and
                rotated even where other devices overlap it. */}
            {(sel ? [...items.filter((i) => i.key !== sel), ...items.filter((i) => i.key === sel)] : items).map((d) => {
              const pl = d.placement;
              const isSel = d.key === sel;
              // Scale is applied to coordinates (not an SVG scale), so LEDs stay round when
              // the X and Y scale differ.
              const sx = pl.scale_x;
              const sy = pl.scale_y;
              const bw = d.bounds[0] * sx;
              const bh = d.bounds[1] * sy;
              const r = Math.min(12, Math.max(3.6, 2.2 * Math.min(sx, sy)));
              return (
                <g
                  key={d.key}
                  transform={`translate(${pl.x} ${pl.y}) rotate(${pl.rotation})`}
                  opacity={d.enabled ? 1 : 0.35}
                  className="cursor-move"
                  onPointerDown={(e) => {
                    e.stopPropagation();
                    (e.currentTarget.ownerSVGElement as SVGSVGElement).setPointerCapture(e.pointerId);
                    const p = toSvg(e);
                    setSel(d.key);
                    beginGesture(d.key);
                    setDrag({ mode: "move", key: d.key, dx: p.x - pl.x, dy: p.y - pl.y });
                  }}
                >
                  <rect
                    x={-bw / 2}
                    y={-bh / 2}
                    width={bw}
                    height={bh}
                    rx={8}
                    fill={isSel ? "rgba(62,230,255,0.07)" : "rgba(255,255,255,0.025)"}
                    stroke={isSel ? "rgba(62,230,255,0.8)" : "rgba(255,255,255,0.15)"}
                    strokeWidth={1.2}
                    strokeDasharray={isSel ? undefined : "4 3"}
                  />
                  {d.leds.map(([x, y], i) => (
                    <circle key={i} cx={x * sx} cy={y * sy} r={r} fill={rgbOf(d, i)} />
                  ))}
                  {/* LED 1 of the selected item, to check the wiring direction against Identify. */}
                  {isSel && d.leds.length > 1 && (
                    <circle cx={d.leds[0][0] * sx} cy={d.leds[0][1] * sy} r={r + 3} fill="none" stroke="rgb(52,211,153)" strokeWidth={1.5}>
                      <title>First LED</title>
                    </circle>
                  )}
                  {isSel && (
                    <>
                      {/* rotate */}
                      <line x1={0} y1={-bh / 2} x2={0} y2={-bh / 2 - 22} stroke="rgba(62,230,255,0.8)" strokeWidth={1.2} />
                      <circle
                        cx={0}
                        cy={-bh / 2 - 26}
                        r={6}
                        fill="#0b0f1c"
                        stroke={H_COLOR}
                        strokeWidth={1.5}
                        className="cursor-grab"
                        onPointerDown={(e) => {
                          e.stopPropagation();
                          (e.currentTarget.ownerSVGElement as SVGSVGElement).setPointerCapture(e.pointerId);
                          const p = toSvg(e);
                          beginGesture(d.key);
                          setDrag({
                            mode: "rotate",
                            key: d.key,
                            cx: pl.x,
                            cy: pl.y,
                            start: (Math.atan2(p.y - pl.y, p.x - pl.x) * 180) / Math.PI,
                            base: pl.rotation,
                          });
                        }}
                      />
                      {/* width (X scale) */}
                      <rect
                        x={bw / 2 - 4}
                        y={-9}
                        width={8}
                        height={18}
                        rx={3}
                        fill="#0b0f1c"
                        stroke={H_COLOR}
                        strokeWidth={1.5}
                        className="cursor-ew-resize"
                        onPointerDown={(e) => startScale(e, d, "x")}
                      >
                        <title>Drag to stretch along X</title>
                      </rect>
                      {/* height (Y scale) */}
                      <rect
                        x={-9}
                        y={bh / 2 - 4}
                        width={18}
                        height={8}
                        rx={3}
                        fill="#0b0f1c"
                        stroke={H_COLOR}
                        strokeWidth={1.5}
                        className="cursor-ns-resize"
                        onPointerDown={(e) => startScale(e, d, "y")}
                      >
                        <title>Drag to stretch along Y</title>
                      </rect>
                      {/* corner: both axes, aspect kept */}
                      <rect
                        x={bw / 2 - 6}
                        y={bh / 2 - 6}
                        width={12}
                        height={12}
                        rx={2}
                        fill={H_COLOR}
                        className="cursor-nwse-resize"
                        onPointerDown={(e) => startScale(e, d, "xy")}
                      >
                        <title>Drag to resize (keeps proportions)</title>
                      </rect>
                    </>
                  )}
                  <text
                    x={0}
                    y={bh / 2 + 16}
                    textAnchor="middle"
                    fontSize={11}
                    fill="rgba(226,232,240,0.7)"
                    transform={`rotate(${-pl.rotation} 0 ${bh / 2 + 16})`}
                  >
                    {d.name}
                  </text>
                </g>
              );
            })}
          </svg>
        </div>
        <div className="pointer-events-none absolute bottom-3 left-4 text-[11px] text-slate-500">
          Drag to move · top handle rotates · side/bottom handles stretch X/Y · corner resizes · Alt for free placement · Ctrl+Z undo ·
          double-click empty space to trigger reactive presets
        </div>
      </Panel>

      <Panel className="flex w-80 shrink-0 flex-col gap-4 overflow-y-auto p-4">
        <div className="flex items-center justify-between">
          <h2 className="font-semibold">Canvas</h2>
          <div className="flex gap-1">
            <Btn onClick={undo} disabled={!undoStack.current.length} title="Undo (Ctrl+Z)">
              Undo
            </Btn>
            <Btn onClick={redo} disabled={!redoStack.current.length} title="Redo (Ctrl+Y / Ctrl+Shift+Z)">
              Redo
            </Btn>
            <Btn
              onClick={async () => {
                const before = snapOf(items.map((i) => i.key));
                await api("POST", "/api/layout/auto");
                await load();
                pushUndo(before);
              }}
            >
              Auto-arrange
            </Btn>
          </div>
        </div>
        <div className="flex flex-col gap-3">
          {layout?.devices.map((dev) => {
            const devItems = items.filter((i) => i.device_key === dev.key);
            return (
              <div key={dev.key} className="flex flex-col gap-1">
                {dev.zones > 1 ? (
                  <div className="flex items-center justify-between gap-2 px-2 text-xs text-slate-400">
                    <span className="truncate" title={dev.name}>
                      {dev.name}
                    </span>
                    <span className="flex shrink-0 items-center gap-2" title="Place each channel / zone separately (LED hubs)">
                      Split
                      <Switch on={dev.split} label={`Split ${dev.name}`} onChange={(v) => patchAndReload(dev.key, { split: v })} />
                    </span>
                  </div>
                ) : null}
                {devItems.map((d) => (
                  <button
                    key={d.key}
                    onClick={() => setSel(d.key)}
                    className={`flex justify-between rounded-lg py-1.5 pr-2 text-left text-sm ${d.zone !== null ? "pl-5" : "pl-2"} ${d.key === sel ? "bg-white/10" : "hover:bg-white/5"} ${d.enabled ? "" : "text-slate-500"}`}
                  >
                    <span className="truncate">{d.name}</span>
                    <span className="text-xs text-slate-500">{d.leds.length}</span>
                  </button>
                ))}
              </div>
            );
          })}
        </div>
        {selItem && (
          <div className="flex flex-col gap-3 border-t border-white/5 pt-4">
            <div className="flex items-start justify-between gap-2">
              <div className="min-w-0">
                <h3 className="truncate text-sm font-medium">{selItem.name}</h3>
                {selItem.zone !== null && (
                  <div className="text-xs text-slate-500">
                    {selItem.zone} on {selItem.device_name}
                  </div>
                )}
              </div>
              <Btn
                onClick={() => identify(selItem.device_key, selItem.zone).catch(() => {})}
                title="Light only this item for 6 s: first LED green, last LED red. If the green LED is at the other end on the canvas, turn on Reverse."
              >
                Identify
              </Btn>
            </div>
            <div className="flex flex-col gap-1">
              <span className="text-xs text-slate-300">Wiring</span>
              <ZoneWiring
                deviceKey={selItem.device_key}
                zones={selItem.zones}
                identifying={status?.identify?.device === selItem.device_key ? status.identify.zone : undefined}
                onChanged={load}
              />
            </div>
            {selItem.zone !== null && (
              <>
                <label className="flex flex-col gap-1">
                  <span className="text-xs text-slate-300">Name</span>
                  <input
                    value={nameDraft}
                    placeholder={selItem.zone}
                    onChange={(e) => setNameDraft(e.target.value)}
                    onBlur={() => {
                      if ((nameDraft.trim() || null) !== selItem.zone_name)
                        patchAndReload(selItem.device_key, itemPatch(selItem, { name: nameDraft.trim() || null }));
                    }}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") (e.target as HTMLInputElement).blur();
                    }}
                    className="rounded-lg border border-white/10 bg-ink-800 px-2 py-1 text-sm"
                  />
                </label>
                <label className="flex flex-col gap-1">
                  <span className="text-xs text-slate-300">Shape</span>
                  <select
                    value={selItem.shape_override ?? ""}
                    onChange={(e) => patchAndReload(selItem.device_key, itemPatch(selItem, { shape: e.target.value || null }))}
                    className="rounded-lg border border-white/10 bg-ink-800 px-2 py-1 text-sm"
                  >
                    {SHAPES.map((s) => (
                      <option key={s.value} value={s.value}>
                        {s.label}
                        {s.value === "" && selItem.shape ? ` (${selItem.shape === "linear" ? "strip" : selItem.shape})` : ""}
                      </option>
                    ))}
                  </select>
                </label>
              </>
            )}
            {(
              [
                ["x", "X", 0, W, 1],
                ["y", "Y", 0, H, 1],
                ["rotation", "Rotation °", 0, 359, 1],
              ] as const
            ).map(([k, label, min, max, step]) => (
              <label key={k} className="flex flex-col gap-1">
                <span className="flex justify-between text-xs text-slate-300">
                  {label}
                  <span className="font-mono text-slate-400">{Number(selItem.placement[k]).toFixed(0)}</span>
                </span>
                <input
                  type="range"
                  min={min}
                  max={max}
                  step={step}
                  value={selItem.placement[k]}
                  onChange={(e) => setPlacement(selItem.key, { ...selItem.placement, [k]: Number(e.target.value) })}
                  onPointerDown={() => beginGesture(selItem.key)}
                  onPointerUp={() => {
                    setPlacement(selItem.key, selItem.placement, "now");
                    endGesture();
                  }}
                />
              </label>
            ))}
            {(
              [
                ["scale_x", "Scale X (width)"],
                ["scale_y", "Scale Y (height)"],
              ] as const
            ).map(([k, label]) => (
              <label key={k} className="flex flex-col gap-1">
                <span className="flex justify-between text-xs text-slate-300">
                  {label}
                  <span className="font-mono text-slate-400">{selItem.placement[k].toFixed(2)}</span>
                </span>
                <input
                  type="range"
                  min={0.2}
                  max={MAX_SCALE}
                  step={0.05}
                  value={selItem.placement[k]}
                  onChange={(e) => setScale(selItem, k, Number(e.target.value))}
                  onPointerDown={() => beginGesture(selItem.key)}
                  onPointerUp={() => {
                    setPlacement(selItem.key, selItem.placement, "now");
                    endGesture();
                  }}
                />
              </label>
            ))}
            <span className="flex items-center justify-between text-xs text-slate-300">
              Lock aspect ratio <Switch on={lockAspect} onChange={setLockAspect} label="Lock aspect ratio" />
            </span>
            <div className="flex flex-wrap gap-2">
              <Btn onClick={() => applyPlacement(selItem.key, { ...selItem.placement, rotation: (selItem.placement.rotation + 90) % 360 })}>
                Rotate 90°
              </Btn>
              <Btn
                onClick={() => {
                  const s = Math.max(selItem.placement.scale_x, selItem.placement.scale_y);
                  applyPlacement(selItem.key, { ...selItem.placement, scale_x: s, scale_y: s });
                }}
                title="Make X and Y scale equal"
              >
                Even out
              </Btn>
              <Btn onClick={() => applyPlacement(selItem.key, { ...selItem.placement, scale_x: 1, scale_y: 1, rotation: 0 })}>Reset</Btn>
            </div>
          </div>
        )}
        <div className="mt-auto border-t border-white/5 pt-3 text-xs text-slate-500">
          Presets see this canvas as x, y from 0 to 1. Place devices where they physically sit so effects flow across your whole setup.
          LED hubs are split into their channels so every fan and strip can be placed on its own.
        </div>
      </Panel>
    </div>
  );
}

function clamp(v: number, a: number, b: number) {
  return Math.max(a, Math.min(b, v));
}
