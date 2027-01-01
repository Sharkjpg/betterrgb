import type { ReactNode } from "react";
import type { Control, ParamValue, Params } from "../api";

export function Switch({ on, onChange, label }: { on: boolean; onChange: (v: boolean) => void; label?: string }) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={on}
      aria-label={label}
      onClick={() => onChange(!on)}
      className={`relative h-6 w-11 shrink-0 rounded-full transition-colors ${on ? "bg-gradient-to-r from-cyan-400 to-violet-500" : "bg-white/10"}`}
    >
      <span className={`absolute top-0.5 h-5 w-5 rounded-full bg-white shadow transition-all ${on ? "left-[22px]" : "left-0.5"}`} />
    </button>
  );
}

export function Panel({ children, className = "" }: { children: ReactNode; className?: string }) {
  return <div className={`glass rounded-2xl ${className}`}>{children}</div>;
}

export function Btn({
  children,
  onClick,
  kind = "ghost",
  disabled,
  title,
  className = "",
}: {
  children: ReactNode;
  onClick?: () => void;
  kind?: "primary" | "ghost" | "danger";
  disabled?: boolean;
  title?: string;
  className?: string;
}) {
  const k =
    kind === "primary"
      ? "bg-gradient-to-r from-cyan-400/90 to-violet-500/90 text-white hover:brightness-110"
      : kind === "danger"
        ? "bg-rose-500/15 text-rose-200 hover:bg-rose-500/25"
        : "bg-white/5 text-slate-200 hover:bg-white/10";
  return (
    <button
      type="button"
      title={title}
      disabled={disabled}
      onClick={onClick}
      className={`inline-flex items-center gap-2 whitespace-nowrap rounded-xl px-3 py-1.5 text-sm font-medium transition disabled:opacity-40 ${k} ${className}`}
    >
      {children}
    </button>
  );
}

/** Renders the typed controls of a preset (color, slider, toggle, dropdown). */
export function ParamControls({
  controls,
  params,
  onChange,
}: {
  controls: Control[];
  params: Params;
  onChange: (id: string, v: ParamValue) => void;
}) {
  if (controls.length === 0) return <p className="text-sm text-slate-400">This preset has no settings.</p>;
  return (
    <div className="flex flex-col gap-4">
      {controls.map((c) => {
        const v = params[c.id] ?? c.default;
        switch (c.type) {
          case "slider":
            return (
              <label key={c.id} className="flex flex-col gap-1.5">
                <span className="flex justify-between text-xs text-slate-300">
                  <span>{c.label}</span>
                  <span className="font-mono text-slate-400">{fmt(Number(v), c.step)}</span>
                </span>
                <input
                  type="range"
                  min={c.min}
                  max={c.max}
                  step={c.step}
                  value={Number(v)}
                  onChange={(e) => onChange(c.id, Number(e.target.value))}
                />
              </label>
            );
          case "color":
            return (
              <label key={c.id} className="flex items-center justify-between gap-3">
                <span className="text-xs text-slate-300">{c.label}</span>
                <span className="flex items-center gap-2">
                  <span className="font-mono text-xs text-slate-400">{String(v)}</span>
                  <input
                    type="color"
                    value={String(v)}
                    onChange={(e) => onChange(c.id, e.target.value)}
                    className="h-8 w-10 cursor-pointer rounded-lg border border-white/10 bg-transparent"
                  />
                </span>
              </label>
            );
          case "toggle":
            return (
              <div key={c.id} className="flex items-center justify-between">
                <span className="text-xs text-slate-300">{c.label}</span>
                <Switch on={Boolean(v)} onChange={(b) => onChange(c.id, b)} label={c.label} />
              </div>
            );
          case "dropdown":
            return (
              <label key={c.id} className="flex items-center justify-between gap-3">
                <span className="text-xs text-slate-300">{c.label}</span>
                <select
                  value={String(v)}
                  onChange={(e) => onChange(c.id, e.target.value)}
                  className="rounded-lg border border-white/10 bg-ink-800 px-2 py-1 text-sm"
                >
                  {c.options.map((o) => (
                    <option key={o}>{o}</option>
                  ))}
                </select>
              </label>
            );
        }
      })}
    </div>
  );
}

function fmt(v: number, step: number) {
  const d = step >= 1 ? 0 : Math.min(3, Math.ceil(-Math.log10(step)));
  return v.toFixed(d);
}

export function Icon({ name, className = "h-5 w-5" }: { name: string; className?: string }) {
  const p: Record<string, ReactNode> = {
    grid: <path d="M4 4h7v7H4zM13 4h7v7h-7zM4 13h7v7H4zM13 13h7v7h-7z" />,
    layout: <path d="M3 5h18v14H3zM7 9h4v6H7zM14 9h3v3h-3z" />,
    chip: <path d="M7 7h10v10H7zM9 3v4M15 3v4M9 17v4M15 17v4M3 9h4M3 15h4M17 9h4M17 15h4" />,
    code: <path d="M8 6l-6 6 6 6M16 6l6 6-6 6M14 4l-4 16" />,
    star: <path d="M12 3l2.7 5.6 6.1.9-4.4 4.3 1 6.1L12 17l-5.4 2.9 1-6.1L3.2 9.5l6.1-.9z" />,
    search: <path d="M11 4a7 7 0 1 0 0 14 7 7 0 0 0 0-14zM21 21l-5-5" />,
    pause: <path d="M8 5v14M16 5v14" />,
    play: <path d="M7 5l12 7-12 7z" />,
    sun: <path d="M12 8a4 4 0 1 0 0 8 4 4 0 0 0 0-8zM12 2v2M12 20v2M2 12h2M20 12h2M5 5l1.5 1.5M17.5 17.5L19 19M5 19l1.5-1.5M17.5 6.5L19 5" />,
    copy: <path d="M9 9h11v11H9zM5 15H4V4h11v1" />,
    save: <path d="M5 4h11l3 3v13H5zM8 4v5h7V4M8 20v-6h8v6" />,
    plus: <path d="M12 5v14M5 12h14" />,
    folder: <path d="M3 6h6l2 2h10v11H3z" />,
    wand: <path d="M4 20L16 8M14 4l1 2 2 1-2 1-1 2-1-2-2-1 2-1zM19 11l.6 1.4L21 13l-1.4.6L19 15l-.6-1.4L17 13l1.4-.6z" />,
    check: <path d="M5 12l5 5L20 7" />,
    reset: <path d="M4 12a8 8 0 1 0 3-6.2M4 4v4h4" />,
    shuffle: <path d="M16 4h4v4M4 20L20 4M20 16v4h-4M15 15l5 5M4 4l5 5" />,
    skip: <path d="M6 5l9 7-9 7zM18 5v14" />,
    stop: <path d="M6 6h12v12H6z" />,
    close: <path d="M6 6l12 12M18 6L6 18" />,
  };
  return (
    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={1.8} strokeLinecap="round" strokeLinejoin="round" className={className}>
      {p[name]}
    </svg>
  );
}
