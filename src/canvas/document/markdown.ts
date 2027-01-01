// The rules for what a document may show (CONTRACT.md "Canvas", Documents).
// Pure. The tree is made by parse.ts in a worker and drawn by MarkdownView.tsx.

/** An element tree (hast) node, as far as this needs to know; plain data, so it can leave the worker. */
export type MdNode = { type: string; tagName?: string; value?: string; properties?: Record<string, unknown>; children?: MdNode[] };

/**
 * What a text became: a tree to draw and about how many elements it makes, or
 * the reason it is shown as plain text (`over`: too many elements for the view).
 */
export type Formatted = { tree: MdNode; elements: number } | { plain: string; over?: true };

/** The most elements a document may make, table cells included: in the list, and expanded. */
export const MAX_ELEMENTS = { list: 5_000, whole: 50_000 };

/** In the list a document is cut after this many characters. */
export const LIST_TEXT_MAX = 200_000;

/** The text for the list, and whether something was cut. Never half a surrogate pair. */
export function cutText(text: string, max = LIST_TEXT_MAX): { text: string; cut: boolean } {
  if (text.length <= max) return { text, cut: false };
  const last = text.charCodeAt(max - 1);
  return { text: text.slice(0, last >= 0xd800 && last <= 0xdbff ? max - 1 : max), cut: true };
}

/**
 * The address a link opens, or null when it is not a live link: only absolute http and https ones are, and none
 * with a user name or password, which can pass for the host (https://good.example@evil.example/).
 */
export function webLink(href: unknown): string | null {
  if (typeof href !== "string") return null;
  try {
    const url = new URL(href);
    return (url.protocol === "http:" || url.protocol === "https:") && !url.username && !url.password ? url.href : null;
  } catch {
    return null; // relative, a fragment, or nothing
  }
}

/** What stands in for an image; nothing is loaded. */
export function imageText(alt: unknown): string {
  const t = typeof alt === "string" ? alt.trim() : "";
  return t ? `[image: ${t}]` : "[image]";
}
