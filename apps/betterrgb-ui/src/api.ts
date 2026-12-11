// Thin client for the BetterRGB daemon's local HTTP API (127.0.0.1 + per-run token).

export type Rgb = string; // "#rrggbb"
export type ParamValue = number | boolean | string;
export type Params = Record<string, ParamValue>;

export type Control =
  | { type: "slider"; id: string; label: string; min: number; max: number; step: number; default: number }
  | { type: "color"; id: string; label: string; default: Rgb }
  | { type: "toggle"; id: string; label: string; default: boolean }
  | { type: "dropdown"; id: string; label: string; options: string[]; default: string };

export interface PresetError {
  kind: "syntax" | "schema" | "runtime" | "timeout";
  message: string;
}

export interface PresetInfo {
  id: string;
  name: string;
  category: string | null;
  tags: string[];
  author: string | null;
  description: string | null;
  controls: Control[];
  params: Params | null;
  favorite: boolean;
  error: PresetError | null;
  loaded: boolean;
  revision: number;
  active: boolean;
}

export interface BackendStatus {
  state: "connected" | "connecting" | "disconnected";
  detail: string;
}

export interface Status {
  version: string;
  backend: { id: string; status: BackendStatus };
  paused: boolean;
  brightness: number;
  active: { id: string; name: string; revision: number; params: Params; controls: Control[] } | null;
  active_error: PresetError | null;
  devices: number;
  leds: number;
  frames: number;
  render_us: number;
  lua_memory: number;
  uptime: number;
  presets_dir: string;
  config: {
    backend: "openrgb" | "mock";
    mock_profile: string;
    openrgb: { host: string; port: number; autostart: boolean; executable: string; stop_on_exit: boolean };
  };
  events: string[];
}

export interface Placement {
  x: number;
  y: number;
  rotation: number;
  scale: number;
}

export interface Device {
  index: number;
  key: string;
  name: string;
  vendor: string;
  kind: string;
  bus: string;
  bus_label: string;
  location: string;
  led_count: number;
  zones: { name: string; count: number }[];
  enabled: boolean;
  brightness: number;
  fps_cap: number;
  fps_auto: boolean;
  fps_default: number;
  placement: Placement | null;
  offset: number;
  stats: { fps: number; sent: number; skipped: number; errors: number; last_error: string | null; idle: boolean };
}

export interface LayoutDevice {
  key: string;
  name: string;
  kind: string;
  enabled: boolean;
  placement: Placement;
  bounds: [number, number];
  offset: number;
  leds: [number, number][];
}

export interface Layout {
  canvas: { width: number; height: number };
  devices: LayoutDevice[];
}

export interface BenchResult {
  leds: number;
  frames: number;
  mean_us: number;
  p50_us: number;
  p99_us: number;
  max_us: number;
  per_led_ns: number;
  budget_us: number;
}

export interface ValidationReport {
  id: string;
  ok: boolean;
  errors: string[];
  warnings: string[];
  bench: BenchResult | null;
  logs: string[];
}

let base = "";
let token = "";
export let presetsDir: string | null = null;

const inTauri = () => typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

/** Finds (or starts) the daemon. In a plain browser (`npm run dev`), pass ?port=&token=. */
export async function connect(): Promise<void> {
  if (inTauri()) {
    const { invoke } = await import("@tauri-apps/api/core");
    const info = await invoke<{ port: number; token: string; presets_dir: string | null }>("connect");
    base = `http://127.0.0.1:${info.port}`;
    token = info.token;
    presetsDir = info.presets_dir;
  } else {
    const q = new URLSearchParams(location.search);
    const port = q.get("port") ?? "47215";
    token = q.get("token") ?? "";
    base = `http://127.0.0.1:${port}`;
  }
}

export async function openPresetsFolder(path: string) {
  if (!inTauri()) return;
  const { invoke } = await import("@tauri-apps/api/core");
  await invoke("open_presets_folder", { path });
}

export async function api<T = unknown>(method: string, path: string, body?: unknown): Promise<T> {
  const r = await fetch(base + path, {
    method,
    headers: { "X-BetterRGB-Token": token, ...(body !== undefined ? { "Content-Type": "application/json" } : {}) },
    body: body !== undefined ? JSON.stringify(body) : undefined,
  });
  const data = await r.json().catch(() => ({}));
  if (!r.ok) throw new Error((data as { error?: string }).error ?? `HTTP ${r.status}`);
  return data as T;
}

export const get = <T,>(p: string) => api<T>("GET", p);

export function b64ToBytes(b64: string): Uint8Array {
  const s = atob(b64);
  const out = new Uint8Array(s.length);
  for (let i = 0; i < s.length; i++) out[i] = s.charCodeAt(i);
  return out;
}

/** Paints packed RGB bytes (w*h*3) into a canvas of size w x h. */
export function paintRgb(canvas: HTMLCanvasElement, rgb: Uint8Array, w: number, h: number) {
  if (canvas.width !== w) canvas.width = w;
  if (canvas.height !== h) canvas.height = h;
  const ctx = canvas.getContext("2d");
  if (!ctx) return;
  const img = ctx.createImageData(w, h);
  for (let i = 0, j = 0; i < w * h; i++, j += 3) {
    img.data[i * 4] = rgb[j];
    img.data[i * 4 + 1] = rgb[j + 1];
    img.data[i * 4 + 2] = rgb[j + 2];
    img.data[i * 4 + 3] = 255;
  }
  ctx.putImageData(img, 0, 0);
}

export function debounce<A extends unknown[]>(fn: (...a: A) => void, ms: number) {
  let t: ReturnType<typeof setTimeout> | undefined;
  return (...a: A) => {
    clearTimeout(t);
    t = setTimeout(() => fn(...a), ms);
  };
}
