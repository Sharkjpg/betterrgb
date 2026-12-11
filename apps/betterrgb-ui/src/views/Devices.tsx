import { useEffect, useState } from "react";
import { api, get, type Device, type Status } from "../api";
import { Btn, Panel, Switch } from "../components/ui";

const KIND_ICON: Record<string, string> = {
  fan: "◎",
  ledstrip: "━",
  gpu: "▭",
  keyboard: "⌨",
  mouse: "🖱",
  motherboard: "▦",
  dram: "▤",
  cooler: "◉",
  headset: "🎧",
  case: "▢",
  speaker: "◖",
  light: "✦",
};

export default function Devices({ status, refreshStatus }: { status: Status | null; refreshStatus: () => void }) {
  const [devices, setDevices] = useState<Device[]>([]);
  const [orgb, setOrgb] = useState({ host: "127.0.0.1", port: 6742, autostart: true });

  const load = () => get<Device[]>("/api/devices").then(setDevices).catch(() => {});
  useEffect(() => {
    load();
    const t = setInterval(load, 1000);
    return () => clearInterval(t);
  }, []);
  useEffect(() => {
    if (status?.config.openrgb) setOrgb({ ...status.config.openrgb });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [status?.config.openrgb.host, status?.config.openrgb.port, status?.config.openrgb.autostart]);

  const patch = async (key: string, body: object) => {
    setDevices((ds) => ds.map((d) => (d.key === key ? { ...d, ...body } : d)));
    await api("PATCH", `/api/devices/${encodeURIComponent(key)}`, body).catch(() => {});
    load();
  };

  const settings = async (body: object) => {
    await api("POST", "/api/settings", body).catch(() => {});
    refreshStatus();
    setTimeout(load, 600);
  };

  const backend = status?.config.backend ?? "openrgb";
  const st = status?.backend.status;
  const dot = st?.state === "connected" ? "bg-emerald-400" : st?.state === "connecting" ? "bg-amber-400" : "bg-rose-400";
  const totalLeds = devices.reduce((a, d) => a + d.led_count, 0);

  return (
    <div className="flex h-full flex-col gap-4 overflow-y-auto pr-1">
      <Panel className="flex flex-wrap items-center gap-6 p-4">
        <div className="flex min-w-64 flex-1 items-center gap-3">
          <span className={`h-2.5 w-2.5 rounded-full ${dot}`} />
          <div>
            <div className="text-sm font-medium">{backend === "openrgb" ? "OpenRGB SDK" : "Mock hardware"}</div>
            <div className="text-xs text-slate-400">{st?.detail ?? "…"}</div>
          </div>
        </div>
        <div className="flex items-center gap-1 rounded-xl bg-white/5 p-1 text-sm">
          {(["openrgb", "mock"] as const).map((b) => (
            <button
              key={b}
              onClick={() => settings({ backend: b })}
              className={`rounded-lg px-3 py-1 ${backend === b ? "bg-white/15" : "text-slate-400 hover:text-slate-200"}`}
            >
              {b === "openrgb" ? "OpenRGB" : "Mock"}
            </button>
          ))}
        </div>
        {backend === "openrgb" ? (
          <div className="flex flex-wrap items-center gap-2 text-sm">
            <input
              value={orgb.host}
              onChange={(e) => setOrgb({ ...orgb, host: e.target.value })}
              className="w-32 rounded-lg border border-white/10 bg-ink-800 px-2 py-1"
              aria-label="OpenRGB host"
            />
            <input
              value={orgb.port}
              type="number"
              onChange={(e) => setOrgb({ ...orgb, port: Number(e.target.value) })}
              className="w-20 rounded-lg border border-white/10 bg-ink-800 px-2 py-1"
              aria-label="OpenRGB port"
            />
            <span className="flex items-center gap-2 text-xs text-slate-300">
              Auto-start <Switch on={orgb.autostart} onChange={(v) => setOrgb({ ...orgb, autostart: v })} />
            </span>
            <Btn onClick={() => settings({ openrgb: orgb })}>Apply</Btn>
          </div>
        ) : (
          <select
            value={status?.config.mock_profile ?? "default"}
            onChange={(e) => settings({ mock_profile: e.target.value })}
            className="rounded-lg border border-white/10 bg-ink-800 px-2 py-1 text-sm"
          >
            <option value="default">Demo rig (225 LEDs)</option>
            <option value="bench500">Benchmark rig (500 LEDs)</option>
          </select>
        )}
      </Panel>

      <div className="flex items-baseline justify-between px-1">
        <h2 className="text-lg font-semibold">Devices</h2>
        <span className="text-xs text-slate-400">
          {devices.length} devices · {totalLeds} LEDs
        </span>
      </div>

      {devices.length === 0 && (
        <Panel className="p-6 text-sm text-slate-300">
          {backend === "openrgb" ? (
            <>
              No devices yet. BetterRGB talks to OpenRGB's SDK server; it starts <code className="text-cyan-200">openrgb --server</code> in the
              background when OpenRGB is installed. If you run OpenRGB yourself, enable <i>SDK Server</i> in its settings. Switch to
              <b> Mock</b> to try BetterRGB without hardware.
            </>
          ) : (
            "Loading mock devices…"
          )}
        </Panel>
      )}

      <div className="grid grid-cols-[repeat(auto-fill,minmax(340px,1fr))] gap-3">
        {devices.map((d) => (
          <Panel key={d.key} className={`flex flex-col gap-3 p-4 ${d.enabled ? "" : "opacity-60"}`}>
            <div className="flex items-start gap-3">
              <div className="flex h-10 w-10 shrink-0 items-center justify-center rounded-xl bg-white/5 text-lg">{KIND_ICON[d.kind] ?? "●"}</div>
              <div className="min-w-0 flex-1">
                <div className="truncate font-medium">{d.name}</div>
                <div className="truncate text-xs text-slate-400">
                  {d.vendor || d.kind} · {d.led_count} LEDs · {d.zones.length} zone{d.zones.length === 1 ? "" : "s"}
                </div>
              </div>
              <Switch on={d.enabled} onChange={(v) => patch(d.key, { enabled: v })} label={`Enable ${d.name}`} />
            </div>
            <div className="flex flex-wrap gap-2 text-[11px]">
              <span className="rounded-md bg-white/5 px-2 py-0.5 text-slate-300">{d.bus_label}</span>
              <span className={`rounded-md px-2 py-0.5 ${d.stats.idle ? "bg-white/5 text-slate-400" : "bg-cyan-400/10 text-cyan-200"}`}>
                {d.enabled ? `${d.stats.fps.toFixed(0)} FPS${d.stats.idle ? " (idle, unchanged)" : ""}` : "off"}
              </span>
              {d.stats.errors > 0 && (
                <span className="rounded-md bg-rose-500/15 px-2 py-0.5 text-rose-200" title={d.stats.last_error ?? ""}>
                  {d.stats.errors} errors
                </span>
              )}
              {d.location && <span className="truncate text-slate-500">{d.location}</span>}
            </div>
            <label className="flex items-center gap-3 text-xs">
              <span className="w-20 text-slate-300">FPS cap</span>
              <select
                value={d.fps_auto ? "auto" : String(d.fps_cap)}
                onChange={(e) => patch(d.key, { fps_cap: e.target.value === "auto" ? null : Number(e.target.value) })}
                className="rounded-lg border border-white/10 bg-ink-800 px-2 py-1"
              >
                <option value="auto">Auto ({d.fps_default})</option>
                {[5, 10, 15, 20, 30, 45, 60].map((f) => (
                  <option key={f} value={f}>
                    {f}
                  </option>
                ))}
              </select>
              <span className="text-slate-500">sent {d.stats.sent} · skipped {d.stats.skipped}</span>
            </label>
            <label className="flex items-center gap-3 text-xs">
              <span className="w-20 text-slate-300">Brightness</span>
              <input
                type="range"
                min={0}
                max={100}
                value={d.brightness}
                onChange={(e) => patch(d.key, { brightness: Number(e.target.value) })}
                className="flex-1"
              />
              <span className="w-9 text-right font-mono text-slate-400">{d.brightness}%</span>
            </label>
          </Panel>
        ))}
      </div>
    </div>
  );
}
