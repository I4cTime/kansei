// Tab store API (atoms re-exported from tabState.ts) and persistence to
// <appData>/tabs.json: { version: 1, active: number, tabs: { title, cwd, command, args, sessionId?, canvas?, canvasOpen? }[],
// split: { right: number | null, ratio } } (split.ts; right is an index into tabs;
// sessionId is the tab's newest Claude session, resumed on restore, see resume.ts;
// canvas is the tab's canvas id and canvasOpen its pane, see src/canvas/state.ts).
// Claude tabs keep command "claude" there (never the resolved path), so a later
// prefs.claudeCommand change applies to restored tabs too.
import { open } from "@tauri-apps/plugin-dialog";
import { files, pty } from "../lib/ipc";
import { markTabSeen } from "./activity";
import { CLAUDE, prefsAtom } from "./prefs";
import { parseTabEntry, tabEntry, uniqueCanvases, type TabEntry } from "./resume";
import { basename, debounce, getPaths, joinPath, store, toastError, uuid } from "./store";
import { activeKeyAtom, getTab, renameRequestAtom, tabsAtom, tabsRestoredAtom, updateTab, type Tab } from "./tabState";
import { disposeTerminal, restartTerminal } from "./terminals";
import { afterClose, nextActiveAfterClose, setActiveKey, splitAtom, splitFromFile, splitToFile, NO_SPLIT, type SplitFile } from "./split";

export { CLAUDE } from "./prefs";
export { activeKeyAtom, activeTabAtom, renameRequestAtom, tabsAtom, tabsRestoredAtom, getTab, type Tab, type TabStatus } from "./tabState";

export type TabSpec = {
  cwd: string;
  command?: string;
  args?: string[];
  title?: string;
  /** Restore only: the remembered Claude session, resumed on the first spawn when it still has a transcript. */
  sessionId?: string | null;
  /** Restore only: the remembered canvas id; a new one without it. */
  canvas?: string;
  /** Restore only: the canvas pane was open. */
  canvasOpen?: boolean;
};

let homeDir: string | null = null;

function titleFor(cwd: string): string {
  if (homeDir && cwd.replace(/\/+$/, "") === homeDir.replace(/\/+$/, "")) return "~";
  return basename(cwd);
}

/** What a "shell" tab runs (prefs.newTabCommand = "shell", or a panel's Shell action). */
export const SHELL_COMMAND = { command: "/bin/bash", args: ["-l"] } as const;

/**
 * Command for a new tab from prefs.newTabCommand. A Claude tab stores the
 * logical CLAUDE command; the pty spawn maps it through claudeCommandAtom.
 */
export function newTabCommand(): { command: string; args: string[] } {
  return store.get(prefsAtom).newTabCommand === "shell"
    ? { command: SHELL_COMMAND.command, args: [...SHELL_COMMAND.args] }
    : { command: CLAUDE, args: [] };
}

function makeTab(spec: TabSpec): Tab {
  const cmd = spec.command ? { command: spec.command, args: spec.args ?? [] } : newTabCommand();
  return {
    id: null,
    key: uuid(),
    title: spec.title?.trim() || titleFor(spec.cwd),
    cwd: spec.cwd,
    command: cmd.command,
    args: cmd.args,
    status: "spawning",
    exitCode: null,
    error: null,
    pid: null,
    sessionId: spec.sessionId ?? null,
    resumeSession: spec.sessionId ?? null,
    canvas: spec.canvas ?? uuid(),
    canvasOpen: spec.canvasOpen ?? false,
  };
}

/**
 * Open a tab programmatically (no folder picker). The pty spawns once the
 * terminal has mounted and measured itself. Returns the tab key.
 */
export function openTab(spec: TabSpec, activate = true): string {
  const tab = makeTab(spec);
  store.set(tabsAtom, (tabs) => [...tabs, tab]);
  if (activate || !store.get(activeKeyAtom)) setActiveKey(tab.key);
  return tab.key;
}

let picking = false;
/** Folder picker, then a new tab there running prefs.newTabCommand. */
export async function newTabWithPicker(): Promise<void> {
  if (picking) return;
  picking = true;
  try {
    const paths = await getPaths();
    const picked = await open({ directory: true, multiple: false, defaultPath: paths.home, title: "Open folder in new tab" });
    if (!picked || Array.isArray(picked)) return;
    openTab({ cwd: picked });
  } catch (e) {
    toastError(e, "Could not open a new tab");
  } finally {
    picking = false;
  }
}

/** Kill the pty, dispose the terminal and remove the tab. */
export function closeTab(key: string) {
  const tabs = store.get(tabsAtom);
  const idx = tabs.findIndex((t) => t.key === key);
  if (idx < 0) return;
  const tab = tabs[idx];
  if (tab.id) pty.kill(tab.id).catch(() => {}); // a pty that already exited needs no kill
  const rest = tabs.filter((t) => t.key !== key);
  const split = afterClose(store.get(splitAtom), key);
  if (store.get(activeKeyAtom) === key) {
    // The right pane keeps its tab; the left gets a neighbour (split.ts).
    const next = nextActiveAfterClose(rest.map((t) => t.key), idx, split);
    store.set(activeKeyAtom, next.active);
    store.set(splitAtom, next.split);
  } else if (split !== store.get(splitAtom)) {
    store.set(splitAtom, split);
  }
  // From the current list: activating the neighbour may have changed it (its canvas opened, canvas/state.ts).
  store.set(tabsAtom, (cur) => cur.filter((t) => t.key !== key));
  disposeTerminal(key);
}

export function closeActiveTab() {
  const key = store.get(activeKeyAtom);
  if (key) closeTab(key);
}

export function renameTab(key: string, title: string) {
  const tab = getTab(key);
  if (!tab) return;
  updateTab(key, { title: title.trim() || titleFor(tab.cwd) });
}

/** Put the tab's rail item into edit mode, as a double click does; Enter or blur commits through renameTab. */
export function requestRename(key: string) {
  if (!getTab(key)) return;
  activateTab(key);
  store.set(renameRequestAtom, key);
}

/** Make `key` the active (left) tab; the right pane's tab swaps with it (split.ts). */
export function activateTab(key: string) {
  if (!getTab(key)) return;
  setActiveKey(key);
  if (document.hasFocus()) markTabSeen(key);
}

/** Move the active tab by delta, wrapping around. */
export function cycleTab(delta: number) {
  const tabs = store.get(tabsAtom);
  if (tabs.length === 0) return;
  const idx = Math.max(
    0,
    tabs.findIndex((t) => t.key === store.get(activeKeyAtom)),
  );
  const next = tabs[(idx + delta + tabs.length) % tabs.length];
  setActiveKey(next.key);
}

/** Re-spawn a dead tab in the same cwd, keeping its scrollback. Runs the tab's own args: no resume (resume.ts). */
export function restartTab(key: string) {
  restartTerminal(key);
}

// ---------------------------------------------------------------------------
// persistence

type TabsFile = {
  version: 1;
  active: number;
  tabs: TabEntry[];
  /** Missing in files written before the split terminal; parsed by splitFromFile. */
  split?: SplitFile;
};

function serialize(): string {
  const tabs = store.get(tabsAtom);
  const active = Math.max(
    0,
    tabs.findIndex((t) => t.key === store.get(activeKeyAtom)),
  );
  const file: TabsFile = {
    version: 1,
    active,
    tabs: tabs.map(tabEntry),
    split: splitToFile(store.get(splitAtom), tabs.map((t) => t.key), store.get(activeKeyAtom)),
  };
  return JSON.stringify(file, null, 2) + "\n";
}

/** The file, and whether every entry in it was kept; null when it has no tab list. */
function parseTabsFile(text: string): { file: TabsFile; complete: boolean } | null {
  const raw = JSON.parse(text) as Partial<TabsFile>;
  if (!raw || !Array.isArray(raw.tabs)) return null;
  const tabs = (raw.tabs as unknown[]).map(parseTabEntry).filter((t): t is TabEntry => t !== null);
  return {
    file: { version: 1, active: typeof raw.active === "number" ? raw.active : 0, tabs: uniqueCanvases(tabs), split: raw.split },
    complete: tabs.length === raw.tabs.length,
  };
}

let restoreStarted = false;
/**
 * Restore tabs.json (or open one claude tab in ~ on first launch), then persist every change.
 * Resolves to whether the open tabs are all the tabs there were: tabs.json was read with no entry
 * dropped, or does not exist. Otherwise nothing may be deleted for lack of a tab (canvas_gc).
 */
export async function restoreTabs(): Promise<boolean> {
  if (restoreStarted) return false;
  restoreStarted = true;
  let path: string | null = null;
  /** tabs.json was read and has entries without a canvas id (written before the canvas). */
  let newIds = false;
  let trusted = false;
  try {
    const paths = await getPaths();
    homeDir = paths.home;
    path = joinPath(paths.appData, "tabs.json");
    let file: TabsFile | null = null;
    if (await files.exists(path)) {
      try {
        const parsed = parseTabsFile(await files.readText(path));
        file = parsed?.file ?? null;
        trusted = parsed?.complete ?? false;
      } catch (e) {
        toastError(e, "Could not read tabs.json");
      }
    } else trusted = true;
    newIds = !!file && file.tabs.some((t) => !t.canvas);
    if (!file) file = { version: 1, active: 0, tabs: [{ title: "", cwd: paths.home, command: CLAUDE, args: [] }] };
    const tabs = file.tabs.map((t) => makeTab({ cwd: t.cwd, command: t.command, args: t.args, title: t.title, sessionId: t.sessionId, canvas: t.canvas, canvasOpen: t.canvasOpen }));
    store.set(tabsAtom, tabs);
    const activeIndex = Math.min(Math.max(0, file.active), tabs.length - 1);
    const active = tabs[activeIndex];
    store.set(activeKeyAtom, active ? active.key : null);
    store.set(splitAtom, active ? splitFromFile(file.split, tabs.map((t) => t.key), activeIndex) : NO_SPLIT);
  } catch (e) {
    trusted = false;
    toastError(e, "Could not restore tabs");
  } finally {
    store.set(tabsRestoredAtom, true);
  }
  if (!path) return trusted;
  const target = path;
  let lastWritten = serialize();
  // Keep the canvas ids just made: without another change the next start would make new ones and lose the cards.
  // Not when an entry was dropped: that would take it out of the file before the user changed anything.
  if (newIds && trusted) files.writeText(target, lastWritten).catch((e) => toastError(e, "Could not save tabs.json"));
  const persist = debounce(() => {
    const text = serialize();
    if (text === lastWritten) return;
    lastWritten = text;
    files.writeText(target, text).catch((e) => toastError(e, "Could not save tabs.json"));
  }, 300);
  store.sub(tabsAtom, persist);
  store.sub(activeKeyAtom, persist);
  store.sub(splitAtom, persist);
  // First launch: write the default tab so the file exists.
  files.exists(target).then((ok) => {
    // A failed first write is harmless: the next change persists (and reports a failure).
    if (!ok) files.writeText(target, lastWritten).catch(() => {});
  }, () => {}); // unknown: leave the file alone
  return trusted;
}
