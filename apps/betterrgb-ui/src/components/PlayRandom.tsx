import { useEffect, useMemo, useState } from "react";
import { api, get, type Playlist, type PresetInfo, type Shuffle, type ShuffleMode, type Status } from "../api";
import { Btn, Icon } from "./ui";

type Unit = "s" | "m" | "h";
const UNIT_SECS: Record<Unit, number> = { s: 1, m: 60, h: 3600 };
const QUICK: [string, number][] = [
  ["30 s", 30],
  ["1 min", 60],
  ["5 min", 300],
  ["15 min", 900],
  ["30 min", 1800],
  ["1 h", 3600],
];
const MIN_SECS = 5;
const MAX_SECS = 7 * 24 * 3600;

function splitSecs(secs: number): [number, Unit] {
  if (secs >= 3600 && secs % 3600 === 0) return [secs / 3600, "h"];
  if (secs >= 60 && secs % 60 === 0) return [secs / 60, "m"];
  return [secs, "s"];
}

export function fmtCountdown(s: number | null | undefined) {
  if (s == null) return "";
  const t = Math.max(0, Math.ceil(s));
  const h = Math.floor(t / 3600);
  const m = Math.floor((t % 3600) / 60);
  const sec = t % 60;
  return h > 0 ? `${h}:${String(m).padStart(2, "0")}:${String(sec).padStart(2, "0")}` : `${m}:${String(sec).padStart(2, "0")}`;
}

/** Header button: opens the "Play random" menu and shows the countdown while it runs. */
export function PlayRandomButton({ status, refreshStatus }: { status: Status | null; refreshStatus: () => void }) {
  const [open, setOpen] = useState(false);
  const sh = status?.shuffle;
  // Smooth 1 s countdown between the 1.5 s status polls.
  const [left, setLeft] = useState<number | null>(null);
  useEffect(() => {
    if (!sh?.enabled || sh.next_in == null) {
      setLeft(null);
      return;
    }
    const at = performance.now();
    const base = sh.next_in;
    setLeft(base);
    if (status?.paused) return;
    const t = setInterval(() => setLeft(Math.max(0, base - (performance.now() - at) / 1000)), 250);
    return () => clearInterval(t);
  }, [sh?.enabled, sh?.next_in, status?.paused]);

  return (
    <>
      <Btn
        kind={sh?.enabled ? "primary" : "ghost"}
        onClick={() => setOpen(true)}
        title={sh?.enabled ? "Playing random presets — click to change or stop" : "Play random presets on a timer"}
      >
        <Icon name="shuffle" className="h-4 w-4" />
        {sh?.enabled ? (
          <span>
            Random <span className="font-mono text-xs opacity-80">{status?.paused ? "paused" : fmtCountdown(left)}</span>
          </span>
        ) : (
          "Play random"
        )}
      </Btn>
      {open && <PlayRandomDialog status={status} onClose={() => setOpen(false)} refreshStatus={refreshStatus} countdown={left} />}
    </>
  );
}

function PlayRandomDialog({
  status,
  onClose,
  refreshStatus,
  countdown,
}: {
  status: Status | null;
  onClose: () => void;
  refreshStatus: () => void;
  countdown: number | null;
}) {
  const cur: Shuffle | undefined = status?.shuffle;
  const running = !!cur?.enabled;
  const [presets, setPresets] = useState<PresetInfo[] | null>(null);
  const [mode, setMode] = useState<ShuffleMode>(cur?.mode ?? "all");
  const playlists = status?.playlists ?? [];
  const [playlistId, setPlaylistId] = useState(cur?.playlist ?? "");
  // Fall back to the first playlist when none was chosen yet or the chosen one is gone.
  const playlist = playlists.find((l) => l.id === playlistId) ?? playlists[0];
  const [selected, setSelected] = useState<Set<string>>(new Set(cur?.selected ?? []));
  const [amount, setAmount] = useState(() => splitSecs(cur?.interval_secs ?? 300)[0]);
  const [unit, setUnit] = useState<Unit>(() => splitSecs(cur?.interval_secs ?? 300)[1]);
  const [query, setQuery] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    get<PresetInfo[]>("/api/presets")
      .then(setPresets)
      .catch((e) => setError(String(e)));
  }, []);
  useEffect(() => {
    const k = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", k);
    return () => window.removeEventListener("keydown", k);
  }, [onClose]);

  const playable = useMemo(() => (presets ?? []).filter((p) => p.loaded), [presets]);
  const shown = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return playable;
    return playable.filter((p) => [p.name, p.id, p.category ?? "", ...p.tags].join(" ").toLowerCase().includes(q));
  }, [playable, query]);
  const selectedCount = playable.filter((p) => selected.has(p.id)).length;

  const rawSecs = Math.round((Number.isFinite(amount) ? amount : 0) * UNIT_SECS[unit]);
  const secs = Math.min(MAX_SECS, Math.max(MIN_SECS, rawSecs));
  const tooShort = rawSecs < MIN_SECS;
  const playlistCount = (id: string | undefined) => {
    const ids = playlists.find((l) => l.id === id)?.presets ?? [];
    return playable.filter((p) => ids.includes(p.id)).length;
  };
  const nothingSelected = (mode === "selected" && selectedCount === 0) || (mode === "playlist" && playlistCount(playlist?.id) === 0);

  const toggle = (id: string) =>
    setSelected((s) => {
      const n = new Set(s);
      if (n.has(id)) n.delete(id);
      else n.add(id);
      return n;
    });

  const send = async (body: Record<string, unknown>, close = true) => {
    setBusy(true);
    setError(null);
    try {
      await api("POST", "/api/shuffle", body);
      refreshStatus();
      if (close) onClose();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };
  const config = () => ({
    interval_secs: secs,
    mode,
    ...(mode === "playlist" && playlist ? { playlist: playlist.id } : {}),
    // Keep the selection even in "all" mode so switching back does not lose it.
    selected: playable.filter((p) => selected.has(p.id)).map((p) => p.id),
  });

  /** Turns the ticked effects into a playlist, which can be renamed in the Gallery, and selects it. */
  const saveAsPlaylist = async () => {
    const taken = new Set(playlists.map((l) => l.name.toLowerCase()));
    let name = "My picks";
    for (let i = 2; taken.has(name.toLowerCase()); i++) name = `My picks ${i}`;
    setBusy(true);
    setError(null);
    try {
      const made = await api<Playlist>("POST", "/api/playlists", { name, presets: config().selected });
      setPlaylistId(made.id);
      setMode("playlist");
      refreshStatus();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-6 backdrop-blur-sm" onMouseDown={onClose}>
      <div
        className="glass flex max-h-full w-full max-w-xl flex-col overflow-hidden rounded-2xl bg-ink-900/95 shadow-2xl"
        onMouseDown={(e) => e.stopPropagation()}
        role="dialog"
        aria-label="Play random"
      >
        <div className="flex items-center gap-3 border-b border-white/5 px-5 py-4">
          <Icon name="shuffle" className="h-5 w-5 text-cyan-300" />
          <div className="flex-1">
            <div className="font-semibold">Play random</div>
            <div className="text-xs text-slate-400">
              {running
                ? `Running · ${cur?.pool ?? 0} presets · next in ${status?.paused ? "(paused)" : fmtCountdown(countdown)}`
                : "Cycle through your presets in random order on a timer."}
            </div>
          </div>
          <button onClick={onClose} className="rounded-lg p-1 text-slate-400 hover:bg-white/10 hover:text-white" title="Close">
            <Icon name="close" className="h-4 w-4" />
          </button>
        </div>

        <div className="flex min-h-0 flex-1 flex-col gap-5 overflow-y-auto px-5 py-4">
          <section className="flex shrink-0 flex-col gap-2">
            <div className="text-xs font-medium tracking-wide text-slate-400 uppercase">Play</div>
            <div className="grid grid-cols-3 gap-2">
              {(
                [
                  ["all", "All effects", `${playable.length} presets`],
                  ["selected", "Selected effects", `${selectedCount} chosen`],
                  ["playlist", "Playlist", playlist ? `${playlist.name} · ${playlistCount(playlist.id)}` : "none yet"],
                ] as [ShuffleMode, string, string][]
              ).map(([m, label, sub]) => (
                <button
                  key={m}
                  onClick={() => setMode(m)}
                  className={`rounded-xl px-3 py-2.5 text-left transition ${
                    mode === m ? "bg-gradient-to-r from-cyan-400/25 to-violet-500/25 ring-1 ring-cyan-300/50" : "bg-white/5 hover:bg-white/10"
                  }`}
                >
                  <div className="text-sm font-medium">{label}</div>
                  <div className="truncate text-[11px] text-slate-400">{presets ? sub : "…"}</div>
                </button>
              ))}
            </div>
          </section>

          <section className="flex shrink-0 flex-col gap-2">
            <div className="text-xs font-medium tracking-wide text-slate-400 uppercase">Change every</div>
            <div className="flex items-center gap-2">
              <input
                type="number"
                min={unit === "s" ? MIN_SECS : 1}
                step={1}
                value={Number.isFinite(amount) ? amount : ""}
                onChange={(e) => setAmount(e.target.value === "" ? NaN : Number(e.target.value))}
                className="w-24 rounded-lg border border-white/10 bg-ink-800 px-2 py-1.5 font-mono text-sm outline-none focus:border-cyan-300/60"
              />
              <select
                value={unit}
                onChange={(e) => setUnit(e.target.value as Unit)}
                className="rounded-lg border border-white/10 bg-ink-800 px-2 py-1.5 text-sm"
              >
                <option value="s">seconds</option>
                <option value="m">minutes</option>
                <option value="h">hours</option>
              </select>
              {tooShort && <span className="text-xs text-amber-300">minimum {MIN_SECS} seconds</span>}
            </div>
            <div className="flex flex-wrap gap-1.5">
              {QUICK.map(([label, s]) => (
                <button
                  key={s}
                  onClick={() => {
                    const [a, u] = splitSecs(s);
                    setAmount(a);
                    setUnit(u);
                  }}
                  className={`rounded-full px-2.5 py-1 text-xs transition ${
                    secs === s ? "bg-cyan-400/20 text-cyan-100" : "bg-white/5 text-slate-400 hover:text-slate-200"
                  }`}
                >
                  {label}
                </button>
              ))}
            </div>
          </section>

          {mode === "playlist" && (
            <section className="flex shrink-0 flex-col gap-2">
              <div className="text-xs font-medium tracking-wide text-slate-400 uppercase">Playlist</div>
              {playlists.length === 0 ? (
                <p className="text-sm text-slate-400">No playlists yet. Select a preset in the Gallery and make one in its sidebar.</p>
              ) : (
                <div className="flex max-h-64 flex-col overflow-y-auto rounded-xl border border-white/5">
                  {playlists.map((l) => (
                    <label key={l.id} className="flex cursor-pointer items-center gap-3 border-b border-white/5 px-3 py-1.5 last:border-0 hover:bg-white/5">
                      <input
                        type="radio"
                        name="playlist"
                        checked={playlist?.id === l.id}
                        onChange={() => setPlaylistId(l.id)}
                        className="h-4 w-4 accent-cyan-400"
                      />
                      <span className="min-w-0 flex-1 truncate text-sm">{l.name}</span>
                      <span className="text-[11px] text-slate-500">
                        {playlistCount(l.id)} {playlistCount(l.id) === 1 ? "preset" : "presets"}
                      </span>
                    </label>
                  ))}
                </div>
              )}
            </section>
          )}

          {mode === "selected" && (
            <section className="flex shrink-0 flex-col gap-2">
              <div className="flex items-center gap-2">
                <div className="flex-1 text-xs font-medium tracking-wide text-slate-400 uppercase">
                  Effects <span className="normal-case">({selectedCount} of {playable.length})</span>
                </div>
                <button className="text-xs text-slate-400 hover:text-white" onClick={() => setSelected(new Set(playable.map((p) => p.id)))}>
                  All
                </button>
                <span className="text-slate-600">·</span>
                <button
                  className="text-xs text-slate-400 hover:text-white"
                  onClick={() => setSelected(new Set(playable.filter((p) => p.favorite).map((p) => p.id)))}
                  title="Select your favorite presets"
                >
                  Favorites
                </button>
                <span className="text-slate-600">·</span>
                <button className="text-xs text-slate-400 hover:text-white" onClick={() => setSelected(new Set())}>
                  None
                </button>
                <span className="text-slate-600">·</span>
                <button
                  className="text-xs text-cyan-200 hover:text-white disabled:opacity-40"
                  disabled={busy || selectedCount === 0}
                  onClick={saveAsPlaylist}
                  title="Make a playlist from the ticked effects"
                >
                  Save as playlist
                </button>
              </div>
              <div className="flex items-center gap-2 rounded-lg bg-white/5 px-2.5 py-1.5">
                <Icon name="search" className="h-3.5 w-3.5 text-slate-400" />
                <input
                  value={query}
                  onChange={(e) => setQuery(e.target.value)}
                  placeholder="Filter…"
                  className="w-full bg-transparent text-sm outline-none placeholder:text-slate-500"
                />
              </div>
              <div className="flex max-h-64 min-h-24 flex-col overflow-y-auto rounded-xl border border-white/5">
                {presets === null && <p className="p-3 text-sm text-slate-400">Loading presets…</p>}
                {shown.map((p) => {
                  const on = selected.has(p.id);
                  return (
                    <label key={p.id} className="flex cursor-pointer items-center gap-3 border-b border-white/5 px-3 py-1.5 last:border-0 hover:bg-white/5">
                      <input type="checkbox" checked={on} onChange={() => toggle(p.id)} className="h-4 w-4 accent-cyan-400" />
                      <span className="min-w-0 flex-1 truncate text-sm">{p.name}</span>
                      {p.favorite && <Icon name="star" className="h-3.5 w-3.5 fill-amber-300 text-amber-300" />}
                      <span className="truncate text-[11px] text-slate-500">{p.category}</span>
                    </label>
                  );
                })}
                {presets !== null && shown.length === 0 && <p className="p-3 text-sm text-slate-400">No presets match.</p>}
              </div>
            </section>
          )}

          <p className="text-[11px] text-slate-500">
            Each preset plays once before any repeats. Applying a preset yourself stops random play. It keeps running with this window
            closed and resumes after a restart.
          </p>
          {error && <p className="rounded-lg bg-rose-500/10 px-3 py-2 text-xs text-rose-200">{error}</p>}
        </div>

        <div className="flex items-center gap-2 border-t border-white/5 px-5 py-3">
          {running ? (
            <>
              <Btn kind="danger" disabled={busy} onClick={() => send({ enabled: false })}>
                <Icon name="stop" className="h-4 w-4" /> Stop
              </Btn>
              <Btn
                disabled={busy}
                onClick={async () => {
                  setBusy(true);
                  await api("POST", "/api/shuffle/next").catch((e) => setError(String(e)));
                  setBusy(false);
                  refreshStatus();
                }}
                title="Switch to the next random preset now"
              >
                <Icon name="skip" className="h-4 w-4" /> Next
              </Btn>
              <div className="flex-1" />
              <Btn onClick={onClose}>Close</Btn>
              <Btn kind="primary" disabled={busy || nothingSelected || !presets} onClick={() => send({ ...config(), enabled: true })}>
                <Icon name="check" className="h-4 w-4" /> Apply changes
              </Btn>
            </>
          ) : (
            <>
              <div className="flex-1 text-xs text-slate-400">{nothingSelected ? mode === "playlist" ? "This playlist has nothing to play yet." : "Pick at least one effect." : ""}</div>
              <Btn onClick={onClose}>Cancel</Btn>
              <Btn kind="primary" disabled={busy || nothingSelected || !presets || playable.length === 0} onClick={() => send({ ...config(), enabled: true })}>
                <Icon name="play" className="h-4 w-4" /> Start
              </Btn>
            </>
          )}
        </div>
      </div>
    </div>
  );
}
