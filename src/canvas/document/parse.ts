// Markdown to an element tree, in the worker only. The order in here:
//   1. micromark and mdast-util-from-markdown make the markdown tree (mdast).
//      It is as large as the text: a table row has the cells that were
//      written, and a reference has its name, not its address.
//   2. `checked`, the last remark plugin, counts what the element tree will be
//      and refuses or trims, before anything of it exists.
//   3. mdast-util-to-hast makes the element tree. Only here are short table
//      rows filled up to the header's width, and addresses copied into every
//      reference.
// Raw HTML stays in the tree as text ("raw" nodes, which react-markdown writes
// out), because there is no rehype-raw.
import Markdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { imageText, type Formatted, type MdNode } from "./markdown";

/** A link or image whose address or title is longer than this is shown as text. */
export const MAX_ADDRESS = 2000;
/** All addresses and titles together, counted again for every reference: each one is a copy in the element tree. */
export const MAX_ADDRESSES = 2_000_000;
/** Deeper nesting overflows the stack in React or the layout. */
const MAX_DEPTH = 100;

/** The markdown tree's nodes, as far as the check reads them. */
type Mdast = { type: string; value?: string; url?: string; title?: string | null; alt?: string | null; identifier?: string; align?: unknown[]; children?: Mdast[]; position?: unknown };

class Refused extends Error {
  constructor(
    readonly why: string,
    readonly over?: true,
  ) {
    super(why);
  }
}

/** Elements a node makes itself; a footnote reference also gets its way back. Text makes none, and a cell counts with its table. */
const WEIGHT: Record<string, number> = { root: 0, text: 0, definition: 0, tableCell: 0, table: 3, code: 2, footnoteReference: 3 };

/**
 * Counts the elements the tree will make (table cells as columns times rows),
 * refuses too many or too deep ones, and puts text in place of links and
 * images with a very long address. Every node is visited once.
 */
function check(root: Mdast, limit: number): number {
  // The first definition of a name is the one that counts, as in mdast-util-to-hast.
  const definitions = new Map<string, Mdast>();
  const name = (n: Mdast) => String(n.identifier).toUpperCase();
  /** In the order of the text. */
  const each = (visit: (node: Mdast, depth: number) => void) => {
    const open: [Mdast, number][] = [[root, 0]];
    for (let next = open.pop(); next; next = open.pop()) {
      visit(next[0], next[1]);
      const children = next[0].children ?? [];
      for (let i = children.length - 1; i >= 0; i--) open.push([children[i], next[1] + 1]);
    }
  };
  each((node) => {
    if (node.type === "definition" && !definitions.has(name(node))) definitions.set(name(node), node);
  });

  let elements = 0;
  let addresses = 0;
  /** The node, or the text it is replaced by. */
  const trim = (node: Mdast): Mdast[] => {
    const image = node.type === "image" || node.type === "imageReference";
    if (!image && node.type !== "link" && node.type !== "linkReference") return [node];
    const from = node.type.endsWith("Reference") ? definitions.get(name(node)) : node;
    const [url, title] = [from?.url?.length ?? 0, from?.title?.length ?? 0];
    if (url > MAX_ADDRESS || title > MAX_ADDRESS) return image ? [{ type: "text", value: imageText(node.alt) }] : (node.children ?? []).flatMap(trim);
    addresses += url + title;
    if (addresses > MAX_ADDRESSES) throw new Refused("its links are too long");
    return [node];
  };
  each((node, depth) => {
    if (depth > MAX_DEPTH) throw new Refused("it is nested too deeply");
    elements += WEIGHT[node.type] ?? 1;
    if (node.type === "table") elements += (node.align?.length ?? 0) * (node.children?.length ?? 0);
    if (elements > limit) throw new Refused("it has too many parts", true);
    delete node.position; // nobody reads it, and it would go into the element tree
    if (node.children) node.children = node.children.flatMap(trim);
  });
  return elements;
}

/** Parse markdown with GitHub's extensions, for at most `limit` elements. Can take very long for a hostile text: call it in the worker. */
export function parseMarkdown(text: string, limit: number): Formatted {
  let elements = 0;
  const trees: MdNode[] = [];
  const checked = () => (root: unknown) => {
    elements = check(root as Mdast, limit);
  };
  const take = () => (root: unknown) => {
    trees.push(root as MdNode);
    return { type: "root" as const, children: [] };
  };
  try {
    Markdown({ children: text, remarkPlugins: [remarkGfm, checked], rehypePlugins: [take] });
    return { tree: trees[0], elements };
  } catch (e) {
    if (e instanceof Refused) return e.over ? { plain: e.why, over: true } : { plain: e.why };
    return { plain: e instanceof RangeError ? "it is nested too deeply" : "it could not be read as markdown" };
  }
}
