import { useEffect, useMemo, useRef, useState } from "react";
import { api, b64ToBytes, debounce, get, paintRgb, previews, type ParamValue, type Params, type PresetInfo, type Status } from "../api";
import { PlaylistBar, PlaylistPicker } from "../components/Playlists";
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
  const [playlistId, setPlaylistId] = useState<string | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  // Several presets picked at once, to put them in playlists. Kept while filters change, so picks can
  // be collected from several searches.
  const [marked, setMarked] = useState<Set<string>>(new Set());
  const anchor = useRef<string | null>(null); // where a Shift+click range starts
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
  // Daemon values fetched after an edit or a failed reset. Polls skipped meanwhile do not change the
  // key above again, so this state is what triggers the catch-up. `params` is missing if the fetch failed.
  const [resync, setResync] = useState<{ preset: string; params?: Params } | null>(null);
  // Reads the daemon's current values for `preset`; resolves to undefined if it cannot.
  const fetchParams = (preset: string) =>
    get<Status>("/api/status")
      // Keep the values only if the same preset is still active on the daemon.
      .then((s) => (s.active?.id === preset ? s.active.params : undefined))
      .catch(() => undefined);
  useEffect(() => {
    if (sel?.id === activeId && status?.active) {
      // A poll taken mid-drag holds older values and would make the control jump back. The check is
      // per preset, so an edit still in flight never blocks the sync after switching presets.
      if (pendingPush.current?.preset !== activeId) setParams(status.active.params);
    } else if (sel?.params) setParams(sel.params);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sel?.id, activeId, status?.active?.revision, activeParamsKey]);
  // Apply a resync only while its preset is both shown and active, and no newer edit is waiting.
  useEffect(() => {
    if (!resync || resync.preset !== activeId || sel?.id !== activeId || pendingPush.current?.preset === activeId) return;
    // Fall back to the last polled values when the fresh fetch failed.
    const values = resync.params ?? status?.active?.params;
    if (values) setParams(values);
    // Only a new resync result should run this; later polls are handled by the effect above.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [resync]);

  const categories = useMemo(() => ["All", ...Array.from(new Set(presets.map((p) => p.category ?? "Other"))).sort()], [presets]);
  const topTags = useMemo(() => {
    const n = new Map<string, number>();
    presets.forEach((p) => p.tags.forEach((t) => n.set(t, (n.get(t) ?? 0) + 1)));
    return [...n.entries()].sort((a, b) => b[1] - a[1]).slice(0, 14).map(([t]) => t);
  }, [presets]);

  const playlists = status?.playlists ?? [];
  const playlist = playlists.find((l) => l.id === playlistId) ?? null;
  const visible = presets.filter((p) => {
    if (playlist && !playlist.presets.includes(p.id)) return false;
    if (favOnly && !p.favorite) return false;
    if (category !== "All" && (p.category ?? "Other") !== category) return false;
    if (tag && !p.tags.includes(tag)) return false;
    const q = query.trim().toLowerCase();
    if (!q) return true;
    return [p.name, p.id, p.description ?? "", p.category ?? "", ...p.tags].join(" ").toLowerCase().includes(q);
  });
  const markedPresets = presets.filter((p) => marked.has(p.id));
  const selecting = markedPresets.length > 0;
  const allMarked = visible.length > 0 && visible.every((p) => marked.has(p.id));
  const markVisible = () => setMarked((m) => new Set([...m, ...visible.map((p) => p.id)]));
  const clearMarked = () => {
    setMarked(new Set());
    anchor.current = null;
  };
  const toggleMark = (id: string) => {
    const next = new Set(marked);
    // As in a file manager, the preset already selected by a plain click is the first of the group.
    if (!selecting && selected && selected !== id && visible.some((p) => p.id === selected)) next.add(selected);
    if (next.has(id)) next.delete(id);
    else next.add(id);
    anchor.current = id;
    setMarked(next);
  };
  /** Shift+click: marks everything from the last clicked card to this one. */
  const markRange = (id: string) => {
    const from = visible.findIndex((p) => p.id === anchor.current);
    const to = visible.findIndex((p) => p.id === id);
    if (from < 0) return toggleMark(id);
    const range = visible.slice(Math.min(from, to), Math.max(from, to) + 1).map((p) => p.id);
    setMarked((m) => new Set([...m, ...range]));
  };
  const onCardClick = (e: { ctrlKey: boolean; metaKey: boolean; shiftKey: boolean }, id: string) => {
    if (e.shiftKey) return markRange(id);
    // While presets are marked, plain clicks toggle too, so one slip does not lose the whole group.
    if (e.ctrlKey || e.metaKey || selecting) return toggleMark(id);
    anchor.current = id;
    setSelected(id);
  };
  // Ctrl+A marks every preset shown, Escape ends selecting. Text fields and open dialogs keep their keys.
  const onKey = useRef<(e: KeyboardEvent) => void>(() => {});
  onKey.current = (e) => {
    const el = e.target as HTMLElement;
    const typing = el.matches?.("textarea, select, input:not([type=checkbox]):not([type=range]):not([type=color])");
    if (typing || document.querySelector("[role=dialog]")) return;
    if ((e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "a") {
      e.preventDefault();
      markVisible();
    } else if (e.key === "Escape") clearMarked();
  };
  useEffect(() => {
    const k = (e: KeyboardEvent) => onKey.current(e);
    window.addEventListener("keydown", k);
    return () => window.removeEventListener("keydown", k);
  }, []);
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
            const r = await previews(PW, PH, t, visibleKey.split(","));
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
  // `preset` and `seq` identify the edit, so a reset or a newer edit can make this call obsolete.
  const pushParams = useMemo(
    () =>
      debounce(async (p: Params, preset: string, seq: number) => {
        // Reset to defaults cleared the pending edit while it was queued: sending it would undo the reset.
        if (pendingPush.current?.seq !== seq) return;
        // A failed PATCH needs no handling of its own: the resync below restores the daemon's values.
        await api("PATCH", "/api/active/params", p).catch(() => {});
        // A newer edit or a reset took over, and it does its own syncing.
        if (pendingPush.current?.seq !== seq) return;
        // Stay pending during the fetch so an older poll cannot move the control back meanwhile.
        const params = await fetchParams(preset);
        if (pendingPush.current?.seq !== seq) return;
        // Release the guard, then publish the values to this view and refresh the app's status.
        pendingPush.current = null;
        setResync({ preset, params });
        refreshStatus();
      }, 50),
    // fetchParams and refreshStatus keep no render state, so the first instances stay valid.
    // eslint-disable-next-line react-hooks/exhaustive-deps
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
      pushParams({ [id]: v }, sel.id, seq);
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
        {playlists.length > 0 && (
          <div className="flex flex-wrap items-center gap-1.5">
            <span className="mr-1 text-xs text-slate-500">Playlists</span>
            {playlists.map((l) => (
              <button
                key={l.id}
                aria-pressed={playlist?.id === l.id}
                onClick={() => {
                  if (playlist?.id === l.id) return setPlaylistId(null);
                  // Show the whole playlist: an older filter would hide some of it.
                  setPlaylistId(l.id);
                  setCategory("All");
                  setTag(null);
                  setFavOnly(false);
                  setQuery("");
                }}
                className={`max-w-48 truncate rounded-full px-3 py-1 text-xs transition ${playlist?.id === l.id ? "bg-violet-400/25 text-violet-100" : "bg-white/5 text-slate-400 hover:text-slate-200"}`}
              >
                {l.name} <span className="opacity-60">{presets.filter((p) => l.presets.includes(p.id)).length}</span>
              </button>
            ))}
          </div>
        )}
        {playlist && (
          <PlaylistBar
            key={playlist.id}
            playlist={playlist}
            count={presets.filter((p) => p.loaded && playlist.presets.includes(p.id)).length}
            status={status}
            refreshStatus={refreshStatus}
            onClose={() => setPlaylistId(null)}
          />
        )}
        <div className="flex min-h-7 items-center gap-2 text-xs text-slate-400">
          <span className="flex-1" aria-live="polite">
            {selecting
              ? `${markedPresets.length} selected. Click presets to add or remove them.`
              : `${visible.length} ${visible.length === 1 ? "preset" : "presets"}. Ctrl+click or Shift+click to select several.`}
          </span>
          <button
            disabled={visible.length === 0 || allMarked}
            onClick={markVisible}
            title="Select every preset shown (Ctrl+A)"
            className="rounded-lg bg-white/5 px-2.5 py-1 text-slate-200 hover:bg-white/10 disabled:opacity-40"
          >
            Select all
          </button>
          {selecting && (
            <button onClick={clearMarked} title="Unselect everything (Esc)" className="rounded-lg bg-white/5 px-2.5 py-1 text-slate-200 hover:bg-white/10">
              Clear
            </button>
          )}
        </div>
        <div ref={grid} className="grid flex-1 auto-rows-min grid-cols-[repeat(auto-fill,minmax(210px,1fr))] gap-3 overflow-y-auto pr-1 pb-2">
          {visible.map((p) => {
            const isActive = p.id === activeId;
            const isMarked = marked.has(p.id);
            const isSel = selecting ? isMarked : p.id === sel?.id;
            return (
              <div
                key={p.id}
                onClick={(e) => onCardClick(e, p.id)}
                onDoubleClick={(e) => {
                  if (!selecting && !e.ctrlKey && !e.metaKey && !e.shiftKey) activate(p.id);
                }}
                className={`group glass relative cursor-pointer overflow-hidden rounded-2xl transition select-none hover:-translate-y-0.5 ${isMarked ? "ring-2 ring-violet-400" : isActive ? "glow-ring" : isSel ? "ring-1 ring-white/30" : ""}`}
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
                  <button
                    role="checkbox"
                    aria-checked={isMarked}
                    aria-label={`Select ${p.name}`}
                    onClick={(e) => {
                      e.stopPropagation();
                      if (e.shiftKey) markRange(p.id);
                      else toggleMark(p.id);
                    }}
                    onDoubleClick={(e) => e.stopPropagation()}
                    className={`absolute top-2 left-2 flex h-5 w-5 items-center justify-center rounded-md border transition focus-visible:opacity-100 ${isMarked ? "border-violet-300 bg-violet-500 text-white" : `border-white/60 bg-black/40 text-transparent group-hover:opacity-100 ${selecting ? "" : "opacity-0"}`}`}
                  >
                    <Icon name="check" className="h-3.5 w-3.5" />
                  </button>
                  {p.error && (
                    <span className="absolute top-2 left-9 rounded-md bg-rose-500/80 px-1.5 py-0.5 text-[10px] font-semibold">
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
          {visible.length === 0 && <p className="col-span-full p-6 text-sm text-slate-400">{playlist && playlist.presets.length === 0 ? "This playlist is empty. Click its name above to show all presets, select some and tick this playlist in the sidebar." : "No presets match."}</p>}
        </div>
      </div>

      <Panel className="flex w-80 shrink-0 flex-col overflow-hidden">
        {selecting ? (
          <>
            <div className="flex items-start justify-between gap-2 border-b border-white/5 p-4">
              <div>
                <div className="text-lg font-semibold">
                  {markedPresets.length} {markedPresets.length === 1 ? "preset" : "presets"} selected
                </div>
                <div className="text-xs text-slate-400">Tick a playlist below to add them all.</div>
              </div>
              <Btn onClick={clearMarked}>Clear</Btn>
            </div>
            <div className="min-h-24 flex-1 overflow-y-auto p-2">
              {markedPresets.map((p) => (
                <div key={p.id} className="flex items-center gap-2 rounded-lg px-2 py-1 hover:bg-white/5">
                  <span className="min-w-0 flex-1 truncate text-sm">{p.name}</span>
                  <span className="text-[11px] text-slate-500">{p.category}</span>
                  <button
                    onClick={() => toggleMark(p.id)}
                    aria-label={`Unselect ${p.name}`}
                    title="Unselect"
                    className="rounded p-0.5 text-slate-500 hover:bg-white/10 hover:text-white"
                  >
                    <Icon name="close" className="h-3.5 w-3.5" />
                  </button>
                </div>
              ))}
            </div>
            {status?.playlists && (
              <PlaylistPicker key="marked" presetIds={markedPresets.map((p) => p.id)} playlists={playlists} refreshStatus={refreshStatus} />
            )}
          </>
        ) : sel ? (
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
            {status?.playlists && <PlaylistPicker key={sel.id} presetIds={[sel.id]} playlists={playlists} refreshStatus={refreshStatus} />}
            <div className="flex gap-2 border-t border-white/5 p-3">
              {sel.id === activeId && sel.controls.length > 0 && (
                <Btn
                  onClick={async () => {
                    // The reply is the status after the reset. Apply it now: the preset file's
                    // revision does not change, and the polled status may not differ either.
                    // An edit made before the reset is obsolete. Clear it before the request, so a
                    // still-queued push is dropped instead of being sent after the reset.
                    pendingPush.current = null;
                    let next: Status;
                    try {
                      next = await api<Status>("POST", "/api/active/reset");
                      // A rejected reset request lands here; resync the controls and skip the success updates.
                    } catch {
                      // The reset failed and the queued edit is gone: show what the daemon really has.
                      setResync({ preset: sel.id, params: await fetchParams(sel.id) });
                      return;
                    }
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
