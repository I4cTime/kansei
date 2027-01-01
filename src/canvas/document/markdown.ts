// Markdown to a tree, and the rules for what a document may show (CONTRACT.md
// "Canvas", Documents). Pure; the tree is made in markdown.worker.ts and drawn
// by MarkdownView.tsx. Raw HTML stays in the tree as text ("raw" nodes, which
// react-markdown writes out), because there is no rehype-raw.
import Markdown from "react-markdown";
import remarkGfm from "remark-gfm";

/** A hast node, as far as this needs to know; plain data, so it can leave the worker. */
export type MdNode = { type: string; tagName?: string; value?: string; properties?: Record<string, unknown>; children?: MdNode[]; position?: unknown };

/** What a text became: a tree to draw, or the reason it is shown as plain text. */
export type Formatted = { tree: MdNode } | { plain: string };

/** In the list a document is cut after this many characters. */
export const LIST_TEXT_MAX = 200_000;

/** The text for the list, and whether something was cut. Never half a surrogate pair. */
export function cutText(text: string, max = LIST_TEXT_MAX): { text: string; cut: boolean } {
  if (text.length <= max) return { text, cut: false };
  const last = text.charCodeAt(max - 1);
  return { text: text.slice(0, last >= 0xd800 && last <= 0xdbff ? max - 1 : max), cut: true };
}

/** The address a link opens, or null when it is not a live link: only absolute http and https ones are. */
export function webLink(href: unknown): string | null {
  if (typeof href !== "string") return null;
  try {
    const url = new URL(href);
    return url.protocol === "http:" || url.protocol === "https:" ? url.href : null;
  } catch {
    return null; // relative, a fragment, or nothing
  }
}

/** What stands in for an image; nothing is loaded. */
export function imageText(alt: unknown): string {
  const t = typeof alt === "string" ? alt.trim() : "";
  return t ? `[image: ${t}]` : "[image]";
}

/** Deeper nesting overflows the stack in React or the layout; more elements than this stall the window. */
export const TREE_LIMITS = { depth: 100, elements: 50_000 };

/** Why a tree is not drawn, or null. Takes the source positions out, which nobody reads. */
function tooMuch(root: MdNode, limits: typeof TREE_LIMITS): string | null {
  let elements = 0;
  const open: [MdNode, number][] = [[root, 0]];
  for (let next = open.pop(); next; next = open.pop()) {
    const [node, depth] = next;
    delete node.position;
    if (depth > limits.depth) return "it is nested too deeply";
    if (node.type === "element" && ++elements > limits.elements) return "it has too many parts";
    for (const child of node.children ?? []) open.push([child, depth + 1]);
  }
  return null;
}

/** Parse markdown with GitHub's extensions. Can take very long for a hostile text: call it in the worker. */
export function parseMarkdown(text: string, limits = TREE_LIMITS): Formatted {
  const taken: MdNode[] = [];
  const take = () => (root: unknown) => {
    taken.push(root as MdNode);
    return { type: "root" as const, children: [] };
  };
  try {
    Markdown({ children: text, remarkPlugins: [remarkGfm], rehypePlugins: [take] });
    const why = tooMuch(taken[0], limits);
    return why ? { plain: why } : { tree: taken[0] };
  } catch (e) {
    return { plain: e instanceof RangeError ? "it is nested too deeply" : "it could not be read as markdown" };
  }
}
