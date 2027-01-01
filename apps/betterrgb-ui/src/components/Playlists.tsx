import { useState } from "react";
import { api, type Playlist, type Status } from "../api";
import { Btn, Icon } from "./ui";

const NAME_MAX = 40;
const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

/** Sidebar section: tick the playlists the given presets belong to, or start a new one with them. */
export function PlaylistPicker({
  presetIds,
  playlists,
  refreshStatus,
}: {
  presetIds: string[];
  playlists: Playlist[];
  refreshStatus: () => void;
}) {
  const [name, setName] = useState<string | null>(null); // null: the "new playlist" field is closed
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const run = async (method: string, path: string, body: unknown) => {
    setBusy(true);
    setError(null);
    try {
      await api(method, path, body);
      refreshStatus();
      return true;
    } catch (e) {
      setError(message(e));
      return false;
    } finally {
      setBusy(false);
    }
  };
  const create = async () => {
    if (!busy && name?.trim() && (await run("POST", "/api/playlists", { name, presets: presetIds }))) setName(null);
  };

  return (
    <section className="flex shrink-0 flex-col gap-2 border-t border-white/5 px-4 py-3" aria-label="Playlists">
      <div className="flex items-center justify-between">
        <span className="text-xs font-medium tracking-wide text-slate-400 uppercase">Playlists</span>
        {name === null && (
          <button onClick={() => setName("")} className="flex items-center gap-1 rounded-md px-1.5 py-0.5 text-xs text-cyan-200 hover:bg-white/10">
            <Icon name="plus" className="h-3.5 w-3.5" /> New
          </button>
        )}
      </div>
      {name !== null && (
        <form
          className="flex gap-2"
          onSubmit={(e) => {
            e.preventDefault();
            create();
          }}
        >
          <input
            autoFocus
            value={name}
            maxLength={NAME_MAX}
            onChange={(e) => setName(e.target.value)}
            onKeyDown={(e) => e.key === "Escape" && setName(null)}
            placeholder="Playlist name"
            aria-label="New playlist name"
            className="min-w-0 flex-1 rounded-lg border border-white/10 bg-ink-800 px-2 py-1 text-sm outline-none focus:border-cyan-300/60"
          />
          <Btn kind="primary" disabled={busy || !name.trim()} onClick={create}>
            Add
          </Btn>
        </form>
      )}
      {playlists.length > 0 ? (
        <div className="-mx-2 flex max-h-44 flex-col overflow-y-auto">
          {playlists.map((l) => {
            const inList = presetIds.filter((id) => l.presets.includes(id)).length;
            const on = inList === presetIds.length;
            const some = inList > 0 && !on;
            return (
              <label key={l.id} className="flex cursor-pointer items-center gap-2.5 rounded-lg px-2 py-1 hover:bg-white/5">
                <input
                  type="checkbox"
                  checked={on}
                  // A dash: only some of the selected presets are in it. Ticking adds the rest.
                  ref={(el) => {
                    if (el) el.indeterminate = some;
                  }}
                  disabled={busy}
                  onChange={() => run("PATCH", `/api/playlists/${l.id}`, { [on ? "remove" : "add"]: presetIds })}
                  className="h-4 w-4 accent-cyan-400"
                />
                <span className="min-w-0 flex-1 truncate text-sm">{l.name}</span>
                {some && (
                  <span className="text-[11px] text-slate-500">
                    {inList} of {presetIds.length}
                  </span>
                )}
              </label>
            );
          })}
        </div>
      ) : (
        name === null && <p className="text-xs text-slate-500">No playlists yet. Make one to group presets and play them on a timer.</p>
      )}
      {error && <p className="text-xs text-rose-200">{error}</p>}
    </section>
  );
}

/** Gallery bar for the playlist being shown: play, rename or delete it. */
export function PlaylistBar({
  playlist,
  count,
  status,
  refreshStatus,
  onClose,
}: {
  playlist: Playlist;
  /** Presets of the playlist that exist and load. */
  count: number;
  status: Status | null;
  refreshStatus: () => void;
  onClose: () => void;
}) {
  const [name, setName] = useState<string | null>(null); // null: not renaming
  const [confirm, setConfirm] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const sh = status?.shuffle;
  const playing = !!sh?.enabled && sh.mode === "playlist" && sh.playlist === playlist.id;

  const run = async (method: string, path: string, body?: unknown) => {
    setError(null);
    try {
      await api(method, path, body);
      refreshStatus();
      return true;
    } catch (e) {
      setError(message(e));
      return false;
    }
  };
  const rename = async () => {
    if (name?.trim() && (await run("PATCH", `/api/playlists/${playlist.id}`, { name }))) setName(null);
  };

  return (
    <div className="glass flex flex-wrap items-center gap-2 rounded-xl px-3 py-2">
      {name === null ? (
        <div className="min-w-0 flex-1">
          <span className="text-sm font-medium">{playlist.name}</span>
          <span className="ml-2 text-xs text-slate-400">
            {count} {count === 1 ? "preset" : "presets"}
          </span>
        </div>
      ) : (
        <form
          className="min-w-40 flex-1"
          onSubmit={(e) => {
            e.preventDefault();
            rename();
          }}
        >
          <input
            autoFocus
            value={name}
            maxLength={NAME_MAX}
            onChange={(e) => setName(e.target.value)}
            onKeyDown={(e) => e.key === "Escape" && setName(null)}
            aria-label="Playlist name"
            className="w-full rounded-lg border border-white/10 bg-ink-800 px-2 py-1 text-sm outline-none focus:border-cyan-300/60"
          />
        </form>
      )}
      {error && <span className="text-xs text-rose-200">{error}</span>}
      {name !== null ? (
        <>
          <Btn kind="primary" disabled={!name.trim()} onClick={rename}>
            Save
          </Btn>
          <Btn onClick={() => setName(null)}>Cancel</Btn>
        </>
      ) : confirm ? (
        <>
          <span className="text-xs text-slate-300">Delete this playlist? Its presets stay.</span>
          <Btn kind="danger" onClick={async () => (await run("DELETE", `/api/playlists/${playlist.id}`)) && onClose()}>
            Delete
          </Btn>
          <Btn onClick={() => setConfirm(false)}>Keep</Btn>
        </>
      ) : (
        <>
          {playing ? (
            <Btn onClick={() => run("POST", "/api/shuffle", { enabled: false })}>
              <Icon name="stop" className="h-4 w-4" /> Stop
            </Btn>
          ) : (
            <Btn
              kind="primary"
              disabled={count === 0}
              title="Play these presets in random order on the Play random timer"
              onClick={() => run("POST", "/api/shuffle", { enabled: true, mode: "playlist", playlist: playlist.id })}
            >
              <Icon name="play" className="h-4 w-4" /> Play
            </Btn>
          )}
          <Btn onClick={() => setName(playlist.name)}>Rename</Btn>
          <Btn onClick={() => setConfirm(true)}>Delete</Btn>
        </>
      )}
    </div>
  );
}
