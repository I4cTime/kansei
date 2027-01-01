// Canvas (CONTRACT.md "Canvas"): pure rules, tested in model.test.ts. Cards and
// their order, which cards count as unseen, the pane width clamp, the texts a
// card shows, its copy actions and its content URL. The live atoms are in
// state.ts, the pane in CanvasPane.tsx.
//
// No Tauri imports, so the tests need no Tauri.
import { formatSize, relativeTime } from "../panels/shared/format";
import { basename } from "../panels/shared/paths";

export type CardKind = "image" | "chart" | "document" | "page" | "media";

/** One card.json, as canvas_list returns it. */
export type CanvasCard = {
  v: number;
  /** "<13 digit epoch ms>-<8 hex>": sorting the ids sorts by time. */
  id: string;
  kind: CardKind;
  title: string;
  createdMs: number;
  source: "cli" | "mcp" | "hook";
  mime: string;
  bytes: number;
  /** Images only. */
  sha256: string | null;
  /** Absolute path the content was read from; null for inline content. */
  origin: string | null;
  media: "audio" | "video" | null;
  /** "ask": an SVG that may be slow or heavy to draw, or a page with active content; shown only after a click. See cardRender. */
  render?: "auto" | "ask";
};

/** Pane width in px: the default, the least, and the most prefs.json keeps. */
export const CANVAS_DEFAULT = 480;
export const CANVAS_MIN = 320;
export const CANVAS_PREF_MAX = 4000;
/** The pane takes at most this share of the row it shares with the terminal area. */
export const CANVAS_MAX_SHARE = 0.6;
/** The pane opens by itself only in a row that leaves the terminal this much beside the narrowest pane. */
export const CANVAS_AUTO_OPEN_MIN = CANVAS_MIN + 320;
/** An image in the list is at most this share of the list's height. */
export const IMAGE_MAX_SHARE = 0.6;

/** A chart's height in the list, in px. */
const CHART_MIN_H = 180;
const CHART_MAX_H = 440;
/** More than the 8 px scrollbar (index.css). */
const CHART_WIDTH_SLACK = 12;

/** A document's height in the list, in px, before "Show all". */
export const DOC_LIST_MAX = 480;

/** A canvas id follows the tab key rule (Rust `valid_tab_key`). */
const CANVAS_ID_RE = /^[A-Za-z0-9_-]{1,128}$/;

/** `v` when it is a canvas id, else null. */
export function canvasIdOf(v: unknown): string | null {
  return typeof v === "string" && CANVAS_ID_RE.test(v) ? v : null;
}

/** The pane width for a wanted width and the row's width (0 = not measured yet). */
export function clampCanvasWidth(w: number, row: number): number {
  const want = Number.isFinite(w) ? w : CANVAS_DEFAULT;
  const max = row > 0 ? Math.max(CANVAS_MIN, Math.floor(row * CANVAS_MAX_SHARE)) : CANVAS_PREF_MAX;
  return Math.round(Math.min(max, Math.max(CANVAS_MIN, want)));
}

/** Whether the row is wide enough for the pane to open by itself (0 = not measured: yes). */
export function roomToAutoOpen(row: number): boolean {
  return row <= 0 || row >= CANVAS_AUTO_OPEN_MIN;
}

/**
 * The text for a failed canvas read. The Rust side already starts its own
 * message with "could not read the canvas", so that is not said twice.
 */
export function readErrorText(message: string): string {
  const m = message.trim();
  if (/^could not read the canvas\b/i.test(m)) return m.charAt(0).toUpperCase() + m.slice(1);
  return m ? `Could not read the canvas: ${m}` : "Could not read the canvas";
}

/** Newest first, by id; the given array is not changed. */
export function sortCards(cards: readonly CanvasCard[]): CanvasCard[] {
  return [...cards].sort((a, b) => (a.id < b.id ? 1 : a.id > b.id ? -1 : 0));
}

/**
 * The cards of `next` that just arrived: those not in `prev`, or, on the first
 * read of a canvas (`prev` null), those made since the app began to follow it
 * (`since`, epoch ms). Cards from before a restart are therefore not new.
 */
export function arrivedIds(prev: readonly CanvasCard[] | null, next: readonly CanvasCard[], since: number): string[] {
  if (!prev) return next.filter((c) => c.createdMs >= since).map((c) => c.id);
  const had = new Set(prev.map((c) => c.id));
  return next.filter((c) => !had.has(c.id)).map((c) => c.id);
}

/**
 * The unseen card ids after a change: none while the canvas is on screen, else
 * the earlier ones that still exist plus the arrived ones.
 */
export function nextUnseen(unseen: readonly string[], cards: readonly CanvasCard[], arrived: readonly string[], visible: boolean): string[] {
  if (visible) return [];
  const want = new Set([...unseen, ...arrived]);
  return cards.filter((c) => want.has(c.id)).map((c) => c.id);
}

/** The count on the rail button: "99+" past 99. */
export function unseenText(n: number): string {
  return n > 99 ? "99+" : String(n);
}

/** "just now", "5 min ago", ...: the app's relative time. */
export function cardAge(createdMs: number, now: number): string {
  return relativeTime(createdMs, now);
}

/** "512 B", "3.4 KB", ...: the app's sizes. */
export function cardBytes(bytes: number): string {
  return formatSize(bytes);
}

/** "1280 x 720", or null before the image has loaded. */
export function pixelSize(size: { w: number; h: number } | null): string | null {
  return size && size.w > 0 && size.h > 0 ? `${size.w} x ${size.h}` : null;
}

const KIND_LABEL: Record<CardKind, string> = { image: "Image", chart: "Chart", document: "Document", page: "Page", media: "Media" };

/** The kind's name; "Card" for a kind this version does not know. */
export function kindLabel(kind: string): string {
  return (KIND_LABEL as Record<string, string | undefined>)[kind] ?? "Card";
}

/** The card's title, else the file name of its origin, else the kind's name. */
export function cardTitle(card: Pick<CanvasCard, "title" | "origin" | "kind">): string {
  return card.title.trim() || (card.origin ? basename(card.origin) : "") || kindLabel(card.kind);
}

export function isSvg(card: Pick<CanvasCard, "mime">): boolean {
  return card.mime.split(";")[0].trim().toLowerCase() === "image/svg+xml";
}

/** Whether the pane may draw the card by itself. Without a known value a page and an SVG ask and the others do not. */
export function cardRender(card: Pick<CanvasCard, "kind" | "mime" | "render">): "auto" | "ask" {
  if (card.render === "auto" || card.render === "ask") return card.render;
  return card.kind === "page" || isSvg(card) ? "ask" : "auto";
}

/**
 * The sandbox of a page's frame, or null while it may not have one: a page
 * Rust found nothing active in gets no scripts, any other only after a click.
 */
export function pageFrame(card: Pick<CanvasCard, "kind" | "mime" | "render">, approved: boolean): { sandbox: "" | "allow-scripts" } | null {
  if (cardRender(card) === "auto") return { sandbox: "" };
  return approved ? { sandbox: "allow-scripts" } : null;
}

/** Kinds whose body does something by itself: it must exist once only. */
const LIVE_KINDS: readonly string[] = ["page", "media"];

/** Whether a card's body in the list may be live: a page or media body is not while any card is expanded over the list. */
export function listBodyLive(expandedId: string | null | undefined, kind: string): boolean {
  return !expandedId || !LIVE_KINDS.includes(kind);
}

/** The footer's first part: "1280 x 720" once loaded; "SVG" for an SVG, whose loaded size is only the browser's default. */
export function imageLabel(card: Pick<CanvasCard, "mime">, size: { w: number; h: number } | null): string | null {
  return isSvg(card) ? "SVG" : pixelSize(size);
}

export type CopyAction = { id: "image" | "source" | "path" | "png" | "csv" | "json" | "text"; label: string };

/**
 * What Copy offers for a card, the main action first. An image: the picture
 * (for an SVG its text) and its path (canvas_path). A chart: the drawing, the
 * data and the spec. A document: its text. A page: its HTML. Nothing for the
 * kinds still to come.
 */
export function copyActions(card: Pick<CanvasCard, "kind" | "mime">): CopyAction[] {
  if (card.kind === "chart") {
    return [
      { id: "png", label: "Copy as image" },
      { id: "csv", label: "Copy data as CSV" },
      { id: "json", label: "Copy spec as JSON" },
    ];
  }
  if (card.kind === "document") return [{ id: "text", label: "Copy text" }];
  if (card.kind === "page") return [{ id: "source", label: "Copy source" }];
  if (card.kind !== "image") return [];
  return [isSvg(card) ? { id: "source", label: "Copy source" } : { id: "image", label: "Copy image" }, { id: "path", label: "Copy path" }];
}

/** A card's content URL under the kcanvas base ("kcanvas://localhost/"); the slashes stay as they are. */
export function cardUrl(base: string, canvasId: string, cardId: string, name: "asset" | "media" = "asset"): string {
  return `${base.replace(/\/+$/, "")}/${canvasId}/${cardId}/${name}`;
}

/**
 * A chart's height in the list for a width: 16:10, a pie what it needs
 * (`need`, pieHeight), within the limits. `type` null = not loaded yet.
 */
export function chartListHeight(type: string | null, width: number, need = 0): number {
  if (width <= 0) return 0;
  return Math.round(Math.min(CHART_MAX_H, Math.max(CHART_MIN_H, type === "pie" ? need : width * 0.625)));
}

/** A page's height in the list for a width: 16:10 within the limits. */
export function pageListHeight(width: number): number {
  return chartListHeight(null, width);
}

/** A chart's height when expanded: 4:3 at most, a pie what it needs and square at most, never more than the room there is. */
export function chartExpandedHeight(type: string, width: number, room: number, need = 0): number {
  return Math.max(0, Math.floor(Math.min(room, type === "pie" ? Math.min(width, need || width) : width * 0.75)));
}

/**
 * The width a chart's height is taken from: the last one until the width is
 * more than a scrollbar away from it. Otherwise a chart that makes the list
 * just tall enough for a scrollbar would shrink, lose the scrollbar, grow and
 * so on for ever.
 */
export function chartWidthBasis(basis: number, width: number): number {
  return Math.abs(width - basis) > CHART_WIDTH_SLACK ? width : basis;
}

/** "Clear 1 card?", "Clear 12 cards?" */
export function clearQuestion(n: number): string {
  return `Clear ${n} ${n === 1 ? "card" : "cards"}?`;
}
