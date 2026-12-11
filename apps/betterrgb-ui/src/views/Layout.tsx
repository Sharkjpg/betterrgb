import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api, b64ToBytes, get, paintRgb, type Layout, type LayoutDevice, type Placement, type Status } from "../api";
import { Btn, Panel } from "../components/ui";

type Drag =
  | { mode: "move"; key: string; dx: number; dy: number }
  | { mode: "rotate"; key: string; cx: number; cy: number; start: number; base: number };

export default function LayoutView({ status }: { status: Status | null }) {
  const [layout, setLayout] = useState<Layout | null>(null);
  const [sel, setSel] = useState<string | null>(null);
  const [drag, setDrag] = useState<Drag | null>(null);
  const svg = useRef<SVGSVGElement>(null);
  const colors = useRef<Uint8Array>(new Uint8Array());
  const [, setTick] = useState(0);
  const bg = useRef<HTMLCanvasElement>(null);
  const lastSend = useRef(0);

  const load = useCallback(() => get<Layout>("/api/layout").then(setLayout).catch(() => {}), []);
  useEffect(() => {
    load();
  }, [load, status?.devices]);

  // Live LED colors (~20 FPS) and a soft full-canvas preview of the active preset (~8 FPS).
  useEffect(() => {
    let stop = false;
    let n = 0;
    const t0 = performance.now();
    const loop = async () => {
      while (!stop) {
        if (!document.hidden) {
          try {
            const f = await get<{ seq: number; colors: string }>("/api/frame");
            colors.current = b64ToBytes(f.colors);
            setTick((x) => x + 1);
            const id = status?.active?.id;
            if (id && n++ % 3 === 0 && bg.current) {
              const r = await get<{ w: number; h: number; frames: Record<string, string> }>(
                `/api/previews?w=50&h=30&t=${((performance.now() - t0) / 1000).toFixed(3)}&ids=${id}`,
              );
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

  const toSvg = (e: { clientX: number; clientY: number }) => {
    const s = svg.current!;
    const pt = s.createSVGPoint();
    pt.x = e.clientX;
    pt.y = e.clientY;
    const m = s.getScreenCTM();
    const p = m ? pt.matrixTransform(m.inverse()) : pt;
    return { x: p.x, y: p.y };
  };

  const setPlacement = (key: string, pl: Placement, send: "throttle" | "now" = "throttle") => {
    setLayout((l) => (l ? { ...l, devices: l.devices.map((d) => (d.key === key ? { ...d, placement: pl } : d)) } : l));
    const now = performance.now();
    if (send === "now" || now - lastSend.current > 60) {
      lastSend.current = now;
      api("PATCH", `/api/devices/${encodeURIComponent(key)}`, { placement: pl }).catch(() => {});
    }
  };

  const onMove = (e: React.PointerEvent) => {
    if (!drag || !layout) return;
    const p = toSvg(e);
    const d = layout.devices.find((x) => x.key === drag.key);
    if (!d) return;
    if (drag.mode === "move") {
      let x = Math.round(p.x - drag.dx);
      let y = Math.round(p.y - drag.dy);
      if (!e.altKey) {
        x = Math.round(x / 10) * 10;
        y = Math.round(y / 10) * 10;
      }
      setPlacement(d.key, { ...d.placement, x: clamp(x, 0, W), y: clamp(y, 0, H) });
    } else {
      const a = (Math.atan2(p.y - drag.cy, p.x - drag.cx) * 180) / Math.PI;
      let r = drag.base + a - drag.start;
      if (!e.altKey) r = Math.round(r / 15) * 15;
      setPlacement(d.key, { ...d.placement, rotation: ((r % 360) + 360) % 360 });
    }
  };

  const endDrag = () => {
    if (drag && layout) {
      const d = layout.devices.find((x) => x.key === drag.key);
      if (d) setPlacement(d.key, d.placement, "now");
    }
    setDrag(null);
  };

  const selDev = layout?.devices.find((d) => d.key === sel) ?? null;
  const rgbOf = (d: LayoutDevice, i: number) => {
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
            {layout?.devices.map((d) => {
              const pl = d.placement;
              const isSel = d.key === sel;
              const [bw, bh] = d.bounds;
              const r = Math.max(2.2, 3.6 / Math.max(0.5, pl.scale));
              return (
                <g
                  key={d.key}
                  transform={`translate(${pl.x} ${pl.y}) rotate(${pl.rotation}) scale(${pl.scale})`}
                  opacity={d.enabled ? 1 : 0.35}
                  className="cursor-move"
                  onPointerDown={(e) => {
                    e.stopPropagation();
                    (e.currentTarget.ownerSVGElement as SVGSVGElement).setPointerCapture(e.pointerId);
                    const p = toSvg(e);
                    setSel(d.key);
                    setDrag({ mode: "move", key: d.key, dx: p.x - pl.x, dy: p.y - pl.y });
                  }}
                >
                  <rect
                    x={-bw / 2}
                    y={-bh / 2}
                    width={bw}
                    height={bh}
                    rx={8 / pl.scale}
                    fill={isSel ? "rgba(62,230,255,0.07)" : "rgba(255,255,255,0.025)"}
                    stroke={isSel ? "rgba(62,230,255,0.8)" : "rgba(255,255,255,0.15)"}
                    strokeWidth={1.2 / pl.scale}
                    strokeDasharray={isSel ? undefined : `${4 / pl.scale} ${3 / pl.scale}`}
                  />
                  {d.leds.map(([x, y], i) => (
                    <circle key={i} cx={x} cy={y} r={r} fill={rgbOf(d, i)} />
                  ))}
                  {isSel && (
                    <>
                      <line x1={0} y1={-bh / 2} x2={0} y2={-bh / 2 - 22 / pl.scale} stroke="rgba(62,230,255,0.8)" strokeWidth={1.2 / pl.scale} />
                      <circle
                        cx={0}
                        cy={-bh / 2 - 26 / pl.scale}
                        r={6 / pl.scale}
                        fill="#0b0f1c"
                        stroke="rgb(62,230,255)"
                        strokeWidth={1.5 / pl.scale}
                        className="cursor-grab"
                        onPointerDown={(e) => {
                          e.stopPropagation();
                          (e.currentTarget.ownerSVGElement as SVGSVGElement).setPointerCapture(e.pointerId);
                          const p = toSvg(e);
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
                    </>
                  )}
                  <text
                    x={0}
                    y={bh / 2 + 14 / pl.scale}
                    textAnchor="middle"
                    fontSize={11 / pl.scale}
                    fill="rgba(226,232,240,0.7)"
                    transform={`rotate(${-pl.rotation} 0 ${bh / 2 + 14 / pl.scale})`}
                  >
                    {d.name}
                  </text>
                </g>
              );
            })}
          </svg>
        </div>
        <div className="pointer-events-none absolute bottom-3 left-4 text-[11px] text-slate-500">
          Drag to move · handle to rotate · Alt for free placement · double-click empty space to trigger reactive presets
        </div>
      </Panel>

      <Panel className="flex w-80 shrink-0 flex-col gap-4 overflow-y-auto p-4">
        <div className="flex items-center justify-between">
          <h2 className="font-semibold">Canvas</h2>
          <Btn
            onClick={async () => {
              await api("POST", "/api/layout/auto");
              load();
            }}
          >
            Auto-arrange
          </Btn>
        </div>
        <div className="flex flex-col gap-1">
          {layout?.devices.map((d) => (
            <button
              key={d.key}
              onClick={() => setSel(d.key)}
              className={`flex justify-between rounded-lg px-2 py-1.5 text-left text-sm ${d.key === sel ? "bg-white/10" : "hover:bg-white/5"} ${d.enabled ? "" : "text-slate-500"}`}
            >
              <span className="truncate">{d.name}</span>
              <span className="text-xs text-slate-500">{d.leds.length}</span>
            </button>
          ))}
        </div>
        {selDev && (
          <div className="flex flex-col gap-3 border-t border-white/5 pt-4">
            <h3 className="text-sm font-medium">{selDev.name}</h3>
            {(
              [
                ["x", "X", 0, W, 1],
                ["y", "Y", 0, H, 1],
                ["rotation", "Rotation °", 0, 359, 1],
                ["scale", "Scale", 0.2, 5, 0.05],
              ] as const
            ).map(([k, label, min, max, step]) => (
              <label key={k} className="flex flex-col gap-1">
                <span className="flex justify-between text-xs text-slate-300">
                  {label}
                  <span className="font-mono text-slate-400">{Number(selDev.placement[k]).toFixed(k === "scale" ? 2 : 0)}</span>
                </span>
                <input
                  type="range"
                  min={min}
                  max={max}
                  step={step}
                  value={selDev.placement[k]}
                  onChange={(e) => setPlacement(selDev.key, { ...selDev.placement, [k]: Number(e.target.value) })}
                  onPointerUp={() => setPlacement(selDev.key, selDev.placement, "now")}
                />
              </label>
            ))}
            <div className="flex gap-2">
              <Btn onClick={() => setPlacement(selDev.key, { ...selDev.placement, rotation: (selDev.placement.rotation + 90) % 360 }, "now")}>
                Rotate 90°
              </Btn>
              <Btn onClick={() => setPlacement(selDev.key, { ...selDev.placement, scale: 1, rotation: 0 }, "now")}>Reset</Btn>
            </div>
          </div>
        )}
        <div className="mt-auto border-t border-white/5 pt-3 text-xs text-slate-500">
          Presets see this canvas as x, y from 0 to 1. Place devices where they physically sit so effects flow across your whole setup.
        </div>
      </Panel>
    </div>
  );
}

function clamp(v: number, a: number, b: number) {
  return Math.max(a, Math.min(b, v));
}
