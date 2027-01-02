import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("../../lib/ipc", () => ({ canvas: { openLink: async () => null } }));
vi.mock("../../app/store", () => ({ toastError: () => {} }));
const { MarkdownView } = await import("./MarkdownView");
const { cutText, imageText, LIST_TEXT_MAX, MAX_ELEMENTS, webLink } = await import("./markdown");
const { MAX_ADDRESS, parseMarkdown } = await import("./parse");
const { decodeNames, referenceNames, setNames, standInDocument } = await import("./entities");
const { FORMAT_TIMEOUT_MS, formatMarkdown } = await import("./format");
type FakeWorker = import("./format").FormatWorker & { sent: string[]; ended: number };

// In two parts, so a search of src/ for one finds nothing.
const FRAME = "i" + "frame";

const html = (text: string) => {
  const r = parseMarkdown(text, MAX_ELEMENTS.whole);
  if (!("tree" in r)) throw new Error(r.plain);
  // As it comes out of the worker.
  return renderToStaticMarkup(createElement(MarkdownView, { tree: structuredClone(r.tree) }));
};
const links = (out: string) => [...out.matchAll(/data-canvas-doc-link="([^"]*)"/g)].map((m) => m[1]);
const words = (out: string) => out.replace(/<[^>]*>/g, "");
/** Every tag name in the output, and every attribute name. React escapes < > and " in text and values. */
const tags = (out: string) => new Set([...out.matchAll(/<([a-z][\w-]*)/gi)].map((m) => m[1].toLowerCase()));
const attributes = (out: string) => [...out.matchAll(/<[a-z][\w-]*((?:\s+[^\s=>]+="[^"]*")*)\s*\/?>/gi)].flatMap((m) => [...m[1].matchAll(/([^\s=]+)="[^"]*"/g)].map((a) => a[1].toLowerCase()));

describe("webLink", () => {
  it("is live for absolute http and https only", () => {
    expect(webLink("https://example.com/a?b#c")).toBe("https://example.com/a?b#c");
    expect(webLink("HTTP://example.com")).toBe("http://example.com/");
    for (const bad of ["javascript:alert(1)", " java\tscript:alert(1)", "data:text/html,x", "file:///etc/passwd", "mailto:a@b.c", "tauri://localhost/", "kcanvas://localhost/a/b/asset", "ipc://localhost/x", "ftp://a.b", "//a.b/c", "/a", "a.md", "#a", "https://good.example@evil.example/", "https://u:p@a.b/", "https://:p@a.b/", "", null, undefined, 5]) {
      expect(webLink(bad), String(bad)).toBeNull();
    }
  });
});

describe("cutText", () => {
  it("cuts after 200,000 characters, never inside a pair", () => {
    const whole = "a".repeat(LIST_TEXT_MAX);
    expect(LIST_TEXT_MAX).toBe(200_000);
    expect(cutText(whole)).toEqual({ text: whole, cut: false });
    expect(cutText(`${whole}b`)).toEqual({ text: whole, cut: true });
    expect(cutText("ab\u{1F600}c", 3)).toEqual({ text: "ab", cut: true });
    expect(cutText("ab\u{1F600}c", 4)).toEqual({ text: "ab\u{1F600}", cut: true });
  });
});

describe("markdown", () => {
  it("draws GitHub's markdown", () => {
    const out = html("# Title\n\n- [x] done\n- [ ] open\n\n| a | b |\n|---|--:|\n| 1 | 2 |\n\n~~old~~ **new** `code`\n\n> quote\n\n---\n\n```rust\nlet a = 1;\n```\n\n3. three");
    for (const t of ["h1", "ul", "input", "table", "del", "strong", "code", "blockquote", "hr", "pre", "ol"]) expect(tags(out), t).toContain(t);
    expect(out.match(/<input[^>]*disabled=""/g)).toHaveLength(2);
    expect(out.match(/<input[^>]*checked=""/g)).toHaveLength(1);
    expect(out).toContain('style="text-align:right"');
    expect(out).toContain('start="3"');
    expect(words(out)).toContain("let a = 1;");
    expect(words(out)).not.toContain("rust");
  });

  it("opens web links, and shows every other link as its text", () => {
    const out = html("[web](https://example.com/a) <https://b.example> www.c.example [mail](mailto:a@b.c) a@b.example [file](file:///etc/passwd) [rel](./x.md) [frag](#x) <tauri://localhost/>");
    expect(links(out)).toEqual(["https://example.com/a", "https://b.example/", "http://www.c.example/"]);
    expect(words(out)).toContain("mail a@b.example file rel frag tauri://localhost/");
    expect(tags(out)).not.toContain("a");
  });

  it("names an image instead of loading it", () => {
    expect(imageText(" a cat ")).toBe("[image: a cat]");
    expect(imageText("")).toBe("[image]");
    const out = html("![a cat](https://example.com/cat.png) [![in a link](x.png)](https://example.com)");
    expect(out).toContain("[image: a cat]");
    expect(out).toContain("[image: in a link]");
    expect(out).not.toContain("cat.png");
  });

  it("makes nothing that loads or runs out of hostile text", () => {
    const hostile = [
      "<script>alert(1)</script>",
      "<img src=x onerror=alert(1)>",
      "text <img src=x onerror=alert(1)> and <b onclick=alert(1)>b</b>",
      `<${FRAME} src="https://example.com"></${FRAME}>`,
      "<div onmouseover=alert(1)>\n\n<svg onload=alert(1)>\n\n</div>",
      "<style>*{display:none}</style>\n<link rel=stylesheet href=//a.b>\n<base href=//a.b><form action=//a.b><object data=x><embed src=x>",
      "[a](javascript:alert(1)) [b](JaVaScRiPt:alert(1)) [c](java&#x73;cript:alert(1)) [d](<java\tscript:alert(1)>) [e](vbscript:x)",
      "[a](data:text/html,<script>alert(1)</script>) ![b](data:image/svg+xml,<svg/onload=alert(1)>)",
      '![x](javascript:alert(1)) ![y](https://a.b/c.png "t") ![z][r]\n\n[r]: https://a.b/d.png',
      "<javascript:alert(1)> <data:text/html,x> <file:///etc/passwd> <kcanvas://localhost/a/b/asset> <ipc://localhost/x>",
      '[a](https://a.b/"onmouseover="alert(1)) [b](https://a.b \'" onclick="alert(1)\')',
      "```<img/onerror=alert(1)>\n<script>alert(1)</script>\n```",
      "| <img src=x> | <script> |\n|---|---|\n| ![a](b) | [c](javascript:d) |",
      "a[^n]\n\n[^n]: <img src=x onerror=alert(1)>",
    ];
    for (const text of [...hostile, hostile.join("\n\n")]) {
      const out = html(text);
      for (const t of ["img", "script", FRAME, "a", "svg", "style", "link", "base", "form", "object", "embed", "b"]) expect(tags(out), text).not.toContain(t);
      for (const a of attributes(out)) expect(a, text).not.toMatch(/^on|^(src|href|srcset|action|data|formaction)$/);
      for (const url of links(out)) expect(url).toMatch(/^https?:/);
    }
    // Raw HTML is there to read.
    expect(html("<script>alert(1)</script>")).toContain("&lt;script&gt;alert(1)&lt;/script&gt;");
    // The checks above do see attributes.
    expect(attributes(html("[a](https://a.b)"))).toContain("data-canvas-doc-link");
  });

  it("shows a link with a user name as its text", () => {
    const out = html("[a](https://good.example@evil.example/) <https://u:p@a.b/> [b](https://a.b/@c)");
    expect(links(out)).toEqual(["https://a.b/@c"]);
    expect(words(out)).toBe("a https://u:p@a.b/ b");
  });

  it("keeps a table cell as wide as its text up to a maximum, in a box that scrolls", () => {
    const out = html("| a |\n|---|\n| 2026-11-02 |");
    expect(out).toMatch(/data-canvas-doc-table="true" class="[^"]*overflow-x-auto[^"]*"><table class="w-max/);
    expect(out).toMatch(/<td class="max-w-\[320px\][^"]*\[overflow-wrap:break-word\]">2026-11-02</);
  });
});

/** Parses, and counts the elements that are put into the element tree on the way. */
const building = (text: string, limit: number) => {
  const push = Array.prototype.push;
  let built = 0;
  Array.prototype.push = function (this: unknown[], ...items: unknown[]) {
    for (const i of items) if ((i as { type?: string } | null)?.type === "element") built++;
    return push.apply(this, items);
  };
  try {
    return { result: parseMarkdown(text, limit), built };
  } finally {
    Array.prototype.push = push;
  }
};
const count = (node: import("./markdown").MdNode): number => (node.children ?? []).reduce((n, c) => n + count(c), node.type === "element" ? 1 : 0);

describe("the limits", () => {
  /** A header of k columns and k rows that are written as one character. */
  const table = (k: number) => `${"|a".repeat(k)}|\n${"|-".repeat(k)}|\n${"|\n".repeat(k)}`;
  const over = { plain: "it has too many parts", over: true };

  it("count a table as columns times rows before it is filled up", () => {
    // 69 x 70 cells, 70 rows and the table's own 3.
    const fits = building(table(69), 5000);
    if (!("tree" in fits.result)) throw new Error(fits.result.plain);
    expect(fits.result.elements).toBe(69 * 70 + 70 + 3);
    expect(count(fits.result.tree)).toBe(fits.result.elements);
    expect(fits.built).toBeGreaterThan(69 * 70);
    // One more of each is refused, and nothing was built for it.
    expect(table(70).length).toBeLessThan(500);
    expect(building(table(70), 5000)).toEqual({ result: over, built: 0 });
  });

  it("add up several tables and everything else", () => {
    const two = `${table(10)}\ntext\n\n${table(10)}`;
    const r = parseMarkdown(two, 1000);
    if (!("tree" in r)) throw new Error(r.plain);
    expect(r.elements).toBe(count(r.tree));
    expect(parseMarkdown(two, r.elements - 1)).toEqual(over);
    expect(parseMarkdown("a\n\n".repeat(20), 20)).toMatchObject({ elements: 20 });
    expect(parseMarkdown("a\n\n".repeat(20), 19)).toEqual(over);
  });

  it("refuse deep nesting", () => {
    expect(parseMarkdown(">".repeat(300), 5000)).toEqual({ plain: "it is nested too deeply" });
    expect("tree" in parseMarkdown(">".repeat(20) + " a", 5000)).toBe(true);
  });

  it("put text in place of a link or image with a very long address or title", () => {
    const url = (n: number) => "https://a.b/".padEnd(n, "x");
    const long = url(MAX_ADDRESS + 1);
    const text = `${"[r] ".repeat(50)}[*in*](${long}) ![pic](${long}) ![p][r] [t](https://a.b "${long}") [same][R]\n\n[r]: ${long}\n[r]: https://second.example`;
    const r = parseMarkdown(text, 5000);
    if (!("tree" in r)) throw new Error(r.plain);
    expect(JSON.stringify(r.tree)).not.toContain("https:");
    const out = html(text);
    expect(links(out)).toEqual([]);
    expect(words(out)).toBe(`${"r ".repeat(50)}in [image: pic] [image: p] t same`);
    expect(out).toContain("<em>in</em>");
    expect(links(html(`[a](${url(MAX_ADDRESS)})`))).toHaveLength(1);
  });

  it("refuse many references to an address that is just short enough", () => {
    const text = `${"[r] ".repeat(1100)}\n\n[r]: ${"https://a.b/".padEnd(1900, "x")}`;
    expect(building(text, 5000)).toEqual({ result: { plain: "its links are too long" }, built: 0 });
  });
});

describe("character references in the worker", () => {
  it("are looked up in what the window decoded", () => {
    expect(referenceNames("&amp; &hellip; &amp; &#39; & x; &no-name; &<b>;")).toEqual(["amp", "hellip"]);
    vi.stubGlobal("document", { createElement: () => ({ innerHTML: "", get textContent() { return this.innerHTML === "&amp;" ? "&" : this.innerHTML; } }) });
    const names = decodeNames("&amp; &nope; &constructor;");
    vi.unstubAllGlobals();
    expect({ ...names }).toEqual({ amp: "&", nope: "&nope;", constructor: "&constructor;" });
    setNames(names);
    const el = standInDocument.createElement();
    const decode = (name: string) => ((el.innerHTML = `&${name};`), el.textContent);
    expect(["amp", "nope", "toString"].map(decode)).toEqual(["&", "&nope;", "&toString;"]);
  });
});

describe("formatMarkdown", () => {
  const workers: FakeWorker[] = [];
  const make = () => {
    const w: FakeWorker = { sent: [], ended: 0, onmessage: null, onerror: null, postMessage: (job) => void w.sent.push(job.text), terminate: () => void w.ended++ };
    workers.push(w);
    return w;
  };
  const turn = () => vi.advanceTimersByTimeAsync(0);
  afterEach(() => {
    vi.useRealTimers();
    workers.length = 0;
  });

  it("works through the documents one at a time and ends each worker", async () => {
    vi.useFakeTimers();
    const a = formatMarkdown("a", 5, new AbortController().signal, make);
    const b = formatMarkdown("b", 5, new AbortController().signal, make);
    await turn();
    expect(workers.map((w) => w.sent)).toEqual([["a"]]);
    const done = { tree: { type: "root", children: [] }, elements: 0 };
    workers[0].onmessage!({ data: done } as MessageEvent);
    expect(await a).toEqual(done);
    await turn();
    expect(workers.map((w) => [w.sent, w.ended])).toEqual([[["a"], 1], [["b"], 0]]);
    workers[1].onerror!({} as ErrorEvent);
    expect(await b).toEqual({ plain: "the formatter could not start" });
  });

  it("stops a text that takes too long, and goes on with the next", async () => {
    vi.useFakeTimers();
    const slow = formatMarkdown("slow", 5, new AbortController().signal, make);
    await vi.advanceTimersByTimeAsync(FORMAT_TIMEOUT_MS);
    expect(await slow).toEqual({ plain: "it takes too long to format" });
    expect(workers[0].ended).toBe(1);
    const broken = formatMarkdown("x", 5, new AbortController().signal, () => {
      throw new Error("no workers");
    });
    expect(await broken).toEqual({ plain: "the formatter could not start" });
  });

  it("ends the worker of a card that is gone, and starts none for one gone before its turn", async () => {
    vi.useFakeTimers();
    const gone = new AbortController();
    const first = formatMarkdown("a", 5, gone.signal, make);
    const second = formatMarkdown("b", 5, gone.signal, make);
    await turn();
    gone.abort();
    expect(await Promise.all([first, second])).toEqual([null, null]);
    expect(workers.map((w) => [w.sent, w.ended])).toEqual([[["a"], 1]]);
  });
});
