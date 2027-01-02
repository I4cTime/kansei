// Canvas, what a card needs wherever it is drawn: in the pane, or alone in a
// pop-out window (PopoutCard.tsx). That window has no tabs and no prefs, so
// neither may be imported here; the pane's own state is in state.ts.
import { atom } from "jotai";
import { cardIpc } from "../lib/popoutIpc";
import { store, toastError, toastInfo } from "../app/toasts";
import { chartToCsv, chartToJson, svgToPngBase64 } from "./chart/export";
import { parseChartText, type ChartSpec, type ParseResult } from "./chart/spec";
import { createDocuments } from "./document/cache";
import { formatMarkdown } from "./document/format";
import { copyActions, type CanvasCard, type CopyAction } from "./model";

/** Card ids the user chose to draw although cardRender says "ask" (memory only: a restart asks again). */
export const approvedAtom = atom<Record<string, true>>({});

/** Draw a card that asks first ("Render it"), in the list and expanded, until it is deleted or Kansei ends. */
export function approveCard(cardId: string) {
  store.set(approvedAtom, { ...store.get(approvedAtom), [cardId]: true });
}

/** A card's stored text, or why it could not be read; never rejects. */
export async function loadText(canvasId: string, cardId: string): Promise<{ text: string } | { error: string }> {
  try {
    return { text: await cardIpc.text(canvasId, cardId) };
  } catch (e) {
    return { error: e instanceof Error ? e.message : String(e) };
  }
}

/** The formatted documents of this run, a refusal or a time-out included: none is parsed twice for the same view. */
const documents = createDocuments(loadText, formatMarkdown);
export const { get: loadDocument, peek: peekDocument, forget: forgetDocument } = documents;

/** A chart card's spec, read and validated; rejects when the card cannot be read. */
export async function loadChart(canvasId: string, cardId: string): Promise<ParseResult> {
  return parseChartText(await cardIpc.text(canvasId, cardId));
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
  await cardIpc.copyPng(canvasId, cardId, await svgToPngBase64(svg));
}

/** Run a copy action of a card (its first one by default) and say so. False, with a toast, when it failed. */
export async function copyCard(card: CanvasCard, canvasId: string, action: CopyAction["id"] | undefined = copyActions(card)[0]?.id): Promise<boolean> {
  if (!action || !copyActions(card).some((a) => a.id === action)) return false;
  try {
    if (action === "image") await cardIpc.copyImage(canvasId, card.id);
    else if (action === "png") await copyChartPng(canvasId, card.id);
    else if (action === "csv") await navigator.clipboard.writeText(chartToCsv(await chartSpec(canvasId, card.id)));
    else if (action === "json") await navigator.clipboard.writeText(chartToJson(await chartSpec(canvasId, card.id)));
    else if (action === "source" || action === "text") await navigator.clipboard.writeText(await cardIpc.text(canvasId, card.id));
    else await navigator.clipboard.writeText(await cardIpc.path(canvasId, card.id));
    toastInfo("Copied");
    return true;
  } catch (e) {
    toastError(e);
    return false;
  }
}
