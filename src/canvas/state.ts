// Canvas, live state (CONTRACT.md "Canvas"): the cards of every open tab's
// canvas, the unseen ones, the expanded card and the Clear question, plus the
// actions of the pane, the rail, the palette, the keyboard and the driver. The
// pure rules are in model.ts, the pane in CanvasPane.tsx.
//
// Whether the pane is open belongs to the tab (Tab.canvasOpen, tabs.json).
// Nothing here moves the keyboard focus to the pane: a card that opens it must
// not take the terminal's input. Closing the pane from inside it gives the
// focus back to the terminal.
import { atom } from "jotai";
import { canvas, type CanvasPageEvent } from "../lib/ipc";
import { prefsAtom } from "../app/prefs";
import { store, toastError, toastInfo } from "../app/store";
import { streaks } from "../app/streaks";
import { activeTabAtom, tabsAtom, updateTab } from "../app/tabState";
import { focusTerminal } from "../app/terminals";
import { chartToCsv, chartToJson, svgToPngBase64 } from "./chart/export";
import { parseChartText, type ChartSpec, type ParseResult } from "./chart/spec";
import { createDocuments } from "./document/cache";
import { formatMarkdown } from "./document/format";
import { arrivedIds, copyActions, nextUnseen, readErrorText, roomToAutoOpen, sortCards, type CanvasCard, type CopyAction } from "./model";

/** Cards per canvas id, newest first; a canvas not read yet has no entry. */
export const cardsAtom = atom<Record<string, CanvasCard[]>>({});
/** Ids of the cards that arrived while their canvas was not on screen, per canvas id (memory only). */
const unseenIdsAtom = atom<Record<string, string[]>>({});
/** Unseen cards per canvas id; canvases without any are absent. */
export const unseenAtom = atom((get) => {
  const out: Record<string, number> = {};
  for (const [id, ids] of Object.entries(get(unseenIdsAtom))) if (ids.length > 0) out[id] = ids.length;
  return out;
});
/** The expanded card per canvas id. */
export const expandedAtom = atom<Record<string, string>>({});
/** Canvases where a card arrived while another one was expanded; expanding or going back clears it. */
export const freshAtom = atom<Record<string, true>>({});
/** Why the newest read of a canvas failed, per canvas id; cleared by a later read that works. */
export const errorsAtom = atom<Record<string, string>>({});
/** Card ids the user chose to draw although cardRender says "ask" (memory only: a restart asks again). */
export const approvedAtom = atom<Record<string, true>>({});
/** A page card's window; `reason`: why the last attempt failed or the window ended by itself, until the next attempt. */
export type PageState = { status: "opening" | "open" | "closed"; reason?: string };
/** Page cards that are open, being opened, or have a reason to show, by card id. */
export const pagesAtom = atom<Record<string, PageState>>({});
/** The canvas whose header asks "Clear N cards?", or null. */
export const clearConfirmAtom = atom<string | null>(null);
/** The active tab's canvas id, null without a tab. */
export const canvasIdAtom = atom((get) => get(activeTabAtom)?.canvas ?? null);
/** The pane is open (the active tab's canvasOpen). */
export const canvasOpenAtom = atom((get) => get(activeTabAtom)?.canvasOpen ?? false);

/** `map` without `key`; the same object when it has none. */
function without<T>(map: Record<string, T>, key: string): Record<string, T> {
  if (!(key in map)) return map;
  const next = { ...map };
  delete next[key];
  return next;
}

/** Draw a card that asks first ("Render it"), in the list and expanded, until it is deleted or Kansei ends. */
export function approveCard(cardId: string) {
  store.set(approvedAtom, { ...store.get(approvedAtom), [cardId]: true });
}

/** Forget the approvals, page states and formatted documents of the cards of `before` that are not in `now`. */
function forgetCards(before: readonly CanvasCard[] | undefined, now: readonly CanvasCard[]) {
  let map = store.get(approvedAtom);
  let pages = store.get(pagesAtom);
  for (const c of before ?? []) {
    if (now.some((n) => n.id === c.id)) continue;
    map = without(map, c.id);
    pages = without(pages, c.id);
    documents.forget(c.id);
  }
  store.set(approvedAtom, map);
  store.set(pagesAtom, pages);
}

// ---------------------------------------------------------------------------
// reading cards

/**
 * The canvases of the open tabs: when each was first followed, the number of its
 * newest read, and the newest reads that worked and that failed.
 */
const followed = new Map<string, { since: number; seq: number; done: number; failed: number }>();

/** True when a card may open the pane by itself: the pref, and room for it beside the terminal. */
function autoOpens(): boolean {
  return store.get(prefsAtom).canvasAutoOpen && roomToAutoOpen(document.querySelector("[data-canvas-row]")?.clientWidth ?? 0);
}

function setUnseen(id: string, ids: string[]) {
  const map = store.get(unseenIdsAtom);
  if (ids.length === 0) store.set(unseenIdsAtom, without(map, id));
  else store.set(unseenIdsAtom, { ...map, [id]: ids });
}

/** Read a canvas again; cards that arrived open the pane or count as unseen. */
export async function loadCards(id: string): Promise<void> {
  const f = followed.get(id);
  if (!f) return;
  const seq = ++f.seq;
  const streak = `canvas:${id}`;
  let next: CanvasCard[];
  try {
    next = sortCards(await canvas.list(id));
  } catch (e) {
    // The tab closed meanwhile, or a newer read already worked.
    if (followed.get(id) !== f || seq < f.done) return;
    f.failed = Math.max(f.failed, seq);
    const text = readErrorText(e instanceof Error ? e.message : String(e));
    store.set(errorsAtom, { ...store.get(errorsAtom), [id]: text });
    if (streaks.fail(streak)) toastError(text);
    return;
  }
  if (followed.get(id) !== f || seq < f.done) return;
  f.done = seq;
  // An older read that works after a newer one failed still shows its cards, but the error stays.
  if (seq > f.failed) {
    streaks.ok(streak);
    store.set(errorsAtom, without(store.get(errorsAtom), id));
  }

  const arrived = arrivedIds(store.get(cardsAtom)[id] ?? null, next, f.since);
  forgetCards(store.get(cardsAtom)[id], next);
  store.set(cardsAtom, { ...store.get(cardsAtom), [id]: next });
  const expanded = store.get(expandedAtom)[id];
  if (expanded && !next.some((c) => c.id === expanded)) expandCard(null, id);
  else if (expanded && arrived.length > 0) store.set(freshAtom, { ...store.get(freshAtom), [id]: true });
  if (next.length === 0 && store.get(clearConfirmAtom) === id) store.set(clearConfirmAtom, null);

  const tab = store.get(activeTabAtom);
  const active = tab?.canvas === id ? tab : null;
  const opens = !!active && !active.canvasOpen && arrived.length > 0 && autoOpens();
  setUnseen(id, nextUnseen(store.get(unseenIdsAtom)[id] ?? [], next, arrived, !!active && (active.canvasOpen || opens)));
  if (active && opens) updateTab(active.key, { canvasOpen: true });
}

/** The set last sent to canvas_watch; null after a failure, so the next change of the tabs sends it again. */
let watched: string | null = "";
/** One canvas_watch at a time, in order: an older set must never land last. */
let watching: Promise<unknown> = Promise.resolve();
/** The last canvas_watch failed, so cards may have been missed since. */
let watchFailed = false;

/** Follow the canvases of the open tabs: tell the poll thread, read new ones, forget closed ones. */
function syncTabs() {
  const ids = [...new Set(store.get(tabsAtom).map((t) => t.canvas))];
  const key = ids.join("\n");
  if (key === watched) return;
  watched = key;
  for (const id of [...followed.keys()]) {
    if (ids.includes(id)) continue;
    followed.delete(id);
    streaks.drop(`canvas:${id}`);
    forgetCards(store.get(cardsAtom)[id], []);
    store.set(cardsAtom, without(store.get(cardsAtom), id));
    store.set(expandedAtom, without(store.get(expandedAtom), id));
    store.set(freshAtom, without(store.get(freshAtom), id));
    store.set(errorsAtom, without(store.get(errorsAtom), id));
    setUnseen(id, []);
  }
  const fresh = ids.filter((id) => !followed.has(id));
  for (const id of fresh) followed.set(id, { since: Date.now(), seq: 0, done: 0, failed: 0 });
  // Watch first, then read, so a card that lands in between is reported.
  watching = watching
    .then(() => canvas.watch(ids))
    .then(
      () => {
        streaks.ok("canvas-watch");
        const reread = watchFailed ? ids : fresh;
        watchFailed = false;
        return reread;
      },
      (e) => {
        watchFailed = true;
        if (watched === key) watched = null;
        if (streaks.fail("canvas-watch")) toastError(e, "Could not watch the canvas");
        return fresh;
      },
    )
    .then((read) => read.forEach((id) => void loadCards(id)));
}

let shownTab: string | null = null;

/** The active tab, or its open state, changed: switching to unseen cards opens the pane, and an open pane has seen them. */
function syncActive() {
  const tab = store.get(activeTabAtom);
  const switched = (tab?.key ?? null) !== shownTab;
  shownTab = tab?.key ?? null;
  if (switched) store.set(clearConfirmAtom, null);
  if (!tab || !store.get(unseenIdsAtom)[tab.canvas]) return;
  if (tab.canvasOpen) setUnseen(tab.canvas, []);
  else if (switched && autoOpens()) openCanvas();
}

let started = false;
/**
 * Follow the open tabs and their cards (once, at boot, after the tabs are restored). `restored`: the open tabs
 * are all the tabs tabs.json had (restoreTabs); otherwise a missing tab's canvas must not be removed.
 */
export async function startCanvas(restored: boolean): Promise<void> {
  if (started) return;
  started = true;
  try {
    await Promise.all([canvas.onChanged((id) => void loadCards(id)), canvas.onPage(onPage)]);
  } finally {
    store.sub(tabsAtom, syncTabs);
    store.sub(activeTabAtom, syncActive);
    syncTabs();
    syncActive();
    // Housekeeping only: canvases no tab owns stay on disk until the next start.
    if (restored) canvas.gc(store.get(tabsAtom).map((t) => t.canvas)).catch((e) => console.warn("canvas_gc failed", e));
  }
}

// ---------------------------------------------------------------------------
// the pane

/** Show the active tab's canvas. The keyboard focus stays where it is. False without a tab. */
export function openCanvas(): boolean {
  const tab = store.get(activeTabAtom);
  if (!tab) {
    toastInfo("No tab open");
    return false;
  }
  if (!tab.canvasOpen) updateTab(tab.key, { canvasOpen: true });
  setUnseen(tab.canvas, []);
  return true;
}

/** Hide it; the terminal gets the focus when it was in the pane (or nowhere). */
export function closeCanvas() {
  const tab = store.get(activeTabAtom);
  if (!tab?.canvasOpen) return;
  const at = document.activeElement;
  const give = !at || at === document.body || !!at.closest("[data-canvas-pane]");
  store.set(clearConfirmAtom, null);
  updateTab(tab.key, { canvasOpen: false });
  if (give) focusTerminal(tab.key);
}

/** Ctrl+Shift+G, the palette and the rail's button. */
export function toggleCanvas() {
  if (store.get(canvasOpenAtom)) closeCanvas();
  else openCanvas();
}

/** Show one card alone, or the list again with null. */
export function expandCard(cardId: string | null, id: string | null = store.get(canvasIdAtom)) {
  if (!id) return;
  const map = store.get(expandedAtom);
  store.set(freshAtom, without(store.get(freshAtom), id));
  store.set(expandedAtom, cardId ? { ...map, [id]: cardId } : without(map, id));
}

// ---------------------------------------------------------------------------
// cards

/** Delete one card of the active tab's canvas (or of `id`). */
export async function removeCard(cardId: string, id: string | null = store.get(canvasIdAtom)): Promise<void> {
  if (!id) return;
  try {
    await canvas.remove(id, cardId);
  } catch (e) {
    toastError(e, "Could not delete the card");
  }
  await loadCards(id);
}

/** Delete every card of the active tab's canvas (or of `id`), without asking. */
export async function clearCanvas(id: string | null = store.get(canvasIdAtom)): Promise<void> {
  if (!id) return;
  store.set(clearConfirmAtom, null);
  try {
    await canvas.clear(id);
  } catch (e) {
    toastError(e, "Could not clear the canvas");
  }
  await loadCards(id);
}

/** Ask "Clear N cards?" in the pane's header (opening the pane when it is closed). */
export function requestClear() {
  const id = store.get(canvasIdAtom);
  if (!id || !store.get(cardsAtom)[id]?.length) {
    toastInfo(id ? "The canvas is empty" : "No tab open");
    return;
  }
  if (openCanvas()) store.set(clearConfirmAtom, id);
}

/** Set what a page card shows. Not for a card that is gone: its window ends after it. */
function setPage(canvasId: string, cardId: string, page: PageState) {
  if (!store.get(cardsAtom)[canvasId]?.some((c) => c.id === cardId)) return;
  const map = store.get(pagesAtom);
  store.set(pagesAtom, page.status === "closed" && !page.reason ? without(map, cardId) : { ...map, [cardId]: page });
}

function onPage(e: CanvasPageEvent) {
  // A window the user closed needs no explanation.
  const reason = e.reason && e.reason !== "closed" ? e.reason : undefined;
  setPage(e.canvasId, e.cardId, e.open ? { status: "open" } : { status: "closed", reason });
}

/** Open a page card in its own window. canvas:page says when it is open. False when Rust refused. */
export async function openPage(cardId: string, canvasId: string): Promise<boolean> {
  const before = store.get(pagesAtom)[cardId];
  if (before?.status === "opening") return false;
  // An open page stays so: Rust refuses a second window.
  if (before?.status !== "open") setPage(canvasId, cardId, { status: "opening" });
  try {
    await canvas.openPage(canvasId, cardId);
    // An event that came first has already said more.
    if (store.get(pagesAtom)[cardId]?.status === "opening") setPage(canvasId, cardId, { status: "open" });
    return true;
  } catch (e) {
    const reason = e instanceof Error ? e.message : String(e);
    const already = reason.startsWith("This page is already open");
    setPage(canvasId, cardId, already ? { status: "open" } : { status: "closed", reason });
    if (already || reason.startsWith("Close a page window first")) toastError(reason);
    return false;
  }
}

/** Close a page card's window. canvas:page says when it is gone. */
export async function closePage(cardId: string, canvasId: string): Promise<boolean> {
  try {
    await canvas.closePage(canvasId, cardId);
    return true;
  } catch (e) {
    toastError(e, "Could not close the page");
    return false;
  }
}

/** A card's stored text, or why it could not be read; never rejects. */
export async function loadText(canvasId: string, cardId: string): Promise<{ text: string } | { error: string }> {
  try {
    return { text: await canvas.text(canvasId, cardId) };
  } catch (e) {
    return { error: e instanceof Error ? e.message : String(e) };
  }
}

/** The formatted documents of this run, a refusal or a time-out included: none is parsed twice for the same view. */
const documents = createDocuments(loadText, formatMarkdown);
export const { get: loadDocument, peek: peekDocument } = documents;

/** A chart card's spec, read and validated; rejects when the card cannot be read. */
export async function loadChart(canvasId: string, cardId: string): Promise<ParseResult> {
  return parseChartText(await canvas.text(canvasId, cardId));
}

async function chartSpec(canvasId: string, cardId: string): Promise<ChartSpec> {
  const r = await loadChart(canvasId, cardId);
  if (!r.ok) throw new Error(`This chart could not be read: ${r.error}`);
  return r.spec;
}

/** The chart as drawn now: the expanded one when there is one, else the one in the list. */
async function copyChartPng(canvasId: string, cardId: string): Promise<void> {
  const svg =
    document.querySelector<SVGSVGElement>(`[data-canvas-expanded="${cardId}"] svg[data-chart]`) ??
    document.querySelector<SVGSVGElement>(`[data-canvas-card="${cardId}"] svg[data-chart]`);
  if (!svg) throw new Error("The chart is not drawn, so there is no image to copy");
  await canvas.copyPng(canvasId, cardId, await svgToPngBase64(svg));
}

/** Run a copy action of a card (its first one by default) and say so. False, with a toast, when it failed. */
export async function copyCard(card: CanvasCard, canvasId: string, action: CopyAction["id"] | undefined = copyActions(card)[0]?.id): Promise<boolean> {
  if (!action || !copyActions(card).some((a) => a.id === action)) return false;
  try {
    if (action === "image") await canvas.copyImage(canvasId, card.id);
    else if (action === "png") await copyChartPng(canvasId, card.id);
    else if (action === "csv") await navigator.clipboard.writeText(chartToCsv(await chartSpec(canvasId, card.id)));
    else if (action === "json") await navigator.clipboard.writeText(chartToJson(await chartSpec(canvasId, card.id)));
    else if (action === "source" || action === "text") await navigator.clipboard.writeText(await canvas.text(canvasId, card.id));
    else await navigator.clipboard.writeText(await canvas.path(canvasId, card.id));
    toastInfo("Copied");
    return true;
  } catch (e) {
    toastError(e);
    return false;
  }
}

/** Esc in the pane: cancel the Clear question, else leave the expanded card. False when there was nothing to do. */
export function escapeCanvas(): boolean {
  const id = store.get(canvasIdAtom);
  if (!id) return false;
  if (store.get(clearConfirmAtom) === id) store.set(clearConfirmAtom, null);
  else if (store.get(expandedAtom)[id]) expandCard(null, id);
  else return false;
  return true;
}
