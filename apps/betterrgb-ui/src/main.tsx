import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "./index.css";
import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import App from "./App";

function WindowFrame() {
  if (!isTauri() || !navigator.userAgent.includes("Windows")) return <App />;
  const win = getCurrentWindow();
  return (
    <div className="flex h-full flex-col">
      <div className="flex h-8 shrink-0 bg-ink-900 text-xs border-b border-white/10">
        <div data-tauri-drag-region className="flex flex-1 items-center px-4 font-semibold">
          BetterRGB
        </div>
        <button title="Minimize" aria-label="Minimize" className="w-12 hover:bg-white/10"
          onClick={() => win.minimize()}>
          <svg aria-hidden="true" className="mx-auto" width="12" height="12" fill="none" stroke="currentColor"><path d="M1 6h10" /></svg>
        </button>
        <button title="Maximize or restore" aria-label="Maximize or restore" className="w-12 hover:bg-white/10"
          onClick={() => win.toggleMaximize()}>
          <svg aria-hidden="true" className="mx-auto" width="12" height="12" fill="none" stroke="currentColor"><path d="M1.5 1.5h9v9h-9z" /></svg>
        </button>
        <button title="Close" aria-label="Close" className="w-12 text-lg hover:bg-red-600"
          onClick={() => win.close()}>
          <svg aria-hidden="true" className="mx-auto" width="12" height="12" fill="none" stroke="currentColor"><path d="M1 1l10 10M11 1L1 11" /></svg>
        </button>
      </div>
      <div className="min-h-0 flex-1"><App /></div>
    </div>
  );
}

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <WindowFrame />
  </StrictMode>,
);
