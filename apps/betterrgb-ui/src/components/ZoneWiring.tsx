import { COLOR_ORDERS, identify, patchZone, type ColorOrder, type ZoneInfo } from "../api";
import { Switch } from "./ui";

/**
 * Per-channel calibration: identify (light just this channel), reverse the LED order and pick
 * the byte order the hardware expects. Used by the Devices and Layout views.
 */
export function ZoneWiring({
  deviceKey,
  zones,
  identifying,
  onChanged,
}: {
  deviceKey: string;
  zones: ZoneInfo[];
  /** Zone currently being identified (null = whole device, undefined = none). */
  identifying?: string | null;
  onChanged: () => void;
}) {
  const shown = zones.filter((z) => z.count > 0);
  if (shown.length === 0) return null;
  const set = async (z: ZoneInfo, body: Record<string, unknown>) => {
    await patchZone(deviceKey, z.name, body).catch(() => {});
    onChanged();
  };
  return (
    <div className="flex flex-col gap-1.5">
      {shown.map((z) => (
        <div key={z.name} className={`flex flex-wrap items-center gap-x-3 gap-y-1 rounded-lg bg-white/[0.03] px-2 py-1.5 text-xs`}>
          <span className="min-w-0 flex-1 truncate text-slate-200" title={z.display_name ? `${z.display_name} (${z.name})` : z.name}>
            {z.display_name ?? z.name}
            <span className="ml-1.5 text-slate-500">{z.count}</span>
          </span>
          <button
            type="button"
            onClick={() => identify(deviceKey, z.name).then(onChanged).catch(() => {})}
            className={`rounded-md px-2 py-0.5 ${identifying === z.name ? "bg-amber-400/25 text-amber-100" : "bg-white/5 text-slate-300 hover:bg-white/10"}`}
            title="Light only this channel for 6 s (first LED green, last LED red, the rest white); everything else goes dark"
          >
            {identifying === z.name ? "Identifying…" : "Identify"}
          </button>
          {z.reversible && (
            <span className="flex items-center gap-1.5 text-slate-400" title="The strip or fan ring is wired the other way round: run effects in the opposite direction">
              Reverse
              <Switch on={z.reverse} onChange={(v) => set(z, { reverse: v })} label={`Reverse ${z.name}`} />
            </span>
          )}
          <label className="flex items-center gap-1.5 text-slate-400" title="If red shows as green (or another color swap), pick the order the hardware uses. Most ARGB strips are GRB.">
            Order
            <select
              value={z.color_order}
              onChange={(e) => set(z, { color_order: e.target.value === "RGB" ? null : (e.target.value as ColorOrder) })}
              className="rounded-md border border-white/10 bg-ink-800 px-1 py-0.5 font-mono"
              aria-label={`Color order of ${z.name}`}
            >
              {COLOR_ORDERS.map((o) => (
                <option key={o} value={o}>
                  {o}
                </option>
              ))}
            </select>
          </label>
        </div>
      ))}
    </div>
  );
}
