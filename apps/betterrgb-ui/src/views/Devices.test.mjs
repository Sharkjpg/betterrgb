// Tests how the Devices view polls its list and reports failures: node --test src/views/Devices.test.mjs
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { test } from "node:test";
import ts from "typescript";

// Compile the view to CommonJS so that its imports can be replaced.
const require = createRequire(import.meta.url);
const source = readFileSync(new URL("./Devices.tsx", import.meta.url), "utf8");
const { outputText } = ts.transpileModule(source, {
  compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022, jsx: ts.JsxEmit.ReactJSX },
});

// One listed device with the fields the view reads.
const device = {
  key: "a", name: "Fan", kind: "fan", vendor: "", led_count: 1, zones: [], enabled: true, brightness: 50,
  fps_cap: 30, fps_auto: true, fps_default: 30, stats: { fps: 0, sent: 0, skipped: 0, errors: 0, idle: true },
};

// Stands in for the browser page, whose visibility the view watches.
const page = Object.assign(new EventTarget(), { hidden: false });
globalThis.document = page;

// Renders the view with stand-in hooks, so each list request can be settled by hand.
function mount() {
  const slots = [];
  const requests = [];
  const effects = [];
  let cursor = 0;
  // Returns the value kept for this hook position, creating it on the first render.
  const slot = (init) => {
    const i = cursor++;
    if (!(i in slots)) slots[i] = init();
    return slots[i];
  };
  const hooks = {
    // Keeps state between renders and applies updater functions.
    useState: (initial) => {
      const cell = slot(() => ({ value: initial }));
      return [cell.value, (next) => (cell.value = typeof next === "function" ? next(cell.value) : next)];
    },
    // Keeps one mutable object per hook position.
    useRef: (initial) => slot(() => ({ current: initial })),
    // Collects effects so that only the first render's are run.
    useEffect: (run) => effects.push(run),
  };
  // Stands in for the daemon client: every list request stays pending until the test settles it.
  const api = {
    get: () => new Promise((resolve, reject) => requests.push({ resolve, reject })),
    debounce: (fn) => fn,
  };
  // Swaps React, the client and the child components for stand-ins.
  const load = (id) => {
    if (id === "react") return hooks;
    if (id === "../api") return api;
    if (id.startsWith("../components/")) return { Btn: "btn", Panel: "panel", Switch: "switch", ZoneWiring: "wiring" };
    return require(id);
  };
  const module = { exports: {} };
  new Function("require", "module", "exports", outputText)(load, module, module.exports);

  // Renders once and returns the element tree.
  const render = () => {
    cursor = 0;
    effects.length = 0;
    return module.exports.default({ status: null, refreshStatus() {} });
  };
  render();
  // The first effect starts polling; its cleanup stops the timer straight away.
  const stop = effects[0]();
  stop();
  const poll = effects[0];

  // Summarises what the user sees: the warning, the device rows and the empty-list panel.
  const view = () => {
    const seen = { warning: null, rows: 0, empty: false };
    // Walks the element tree looking for those three things.
    const walk = (node) => {
      if (Array.isArray(node)) return node.forEach(walk);
      if (!node?.props) return;
      // Record the warning, each keyed device panel and the setup panel.
      if (node.props.role === "status") seen.warning = node.props.children;
      if (node.type === "panel" && node.key !== null) seen.rows++;
      if (node.type === "panel" && node.props.className === "p-6 text-sm text-slate-300") seen.empty = true;
      walk(node.props.children);
    };
    walk(render());
    return seen;
  };
  // Starts another request the way the poll timer does.
  const request = () => {
    poll()();
    return requests.at(-1);
  };
  return { first: requests[0], request, requests, poll, view };
}

// Lets the settled request's handlers run.
const flush = () => new Promise((done) => setImmediate(done));
const unavailable = "Couldn’t load devices. Retrying…";
const stale = "Couldn’t refresh devices. Showing the last known list.";

// The task's acceptance sequence: reject, resolve, reject, resolve.
test("warns on failure, keeps the last list and clears the warning on success", async () => {
  const { first, request, view } = mount();
  first.reject(new Error("down"));
  await flush();
  assert.deepEqual(view(), { warning: unavailable, rows: 0, empty: false });

  // The daemon answers with one device.
  request().resolve([device]);
  await flush();
  assert.deepEqual(view(), { warning: null, rows: 1, empty: false });

  // A failed refresh keeps the row.
  request().reject(new Error("down"));
  await flush();
  assert.deepEqual(view(), { warning: stale, rows: 1, empty: false });

  // Recovery clears the warning.
  request().resolve([device]);
  await flush();
  assert.deepEqual(view(), { warning: null, rows: 1, empty: false });
});

// A request that settles after a newer one must change nothing.
test("ignores answers and failures that arrive out of order", async () => {
  const { first, request, view } = mount();
  const second = request();
  second.resolve([device]);
  await flush();
  first.reject(new Error("timeout"));
  await flush();
  assert.deepEqual(view(), { warning: null, rows: 1, empty: false });

  // An old list must neither clear a newer warning nor replace the rows.
  const old = request();
  request().reject(new Error("down"));
  await flush();
  old.resolve([]);
  await flush();
  assert.deepEqual(view(), { warning: stale, rows: 1, empty: false });
});

// Slow requests overlap every poll, so an older answer still counts until a newer one arrives.
test("applies an answer while a newer request is still pending", async () => {
  const { first, request, view } = mount();
  request();
  first.resolve([device]);
  await flush();
  assert.deepEqual(view(), { warning: null, rows: 1, empty: false });
});

// An empty cached list has nothing to show, so the warning must not claim otherwise.
test("does not mention a last known list when it was empty", async () => {
  const { first, request, view } = mount();
  first.resolve([]);
  await flush();
  request().reject(new Error("down"));
  await flush();
  assert.deepEqual(view(), { warning: "Couldn’t refresh devices. Retrying…", rows: 0, empty: false });
});

// A hidden window must stay quiet, then catch up as soon as it is shown again.
test("pauses polling while hidden and refreshes on becoming visible", (t) => {
  // Fake the timer before the effect starts it, then keep that effect mounted.
  t.mock.timers.enable({ apis: ["setInterval"] });
  const { requests, poll } = mount();
  const stop = poll();
  // Shows or hides the page the way the browser reports it.
  const setHidden = (hidden) => {
    page.hidden = hidden;
    page.dispatchEvent(new Event("visibilitychange"));
  };

  // Neither hiding the page nor the ticks that follow send a request.
  let sent = requests.length;
  setHidden(true);
  t.mock.timers.tick(5000);
  assert.equal(requests.length, sent);

  // Returning sends exactly one request at once.
  setHidden(false);
  assert.equal(requests.length, ++sent);

  // The one-second refresh carries on.
  t.mock.timers.tick(1000);
  assert.equal(requests.length, ++sent);

  // After unmount, neither the timer nor the listener sends anything.
  stop();
  setHidden(true);
  setHidden(false);
  t.mock.timers.tick(5000);
  assert.equal(requests.length, sent);
});
