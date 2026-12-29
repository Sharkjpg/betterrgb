import { useEffect, useRef, useState } from "react";
import { api, debounce, get, identify, type Device, type Status } from "../api";
import { Btn, Panel, Switch } from "../components/ui";
import { ZoneWiring } from "../components/ZoneWiring";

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

// The device fields this view edits; a null FPS cap means Auto.
type DeviceEdit = { enabled?: boolean; brightness?: number; fps_cap?: number | null };

// Lists devices with their controls and warns when the list cannot refresh.
export default function Devices({ status, refreshStatus }: { status: Status | null; refreshStatus: () => void }) {
  // A successful empty list also counts as previously loaded data.
  const [listState, setListState] = useState<"loading" | "ready" | "unavailable" | "stale">("loading");
  const [devices, setDevices] = useState<Device[]>([]);
  const [orgb, setOrgb] = useState({ host: "127.0.0.1", port: 6742, autostart: true, executable: "" });
  const [starting, setStarting] = useState(false);
  const [startMsg, setStartMsg] = useState<{ ok: boolean; text: string } | null>(null);
  const [resyncMsg, setResyncMsg] = useState<{ ok: boolean; text: string } | null>(null);
  const [openWiring, setOpenWiring] = useState<Record<string, boolean>>({});

  // Counts finished PATCHes, so a device list can tell whether it was requested before one of them.
  const settled = useRef(0);
  // Per device: a brightness waiting to be sent, PATCHes in flight, the last finish and the debounced sender.
  const edits = useRef(new Map<string, { queued: boolean; inFlight: number; settledAt: number; push: (brightness: number) => void }>());

  // Numbers each list request and remembers the newest answered one, as polls can settle out of order.
  const requested = useRef(0);
  const answered = useRef(0);

  // Refreshes the list without losing pending edits or clearing devices on failure.
  const load = () => {
    // Snapshot completed edits before starting the request.
    const since = settled.current;
    const request = ++requested.current;
    return get<Device[]>("/api/devices")
      // Clear any warning when the daemon returns a list.
      .then((next) => {
        // A newer request has already answered, so this list is outdated.
        if (request < answered.current) return;
        answered.current = request;
        setListState("ready");
        // Keeps the local copy of a device that this answer may be out of date for.
        const merge = (d: Device, prev: Device[]) => {
          // Outdated means an edit is queued, in flight, or finished after this request began.
          const edit = edits.current.get(d.key);
          const stale = edit && (edit.queued || edit.inFlight > 0 || edit.settledAt > since);
          return (stale && prev.find((p) => p.key === d.key)) || d;
        };
        // Merge device by device, so an edit on one never holds back the others.
        setDevices((prev) => next.map((d) => merge(d, prev)));
      })
      // Polling can outlive the render that started it, so use the latest state.
      .catch(() => {
        // A late failure must not mark a newer list as stale.
        if (request < answered.current) return;
        answered.current = request;
        // Repeated failures keep the same warning until a refresh succeeds.
        setListState((state) => (state === "ready" || state === "stale" ? "stale" : "unavailable"));
      });
  };
  // Loads on mount, then refreshes every second while the page is visible.
  useEffect(() => {
    load();
    // Skips the scheduled request while the window is hidden.
    const t = setInterval(() => {
      if (!document.hidden) load();
    }, 1000);
    // Refreshes at once on return, without waiting for the next tick.
    const onVisibility = () => {
      if (!document.hidden) load();
    };
    document.addEventListener("visibilitychange", onVisibility);
    // Stops both the timer and the listener on unmount.
    return () => {
      clearInterval(t);
      document.removeEventListener("visibilitychange", onVisibility);
    };
  }, []);
  useEffect(() => {
    if (status?.config.openrgb) setOrgb({ ...status.config.openrgb });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [status?.config.openrgb.host, status?.config.openrgb.port, status?.config.openrgb.autostart, status?.config.openrgb.executable]);

  // Returns a device's edit record, creating it on first use.
  const editFor = (key: string) => {
    let edit = edits.current.get(key);
    // Each device has its own timer, so dragging one slider never cancels another's pending value.
    if (!edit) {
      // Sends the newest brightness once the slider has rested for 50 ms.
      const push = debounce((brightness: number) => {
        // Count the request as in flight before clearing the queued mark, so the guard has no gap.
        void send(key, { brightness });
        edits.current.get(key)!.queued = false;
      }, 50);
      edit = { queued: false, inFlight: 0, settledAt: 0, push };
      edits.current.set(key, edit);
    }
    return edit;
  };

  // Sends one edit, then re-reads the daemon's values, which also undoes the local change if it failed.
  const send = async (key: string, body: DeviceEdit) => {
    const edit = editFor(key);
    edit.inFlight++;
    await api("PATCH", `/api/devices/${encodeURIComponent(key)}`, body).catch(() => {});
    // Mark the finish first, so this reload is new enough to replace the local copy.
    edit.inFlight--;
    edit.settledAt = ++settled.current;
    load();
  };

  // Shows an edit at once and sends it; brightness is debounced because a drag fires many changes.
  const patch = (key: string, body: DeviceEdit) => {
    // The daemon reports Auto as a flag next to the effective rate, so mirror both locally.
    const { fps_cap, ...rest } = body;
    // Both FPS fields to merge into the local device; none when the rate is not being edited.
    const fps = (d: Device) => (fps_cap === undefined ? {} : { fps_auto: fps_cap === null, fps_cap: fps_cap ?? d.fps_default });
    setDevices((ds) => ds.map((d) => (d.key === key ? { ...d, ...rest, ...fps(d) } : d)));
    // Everything except brightness goes out immediately.
    if (body.brightness === undefined) {
      void send(key, body);
      return;
    }
    const edit = editFor(key);
    edit.queued = true;
    edit.push(body.brightness);
  };

  const settings = async (body: object) => {
    await api("POST", "/api/settings", body).catch(() => {});
    refreshStatus();
    setTimeout(load, 600);
  };

  const startOpenRgb = async () => {
    setStarting(true);
    setStartMsg(null);
    try {
      const r = await api<{ message: string }>("POST", "/api/openrgb/start");
      setStartMsg({ ok: true, text: r.message });
    } catch (e) {
      setStartMsg({ ok: false, text: e instanceof Error ? e.message : String(e) });
    } finally {
      setStarting(false);
      refreshStatus();
      setTimeout(load, 1500);
    }
  };

  const resync = async () => {
    setResyncMsg(null);
    try {
      const r = await api<{ message: string }>("POST", "/api/resync");
      setResyncMsg({ ok: true, text: r.message });
    } catch (e) {
      setResyncMsg({ ok: false, text: e instanceof Error ? e.message : String(e) });
    }
    setTimeout(load, 300);
  };

  const ident = status?.identify ?? null;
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
            {status?.sleeping && (
              <div className="text-[11px] text-emerald-300/80" title="The active preset does not change over time, so nothing is rendered until you change something">
                Static preset: rendering paused, 0% CPU
              </div>
            )}
          </div>
        </div>
        <Btn onClick={resync} title="Another RGB app took over? Re-apply direct mode and resend the current lighting to every device">
          Resync hardware
        </Btn>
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
            <input
              value={orgb.executable}
              onChange={(e) => setOrgb({ ...orgb, executable: e.target.value })}
              placeholder="OpenRGB.exe path (optional)"
              className="w-56 rounded-lg border border-white/10 bg-ink-800 px-2 py-1"
              aria-label="OpenRGB executable path"
              title="Full path to OpenRGB, used by Start OpenRGB and auto-start. Leave empty to search the usual install folders and PATH."
            />
            <Btn onClick={() => settings({ openrgb: orgb })}>Apply</Btn>
            <Btn
              kind="primary"
              onClick={startOpenRgb}
              disabled={starting || st?.state === "connected"}
              title={st?.state === "connected" ? "The OpenRGB server is already running" : "Start the OpenRGB SDK server now"}
            >
              {starting ? "Starting…" : "Start OpenRGB"}
            </Btn>
          </div>
        ) : (
          <select
            value={status?.config.mock_profile ?? "default"}
            onChange={(e) => settings({ mock_profile: e.target.value })}
            className="rounded-lg border border-white/10 bg-ink-800 px-2 py-1 text-sm"
          >
            <option value="default">Demo rig (225 LEDs)</option>
            <option value="bench500">Benchmark rig (500 LEDs)</option>
            <option value="hub">ARGB hub (164 LEDs)</option>
          </select>
        )}
        {backend === "openrgb" && startMsg && (
          <div className={`w-full text-xs ${startMsg.ok ? "text-emerald-300" : "text-rose-300"}`}>{startMsg.text}</div>
        )}
        {resyncMsg && <div className={`w-full text-xs ${resyncMsg.ok ? "text-emerald-300" : "text-rose-300"}`}>{resyncMsg.text}</div>}
        {backend === "openrgb" && (
          <span
            className="flex w-full items-center gap-2 text-xs text-slate-400"
            title="Drive keyboards directly over USB, next to OpenRGB: open-source QMK keyboards with VialRGB or QMK-OpenRGB firmware (per key), any VIA-enabled QMK keyboard such as Keychron (one color), and the Redragon K686 Pro. Found automatically on any USB id; nothing is saved to the keyboard. Close VIA, Vial or the vendor app while BetterRGB runs."
          >
            <Switch on={status?.native_hid ?? true} onChange={(v) => settings({ native_hid: v })} label="Native keyboard drivers" />
            Native keyboard drivers (QMK / Vial / VIA, K686 Pro)
          </span>
        )}
        <span
          className="flex w-full items-center gap-2 text-xs text-slate-400"
          title="GPU lighting is the most expensive to update (each frame costs OpenRGB tens of milliseconds of CPU). When on, GPUs get the preset's colors once when you switch presets or change brightness or settings, and stay static instead of animating."
        >
          <Switch on={status?.static_gpu ?? false} onChange={(v) => settings({ static_gpu: v })} label="Static GPU lighting" />
          Static GPU lighting (set once per preset, saves CPU)
        </span>
      </Panel>

      <div className="flex items-baseline justify-between px-1">
        <h2 className="text-lg font-semibold">Devices</h2>
        <span className="text-xs text-slate-400">
          {devices.length} devices · {totalLeds} LEDs
        </span>
      </div>

      {
        // A failed request shows a first-load or stale-list warning instead of suggesting setup changes.
      }
      {listState === "unavailable" || listState === "stale" ? (
        <p role="status" className="px-1 text-sm text-amber-300">
          {listState === "unavailable" ? "Couldn’t load devices. Retrying…" : devices.length === 0 ? "Couldn’t refresh devices. Retrying…" : "Couldn’t refresh devices. Showing the last known list."}
        </p>
      ) : devices.length === 0 && (
        <Panel className="p-6 text-sm text-slate-300">
          {backend === "openrgb" ? (
            <>
              No devices yet. BetterRGB talks to OpenRGB's SDK server; it starts <code className="text-cyan-200">openrgb --server</code> in the
              background when OpenRGB is installed, or press <b>Start OpenRGB</b> above. If you run OpenRGB yourself, enable <i>SDK Server</i> in its settings. Switch to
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
              <button
                type="button"
                onClick={() => identify(d.key, null).then(refreshStatus).catch(() => {})}
                className={`rounded-lg px-2 py-1 text-xs ${ident?.device === d.key && ident.zone === null ? "bg-amber-400/25 text-amber-100" : "bg-white/5 text-slate-300 hover:bg-white/10"}`}
                title="Light only this device for 6 s (first LED green, last LED red); everything else goes dark"
              >
                Identify
              </button>
              <Switch on={d.enabled} onChange={(v) => patch(d.key, { enabled: v })} label={`Enable ${d.name}`} />
            </div>
            <div className="flex flex-wrap gap-2 text-[11px]">
              <span className="rounded-md bg-white/5 px-2 py-0.5 text-slate-300">{d.bus_label}</span>
              {d.native && (
                <span className="rounded-md bg-violet-400/15 px-2 py-0.5 text-violet-200" title="Driven by BetterRGB's built-in USB HID driver (no OpenRGB needed)">
                  native
                </span>
              )}
              <span className={`rounded-md px-2 py-0.5 ${d.stats.idle ? "bg-white/5 text-slate-400" : "bg-cyan-400/10 text-cyan-200"}`}>
                {d.enabled ? (d.stats.held ? "Static (updates on preset change)" : `${d.stats.fps.toFixed(0)} FPS${d.stats.idle ? " (idle, unchanged)" : ""}`) : "off"}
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
            <div className="flex flex-col gap-1.5">
              <button
                type="button"
                onClick={() => setOpenWiring((o) => ({ ...o, [d.key]: !o[d.key] }))}
                className="self-start text-xs text-slate-400 hover:text-slate-200"
              >
                {openWiring[d.key] ? "▾" : "▸"} Channels &amp; wiring
                {d.zones.some((z) => z.reverse || z.color_order !== "RGB") && <span className="ml-1 text-cyan-300">•</span>}
              </button>
              {openWiring[d.key] && (
                <ZoneWiring deviceKey={d.key} zones={d.zones} identifying={ident?.device === d.key ? ident.zone : undefined} onChanged={() => { load(); refreshStatus(); }} />
              )}
            </div>
          </Panel>
        ))}
      </div>
    </div>
  );
}
