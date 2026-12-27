import { useEffect, useMemo, useRef, useState } from "react";
import { api, b64ToBytes, debounce, get, paintRgb, type ParamValue, type Params, type PresetInfo, type Status } from "../api";
import { Btn, Icon, Panel, ParamControls } from "../components/ui";

const PW = 40;
const PH = 24;

export default function Gallery({
  status,
  refreshStatus,
  onEdit,
}: {
  status: Status | null;
  refreshStatus: () => void;
  onEdit: (id: string) => void;
}) {
  const [presets, setPresets] = useState<PresetInfo[]>([]);
  const [query, setQuery] = useState("");
  const [category, setCategory] = useState<string>("All");
  const [tag, setTag] = useState<string | null>(null);
  const [favOnly, setFavOnly] = useState(false);
  const [selected, setSelected] = useState<string | null>(null);
  const [params, setParams] = useState<Params>({});
  const canvases = useRef(new Map<string, HTMLCanvasElement>());
  const grid = useRef<HTMLDivElement>(null);
  // Cards currently on screen: only these are rendered by the daemon.
  const [onScreen, setOnScreen] = useState<Set<string>>(new Set());
  const observer = useRef<IntersectionObserver | null>(null);
  useEffect(() => {
    const io = new IntersectionObserver(
      (entries) => {
        setOnScreen((prev) => {
          const next = new Set(prev);
          for (const e of entries) {
            const id = (e.target as HTMLElement).dataset.preset;
            if (!id) continue;
            if (e.isIntersecting) next.add(id);
            else next.delete(id);
          }
          return next.size === prev.size && [...next].every((x) => prev.has(x)) ? prev : next;
        });
      },
      { root: grid.current, rootMargin: "120px 0px" },
    );
    observer.current = io;
    canvases.current.forEach((c) => io.observe(c));
    return () => io.disconnect();
  }, []);

  const load = () => get<PresetInfo[]>("/api/presets").then(setPresets).catch(() => {});
  useEffect(() => {
    load();
    const t = setInterval(load, 3000); // picks up hot-reloaded or newly dropped-in files
    return () => clearInterval(t);
  }, []);

  const activeId = status?.active?.id ?? null;
  const sel = presets.find((p) => p.id === (selected ?? activeId)) ?? null;
  // Each status poll builds a new params object, so depend on its serialized value: the effect below
  // then runs only when a value really changed (reset, or an edit from another client).
  const activeParamsKey = JSON.stringify(status?.active?.params);
  // The newest local edit that the daemon has not answered yet (null when none). `seq` tells an
  // older request's completion apart from the newest one.
  const pendingPush = useRef<{ preset: string; seq: number } | null>(null);
  const pushSeq = useRef(0);
  useEffect(() => {
    if (sel?.id === activeId && status?.active) {
      // A poll taken mid-drag holds older values and would make the control jump back. The check is
      // per preset, so an edit still in flight never blocks the sync after switching presets.
      if (pendingPush.current?.preset !== activeId) setParams(status.active.params);
    } else if (sel?.params) setParams(sel.params);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sel?.id, activeId, status?.active?.revision, activeParamsKey]);

  const categories = useMemo(() => ["All", ...Array.from(new Set(presets.map((p) => p.category ?? "Other"))).sort()], [presets]);
  const topTags = useMemo(() => {
    const n = new Map<string, number>();
    presets.forEach((p) => p.tags.forEach((t) => n.set(t, (n.get(t) ?? 0) + 1)));
    return [...n.entries()].sort((a, b) => b[1] - a[1]).slice(0, 14).map(([t]) => t);
  }, [presets]);

  const visible = presets.filter((p) => {
    if (favOnly && !p.favorite) return false;
    if (category !== "All" && (p.category ?? "Other") !== category) return false;
    if (tag && !p.tags.includes(tag)) return false;
    const q = query.trim().toLowerCase();
    if (!q) return true;
    return [p.name, p.id, p.description ?? "", p.category ?? "", ...p.tags].join(" ").toLowerCase().includes(q);
  });
  const visibleKey = visible
    .filter((p) => onScreen.has(p.id))
    .map((p) => p.id)
    .join(",");

  // Live thumbnails: the daemon renders the presets whose cards are on screen at 40x24 "LEDs"
  // ~8 times per second. Cards scrolled out of view (or filtered out) cost nothing.
  useEffect(() => {
    if (!visibleKey) return;
    let stop = false;
    const t0 = performance.now();
    const tick = async () => {
      while (!stop) {
        const started = performance.now();
        if (!document.hidden) {
          try {
            const t = (started - t0) / 1000;
            const r = await get<{ w: number; h: number; frames: Record<string, string | null> }>(
              `/api/previews?w=${PW}&h=${PH}&t=${t.toFixed(3)}&ids=${encodeURIComponent(visibleKey)}`,
            );
            for (const [id, b64] of Object.entries(r.frames)) {
              const c = canvases.current.get(id);
              // The daemon sends null for a preset that fails to render: keep the card's last picture.
              if (c && b64) paintRgb(c, b64ToBytes(b64), r.w, r.h);
            }
          } catch {
            /* daemon restarting */
          }
        }
        await new Promise((res) => setTimeout(res, Math.max(40, 125 - (performance.now() - started))));
      }
    };
    tick();
    return () => {
      stop = true;
    };
  }, [visibleKey]);

  // Debounced push of parameter edits, created once so successive edits share the same 50 ms timer.
  const pushParams = useMemo(
    () =>
      debounce(
        (p: Params, seq: number) =>
          api("PATCH", "/api/active/params", p)
            .catch(() => {})
            // Success or failure, resume syncing from status, unless a newer edit is still waiting.
            .finally(() => {
              if (pendingPush.current?.seq === seq) pendingPush.current = null;
            }),
        50,
      ),
    [],
  );

  const activate = async (id: string) => {
    setSelected(id);
    await api("POST", "/api/active", { id }).catch(() => {});
    refreshStatus();
    load();
  };

  const toggleFav = async (p: PresetInfo) => {
    await api("POST", `/api/presets/${p.id}/favorite`, { favorite: !p.favorite });
    load();
  };

  const onParam = (id: string, v: ParamValue) => {
    const next = { ...params, [id]: v };
    setParams(next);
    // Only the active preset is pushed to the daemon.
    if (sel && sel.id === activeId) {
      // Mark the edit as pending before the debounce delay, so a poll arriving meanwhile is ignored.
      const seq = ++pushSeq.current;
      pendingPush.current = { preset: sel.id, seq };
      pushParams({ [id]: v }, seq);
    }
  };

  return (
    <div className="flex h-full gap-4">
      <div className="flex min-w-0 flex-1 flex-col gap-3">
        <div className="flex flex-wrap items-center gap-2">
          <div className="glass flex flex-1 items-center gap-2 rounded-xl px-3 py-2">
            <Icon name="search" className="h-4 w-4 text-slate-400" />
            <input
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="Search presets, tags, moods…"
              className="w-full bg-transparent text-sm outline-none placeholder:text-slate-500"
            />
          </div>
          <Btn onClick={() => setFavOnly(!favOnly)} kind={favOnly ? "primary" : "ghost"}>
            <Icon name="star" className="h-4 w-4" /> Favorites
          </Btn>
        </div>
        <div className="flex flex-wrap gap-1.5">
          {categories.map((c) => (
            <button
              key={c}
              onClick={() => setCategory(c)}
              className={`rounded-full px-3 py-1 text-xs transition ${category === c ? "bg-white/15 text-white" : "bg-white/5 text-slate-400 hover:text-slate-200"}`}
            >
              {c}
            </button>
          ))}
          <span className="mx-1 w-px bg-white/10" />
          {topTags.map((t) => (
            <button
              key={t}
              onClick={() => setTag(tag === t ? null : t)}
              className={`rounded-full px-2.5 py-1 text-xs transition ${tag === t ? "bg-cyan-400/20 text-cyan-100" : "text-slate-500 hover:text-slate-300"}`}
            >
              #{t}
            </button>
          ))}
        </div>
        <div ref={grid} className="grid flex-1 auto-rows-min grid-cols-[repeat(auto-fill,minmax(210px,1fr))] gap-3 overflow-y-auto pr-1 pb-2">
          {visible.map((p) => {
            const isActive = p.id === activeId;
            const isSel = p.id === sel?.id;
            return (
              <div
                key={p.id}
                onClick={() => setSelected(p.id)}
                onDoubleClick={() => activate(p.id)}
                className={`group glass relative cursor-pointer overflow-hidden rounded-2xl transition hover:-translate-y-0.5 ${isActive ? "glow-ring" : isSel ? "ring-1 ring-white/30" : ""}`}
              >
                <div className="relative aspect-[5/3] overflow-hidden bg-black">
                  <canvas
                    data-preset={p.id}
                    ref={(el) => {
                      const old = canvases.current.get(p.id);
                      if (old && old !== el) observer.current?.unobserve(old);
                      if (el) {
                        canvases.current.set(p.id, el);
                        if (old !== el) observer.current?.observe(el);
                      } else canvases.current.delete(p.id);
                    }}
                    width={PW}
                    height={PH}
                    className="h-full w-full scale-110 blur-[1.5px]"
                  />
                  <div className="pointer-events-none absolute inset-0 bg-gradient-to-t from-black/60 via-transparent to-transparent" />
                  {p.error && (
                    <span className="absolute top-2 left-2 rounded-md bg-rose-500/80 px-1.5 py-0.5 text-[10px] font-semibold">
                      {p.loaded ? "reload failed" : "error"}
                    </span>
                  )}
                  <button
                    onClick={(e) => {
                      e.stopPropagation();
                      toggleFav(p);
                    }}
                    className={`absolute top-2 right-2 rounded-full p-1 transition ${p.favorite ? "text-amber-300" : "text-white/40 opacity-0 group-hover:opacity-100"}`}
                    title={p.favorite ? "Remove from favorites" : "Add to favorites"}
                  >
                    <Icon name="star" className={`h-4 w-4 ${p.favorite ? "fill-amber-300" : ""}`} />
                  </button>
                  {!isActive && (
                    <button
                      onClick={(e) => {
                        e.stopPropagation();
                        activate(p.id);
                      }}
                      className="absolute right-2 bottom-2 rounded-lg bg-white/15 px-2 py-1 text-xs opacity-0 backdrop-blur transition group-hover:opacity-100 hover:bg-white/25"
                    >
                      Apply
                    </button>
                  )}
                  {isActive && <span className="absolute bottom-2 left-2 rounded-md bg-cyan-400/80 px-1.5 py-0.5 text-[10px] font-bold text-black">ACTIVE</span>}
                </div>
                <div className="px-3 py-2">
                  <div className="truncate text-sm font-medium">{p.name}</div>
                  <div className="truncate text-[11px] text-slate-400">
                    {p.category} · {p.tags.slice(0, 3).join(", ")}
                  </div>
                </div>
              </div>
            );
          })}
          {visible.length === 0 && <p className="col-span-full p-6 text-sm text-slate-400">No presets match.</p>}
        </div>
      </div>

      <Panel className="flex w-80 shrink-0 flex-col overflow-hidden">
        {sel ? (
          <>
            <div className="border-b border-white/5 p-4">
              <div className="flex items-start justify-between gap-2">
                <div>
                  <div className="text-lg font-semibold">{sel.name}</div>
                  <div className="text-xs text-slate-400">
                    {sel.category} · by {sel.author}
                  </div>
                </div>
                {sel.id === activeId ? (
                  <span className="rounded-md bg-cyan-400/15 px-2 py-0.5 text-[11px] text-cyan-200">Active</span>
                ) : (
                  <Btn kind="primary" onClick={() => activate(sel.id)}>
                    Apply
                  </Btn>
                )}
              </div>
              {sel.description && <p className="mt-2 text-sm text-slate-300">{sel.description}</p>}
              {sel.error && (
                <p className="mt-2 rounded-lg bg-rose-500/10 p-2 font-mono text-xs text-rose-200">
                  {sel.error.kind}: {sel.error.message}
                </p>
              )}
            </div>
            <div className="flex-1 overflow-y-auto p-4">
              {sel.id === activeId ? (
                <ParamControls controls={sel.controls} params={params} onChange={onParam} />
              ) : (
                <p className="text-sm text-slate-400">Apply this preset to adjust its settings live on your devices.</p>
              )}
            </div>
            <div className="flex gap-2 border-t border-white/5 p-3">
              {sel.id === activeId && sel.controls.length > 0 && (
                <Btn
                  onClick={async () => {
                    // The reply is the status after the reset. Apply it now: the preset file's
                    // revision does not change, and the polled status may not differ either.
                    const next = await api<Status>("POST", "/api/active/reset");
                    // An edit made before the reset is obsolete and must not block later syncs.
                    pendingPush.current = null;
                    setParams(next.active?.params ?? {});
                    refreshStatus();
                    // Refresh the list so each preset's stored params show the defaults too.
                    load();
                  }}
                >
                  <Icon name="reset" className="h-4 w-4" /> Reset to defaults
                </Btn>
              )}
              <Btn onClick={() => onEdit(sel.id)}>
                <Icon name="code" className="h-4 w-4" /> Edit in Studio
              </Btn>
            </div>
          </>
        ) : (
          <p className="p-4 text-sm text-slate-400">Select a preset.</p>
        )}
      </Panel>
    </div>
  );
}
