// Named character references (&amp;, &hellip;) for the worker. The markdown
// parser's browser build decodes them by setting innerHTML on an element,
// and a worker has no document. So the window decodes the names a text uses,
// and the worker gets a stand-in document that looks them up.

/** What a request to the worker holds. */
export type MarkdownJob = { text: string; names: Record<string, string>; /** parseMarkdown's limit. */ elements: number };

/** More different names than this are not decoded; HTML has about 2,100. */
const MAX_NAMES = 5000;

/** The references written in a text, without & and ;. */
export function referenceNames(text: string): string[] {
  const names = new Set<string>();
  for (const m of text.matchAll(/&([A-Za-z][A-Za-z0-9]{0,30});/g)) {
    names.add(m[1]);
    if (names.size >= MAX_NAMES) break;
  }
  return [...names];
}

/** What the DOM makes of each reference ("&x;" itself for one it does not know). */
export function decodeNames(text: string): Record<string, string> {
  const out: Record<string, string> = Object.create(null);
  const names = referenceNames(text);
  if (names.length === 0) return out;
  const el = document.createElement("i");
  for (const name of names) {
    el.innerHTML = `&${name};`; // letters and digits only
    out[name] = el.textContent ?? "";
  }
  return out;
}

let known: Record<string, string> = {};

/** The names of the text about to be parsed. */
export function setNames(names: Record<string, string>) {
  known = names;
}

/** The only part of a document the parser uses. */
export const standInDocument = {
  createElement: () => {
    let html = "";
    return {
      set innerHTML(v: string) {
        html = v;
      },
      get textContent() {
        const name = html.slice(1, -1);
        return Object.prototype.hasOwnProperty.call(known, name) ? known[name] : html;
      },
    };
  },
};
