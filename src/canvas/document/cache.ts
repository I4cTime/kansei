// The formatted documents, kept per card for the run: a document that was
// formatted, refused or timed out is not parsed again when its card comes back
// into view or is expanded.
import { MAX_ELEMENTS, cutText, type Formatted } from "./markdown";

/** In the list a long text is cut (cutText); "whole" is the expanded card. */
export type DocView = "list" | "whole";
/** A document as a view shows it. */
export type Doc = { text: string; cut: boolean; formatted: Formatted };

type Entry = { /** The stored text. */ text?: string; list?: Doc; whole?: Doc; /** One request at a time per card, so the second finds what the first made. */ last: Promise<unknown> };
type Read = (canvasId: string, cardId: string) => Promise<{ text: string } | { error: string }>;
type Format = (text: string, elements: number, signal: AbortSignal) => Promise<Formatted | null>;

/** What is known for a view, also from the other view's result, or null when the text has to be parsed for it. */
function known(entry: Entry, view: DocView): Doc | null {
  if (entry[view]) return entry[view];
  const other = view === "list" ? entry.whole : entry.list;
  if (!other || entry.text === undefined) return null;
  const { formatted } = other;
  const cut = cutText(entry.text);
  const part = view === "list" ? cut : { text: entry.text, cut: false };
  if ("plain" in formatted) {
    // More than the list may show says nothing about the larger limit, nor the whole about its cut beginning.
    if (formatted.over && (view === "whole" || cut.cut)) return null;
    return { ...part, formatted };
  }
  if (cut.cut) return null;
  if (view === "list" && formatted.elements > MAX_ELEMENTS.list) return { ...part, formatted: { plain: "it has too many parts", over: true } };
  return { ...part, formatted };
}

/** Documents kept at most: a text can be megabytes and its tree larger, and a canvas holds up to 200 cards. */
export const KEEP = 24;

export function createDocuments(read: Read, format: Format) {
  // In order of use, the least recently used first.
  const entries = new Map<string, Entry>();

  async function make(entry: Entry, canvasId: string, cardId: string, view: DocView, signal: AbortSignal): Promise<Doc | { error: string } | null> {
    if (signal.aborted) return null;
    const have = known(entry, view);
    if (have) return (entry[view] = have);
    if (entry.text === undefined) {
      const r = await read(canvasId, cardId);
      if ("error" in r) return r;
      entry.text = r.text;
    }
    const part = view === "list" ? cutText(entry.text) : { text: entry.text, cut: false };
    const formatted = await format(part.text, MAX_ELEMENTS[view], signal);
    return formatted && (entry[view] = { ...part, formatted });
  }

  return {
    /** The document for a view, or why its text could not be read; null when aborted. Never rejects. */
    get(canvasId: string, cardId: string, view: DocView, signal: AbortSignal) {
      const entry: Entry = entries.get(cardId) ?? { last: Promise.resolve() };
      entries.delete(cardId);
      entries.set(cardId, entry);
      // A card that falls out is read and parsed again when it is next shown.
      for (const key of entries.keys()) {
        if (entries.size <= KEEP) break;
        entries.delete(key);
      }
      const result = entry.last.then(() => make(entry, canvasId, cardId, view, signal));
      entry.last = result;
      return result;
    },
    /** What `get` would give without reading or parsing, else null. */
    peek(cardId: string, view: DocView): Doc | null {
      const entry = entries.get(cardId);
      return entry ? known(entry, view) : null;
    },
    /** The card is gone. */
    forget(cardId: string) {
      entries.delete(cardId);
    },
  };
}
