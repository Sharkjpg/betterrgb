import { useCallback, useEffect, useState } from "react";
import { api, connect, get, openPresetsFolder, type Status } from "./api";
import { Btn, Icon } from "./components/ui";
import { PlayRandomButton } from "./components/PlayRandom";
import Gallery from "./views/Gallery";
import LayoutView from "./views/Layout";
import Devices from "./views/Devices";
import Studio from "./views/Studio";

type View = "gallery" | "layout" | "devices" | "studio";

const NAV: { id: View; label: string; icon: string }[] = [
  { id: "gallery", label: "Presets", icon: "grid" },
  { id: "layout", label: "Layout", icon: "layout" },
  { id: "devices", label: "Devices", icon: "chip" },
  { id: "studio", label: "Studio", icon: "code" },
];

export default function App() {
  const [ready, setReady] = useState(false);
  const [failure, setFailure] = useState<string | null>(null);
  const [status, setStatus] = useState<Status | null>(null);
  const [view, setView] = useState<View>("gallery");
  const [studioId, setStudioId] = useState<string | null>(null);
  const [studioKey, setStudioKey] = useState(0);

  const start = useCallback(async () => {
    setFailure(null);
    try {
      await connect();
      setStatus(await get<Status>("/api/status"));
      setReady(true);
    } catch (e) {
      setFailure(String(e));
    }
  }, []);

  const refreshStatus = useCallback(() => {
    get<Status>("/api/status")
      .then((s) => {
        setStatus(s);
        setFailure(null);
      })
      .catch((e) => setFailure(String(e)));
  }, []);

  useEffect(() => {
    start();
  }, [start]);

  useEffect(() => {
    if (!ready) return;
    const t = setInterval(() => !document.hidden && refreshStatus(), 1500);
    return () => clearInterval(t);
  }, [ready, refreshStatus]);

  if (!ready) {
    return (
      <div className="flex h-full items-center justify-center">
        <div className="glass flex max-w-md flex-col items-center gap-4 rounded-3xl p-8 text-center">
          <div className="glow-ring h-14 w-14 rounded-full" />
          <h1 className="text-xl font-semibold">BetterRGB</h1>
          {failure ? (
            <>
              <p className="text-sm text-slate-300">Couldn't reach the lighting engine.</p>
              <p className="font-mono text-xs text-rose-200">{failure}</p>
              <Btn kind="primary" onClick={start}>
                Try again
              </Btn>
            </>
          ) : (
            <p className="text-sm text-slate-400">Starting the lighting engine…</p>
          )}
        </div>
      </div>
    );
  }

  const st = status?.backend.status;
  const dot = st?.state === "connected" ? "bg-emerald-400" : st?.state === "connecting" ? "bg-amber-400" : "bg-rose-400";

  const editInStudio = (id: string) => {
    setStudioId(id);
    setStudioKey((k) => k + 1);
    setView("studio");
  };

  return (
    <div className="flex h-full">
      <nav className="flex w-56 shrink-0 flex-col gap-1 border-r border-white/5 bg-black/20 p-3">
        <div className="mb-5 flex items-center gap-3 px-2 pt-2">
          <div className="glow-ring h-8 w-8 rounded-full" />
          <div>
            <div className="font-semibold tracking-tight">BetterRGB</div>
            <div className="text-[11px] text-slate-500">v{status?.version}</div>
          </div>
        </div>
        {NAV.map((n) => (
          <button
            key={n.id}
            onClick={() => setView(n.id)}
            className={`flex items-center gap-3 rounded-xl px-3 py-2 text-sm transition ${
              view === n.id ? "bg-white/10 text-white" : "text-slate-400 hover:bg-white/5 hover:text-slate-200"
            }`}
          >
            <Icon name={n.icon} className="h-4 w-4" />
            {n.label}
          </button>
        ))}
        <div className="mt-auto flex flex-col gap-2 px-2 pb-1 text-[11px] text-slate-500">
          <div className="flex items-center gap-2">
            <span className={`h-2 w-2 rounded-full ${dot}`} />
            <span className="truncate" title={st?.detail}>
              {status?.backend.id === "mock" ? "Mock hardware" : "OpenRGB"}: {st?.state}
            </span>
          </div>
          <div>
            {status?.devices} devices · {status?.leds} LEDs
          </div>
          <div>Closing this window frees all UI memory; lighting keeps running from the tray.</div>
        </div>
      </nav>

      <main className="flex min-w-0 flex-1 flex-col">
        <header className="flex items-center gap-4 border-b border-white/5 px-5 py-3">
          <div className="min-w-0 flex-1">
            <div className="text-xs text-slate-500">Now playing</div>
            <div className="truncate font-medium">
              {status?.active?.name ?? "Nothing"}
              {status?.active_error && <span className="ml-2 text-xs text-rose-300">({status.active_error.kind} error)</span>}
            </div>
          </div>
          <label className="flex items-center gap-2 text-xs text-slate-300" title="Global brightness">
            <Icon name="sun" className="h-4 w-4" />
            <input
              type="range"
              min={0}
              max={100}
              value={status?.brightness ?? 100}
              onChange={(e) => {
                const b = Number(e.target.value);
                setStatus((s) => (s ? { ...s, brightness: b } : s));
                api("POST", "/api/settings", { brightness: b }).catch(() => {});
              }}
              className="w-32"
            />
            <span className="w-8 font-mono">{status?.brightness}%</span>
          </label>
          <PlayRandomButton status={status} refreshStatus={refreshStatus} />
          <Btn
            onClick={async () => {
              await api("POST", "/api/settings", { paused: !status?.paused }).catch(() => {});
              refreshStatus();
            }}
            title={status?.paused ? "Resume lighting" : "Pause lighting"}
          >
            <Icon name={status?.paused ? "play" : "pause"} className="h-4 w-4" />
            {status?.paused ? "Resume" : "Pause"}
          </Btn>
          <Btn onClick={() => status && openPresetsFolder(status.presets_dir)} title={status?.presets_dir}>
            <Icon name="folder" className="h-4 w-4" /> Presets folder
          </Btn>
        </header>
        {failure && (
          <div className="mx-5 mt-3 rounded-xl bg-rose-500/10 px-3 py-2 text-xs text-rose-200">
            Lost contact with the lighting engine: {failure}
          </div>
        )}
        <div className="min-h-0 flex-1 p-5">
          {view === "gallery" && <Gallery status={status} refreshStatus={refreshStatus} onEdit={editInStudio} />}
          {view === "layout" && <LayoutView status={status} />}
          {view === "devices" && <Devices status={status} refreshStatus={refreshStatus} />}
          {view === "studio" && <Studio key={studioKey} initialId={studioId} refreshStatus={refreshStatus} />}
        </div>
      </main>
    </div>
  );
}
