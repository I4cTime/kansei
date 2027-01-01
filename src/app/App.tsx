import { useEffect } from "react";
import { OverlayHost } from "./OverlayHost";
import { Sidebar } from "./Sidebar";
import { TabRail } from "./TabRail";
import { Scratchpad } from "./Scratchpad";
import { startScratch } from "./scratchState";
import { TerminalArea } from "./TerminalArea";
import { CanvasPane } from "../canvas/CanvasPane";
import { startCanvas } from "../canvas/state";
import { ToastHost } from "./ToastHost";
import { installShortcuts } from "./keyboard";
import { installDriver } from "./driver";
import { loadPrefs } from "./prefs";
import { toastError } from "./store";
import { restoreTabs } from "./tabs";
import { startPtyRouting } from "./terminals";
import { startActivity } from "./activity";
import { startTheme } from "./theme/apply";
import { startWorkspaces } from "../panels/projects/workspaceStore";
import { startBoard } from "../panels/board/actions";
import { startCalendar } from "../panels/calendar/actions";
import { startMcpHealth } from "../panels/mcps/health";
import { startWatch } from "./watch";

let booted = false;
async function boot() {
  if (booted) return;
  booted = true;
  try {
    await startPtyRouting();
  } catch (e) {
    toastError(e, "Could not listen for terminal output");
  }
  await loadPrefs();
  startActivity().catch((e) => toastError(e, "Could not listen for tab status"));
  startTheme();
  startWorkspaces();
  startBoard();
  startCalendar();
  startMcpHealth().catch((e) => toastError(e, "Could not listen for MCP health results"));
  startWatch().catch((e) => toastError(e, "Could not start file watching"));
  const restored = await restoreTabs();
  startScratch();
  startCanvas(restored).catch((e) => toastError(e, "Could not listen for canvas cards"));
}

export default function App() {
  useEffect(() => {
    void boot();
  }, []);

  useEffect(() => installShortcuts(), []);
  useEffect(() => installDriver(), []);

  return (
    <div className="flex h-full w-full overflow-hidden bg-bg text-fg">
      <Sidebar />
      <main className="relative flex min-w-0 flex-1 flex-col">
        <TabRail />
        <Scratchpad />
        <div data-canvas-row className="flex min-h-0 flex-1">
          <TerminalArea />
          <CanvasPane />
        </div>
        <OverlayHost />
      </main>
      <ToastHost />
    </div>
  );
}
