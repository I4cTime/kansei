// Find in terminal (CONTRACT.md "Find in terminal"): the live state per tab and
// the actions behind the bar, the shortcut, the palette and the driver. The
// pure rules are in find.ts; each terminal's SearchAddon lives on its Entry in
// terminals.ts.
import { atom } from "jotai";
import { overlayAtom } from "../lib/overlay";
import { counterText, EMPTY_FIND, matchColors, queryError, searchOptions, type FindFlags, type FindState } from "./find";
import { focusedPaneAtom, rightKey } from "./split";
import { store, toastError, toastInfo } from "./store";
import { activeKeyAtom, tabsAtom } from "./tabState";
import { focusTerminal, getEntry } from "./terminals";
import { themeTickAtom } from "./terminalTheme";

/** Find state by tab key; a tab without an entry has EMPTY_FIND. */
export const findAtom = atom<Record<string, FindState>>({});

/** Bumped to ask a tab's bar to focus and select its input. */
export const findFocusAtom = atom<{ key: string; n: number } | null>(null);

export function getFind(key: string): FindState {
  return store.get(findAtom)[key] ?? EMPTY_FIND;
}

function patch(key: string, p: Partial<FindState>) {
  const all = store.get(findAtom);
  store.set(findAtom, { ...all, [key]: { ...(all[key] ?? EMPTY_FIND), ...p } });
}

let subscribed = false;
/** Lazily: refresh the highlight colours on a theme change, forget closed tabs. */
function ensureSubs() {
  if (subscribed) return;
  subscribed = true;
  store.sub(themeTickAtom, () => {
    for (const [key, s] of Object.entries(store.get(findAtom))) {
      if (!s.open || !s.query) continue;
      // Changed colours alone do not re-highlight; clearing drops the cached term so the next search does.
      getEntry(key)?.search.clearDecorations();
      run(key, "incremental");
    }
  });
  store.sub(tabsAtom, () => {
    const keys = new Set(store.get(tabsAtom).map((t) => t.key));
    const all = store.get(findAtom);
    if (Object.keys(all).every((k) => keys.has(k))) return;
    store.set(findAtom, Object.fromEntries(Object.entries(all).filter(([k]) => keys.has(k))));
  });
}

/** The addons whose results event already feeds findAtom. */
const listening = new WeakSet<object>();

function colorsNow() {
  const s = getComputedStyle(document.documentElement);
  const v = (n: string) => s.getPropertyValue(n).trim();
  return matchColors({ bg: v("--bg"), accent: v("--accent"), warn: v("--warn") });
}

/** Search the tab's terminal for its query: "incremental" while typing, "next" (Enter), "prev" (Shift+Enter). */
function run(key: string, mode: "incremental" | "next" | "prev") {
  const e = getEntry(key);
  if (!e) return;
  const s = getFind(key);
  if (!s.query || queryError(s.query, s.regex)) {
    e.search.clearDecorations();
    e.term.clearSelection();
    if (s.results) patch(key, { results: null });
    return;
  }
  if (!listening.has(e.search)) {
    listening.add(e.search);
    e.search.onDidChangeResults((r) => {
      if (getEntry(key)?.search === e.search) patch(key, { results: { index: r.resultIndex, count: r.resultCount } });
    });
  }
  const opts = searchOptions(s, colorsNow(), mode === "incremental");
  try {
    if (mode === "prev") e.search.findPrevious(s.query, opts);
    else e.search.findNext(s.query, opts);
  } catch (err) {
    toastError(err, "Search failed");
  }
}

/** The tab whose pane has focus: the right pane's while split and focused, else the active tab. */
export function findTargetKey(): string | null {
  if (store.get(focusedPaneAtom) === "right") {
    const r = rightKey();
    if (r) return r;
  }
  return store.get(activeKeyAtom);
}

/**
 * Ctrl+Shift+F and the palette: show the bar on `key` (default: the focused
 * pane's tab) with its last query selected, highlighting it again. An open
 * bar just takes the focus. False, with a toast, without a tab or under a sheet.
 */
export function openFind(key: string | null = findTargetKey()): boolean {
  if (store.get(overlayAtom)) {
    toastError("Close the open sheet first");
    return false;
  }
  if (!key || !getEntry(key)) {
    toastInfo("No tab open");
    return false;
  }
  ensureSubs();
  const wasOpen = getFind(key).open;
  if (!wasOpen) patch(key, { open: true, results: null });
  const focus = store.get(findFocusAtom);
  store.set(findFocusAtom, { key, n: (focus?.n ?? 0) + 1 });
  if (!wasOpen) run(key, "incremental");
  return true;
}

/** Esc, the bar's close button: hide the bar, clear the highlights and the selection, focus the terminal. The query stays. */
export function closeFind(key: string | null = findTargetKey()) {
  if (!key) return;
  const e = getEntry(key);
  e?.search.clearDecorations();
  e?.term.clearSelection();
  if (getFind(key).open) patch(key, { open: false, results: null });
  focusTerminal(key);
}

/** Typing in the bar: search as you type. */
export function setFindQuery(key: string, query: string) {
  patch(key, { query, results: null });
  run(key, "incremental");
}

/** The case and regex toggles. */
export function setFindFlag(key: string, flag: keyof FindFlags, value: boolean) {
  patch(key, { [flag]: value, results: null });
  // The addon 0.16 stores the new options before comparing them with the last ones, so a flag change
  // alone never re-highlights; dropping the cached term forces it.
  getEntry(key)?.search.clearDecorations();
  run(key, "incremental");
}

/** Enter (1) and Shift+Enter (-1). */
export function findStep(key: string, dir: 1 | -1) {
  run(key, dir > 0 ? "next" : "prev");
}

/** Driver: the tab's find state with the counter as the bar shows it. */
export function findSnapshot(key: string | null = findTargetKey()) {
  if (!key) return null;
  const s = getFind(key);
  const c = counterText(s);
  return { key, ...s, counter: c.text, tone: c.tone };
}
