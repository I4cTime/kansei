import { describe, expect, it } from "vitest";
import { createDocuments, KEEP, type DocView } from "./cache";
import { LIST_TEXT_MAX, MAX_ELEMENTS, type Formatted } from "./markdown";

const made = (elements: number): Formatted => ({ tree: { type: "root", children: [] }, elements });
const tooMany: Formatted = { plain: "it has too many parts", over: true };
const slow: Formatted = { plain: "it takes too long to format" };

/** Documents over one stored text; `calls` are the formatter's (length and limit). */
function setup(text: string, answer: (limit: number) => Formatted) {
  const calls: [number, number][] = [];
  const state = { reads: 0, fail: "" };
  const docs = createDocuments(
    async () => (state.reads++, state.fail ? { error: state.fail } : { text }),
    async (part, limit, signal) => (calls.push([part.length, limit]), await Promise.resolve(), signal.aborted ? null : answer(limit)),
  );
  const get = (view: DocView, signal = new AbortController().signal) => docs.get("c", "1", view, signal);
  return { calls, state, docs, get };
}

describe("createDocuments", () => {
  it("keeps the most recently used documents only", async () => {
    const { calls, docs } = setup("# a", () => made(1));
    const signal = new AbortController().signal;
    for (let i = 0; i <= KEEP; i++) await docs.get("c", `card${i}`, "list", signal);
    expect(docs.peek("card0", "list")).toBeNull();
    expect(docs.peek("card1", "list")).not.toBeNull();
    expect(docs.peek(`card${KEEP}`, "list")).not.toBeNull();
    // Using one keeps it: card1 is now the newest, card2 the next to go.
    await docs.get("c", "card1", "list", signal);
    await docs.get("c", "another", "list", signal);
    expect(docs.peek("card1", "list")).not.toBeNull();
    expect(docs.peek("card2", "list")).toBeNull();
    expect(calls).toHaveLength(KEEP + 2);
  });

  it("formats a card once for the list, a remount and the expanded view", async () => {
    const { calls, state, docs, get } = setup("# a", () => made(1));
    expect(docs.peek("1", "list")).toBeNull();
    const [a, b] = await Promise.all([get("list"), get("list")]);
    expect(b).toBe(a);
    expect(docs.peek("1", "list")).toBe(a);
    expect(await get("whole")).toEqual(a);
    expect([calls, state.reads]).toEqual([[[3, MAX_ELEMENTS.list]], 1]);
  });

  it("keeps a time-out, also for the expanded view of a cut text", async () => {
    const { calls, get } = setup("a".repeat(LIST_TEXT_MAX + 1), () => slow);
    expect(await get("list")).toMatchObject({ cut: true, formatted: slow });
    const whole = await get("whole");
    expect(whole).toMatchObject({ cut: false, formatted: slow });
    expect(whole && "text" in whole && whole.text.length).toBe(LIST_TEXT_MAX + 1);
    expect(calls).toHaveLength(1);
  });

  it("parses again when expanded only after the list's limit or a cut, and once", async () => {
    const limited = setup("a", (limit) => (limit === MAX_ELEMENTS.list ? tooMany : made(6000)));
    expect(await limited.get("list")).toMatchObject({ formatted: tooMany });
    for (let i = 0; i < 2; i++) expect(await limited.get("whole")).toMatchObject({ formatted: made(6000) });
    expect(await limited.get("list")).toMatchObject({ formatted: tooMany });
    expect(limited.calls).toEqual([[1, 5000], [1, 50_000]]);

    const cut = setup("a".repeat(LIST_TEXT_MAX + 1), () => made(1));
    await cut.get("list");
    await cut.get("whole");
    await cut.get("whole");
    expect(cut.calls).toEqual([[200_000, 5000], [200_001, 50_000]]);
  });

  it("holds the list to its limit when the expanded view came first", async () => {
    const { calls, get } = setup("a", () => made(6000));
    await get("whole");
    expect(await get("list")).toMatchObject({ formatted: tooMany });
    expect(calls).toHaveLength(1);
  });

  it("keeps neither a failed read nor an aborted request", async () => {
    const { calls, state, docs, get } = setup("a", () => made(1));
    state.fail = "gone";
    expect(await get("list")).toEqual({ error: "gone" });
    state.fail = "";
    const gone = new AbortController();
    const aborted = get("list", gone.signal);
    gone.abort();
    expect(await aborted).toBeNull();
    expect(docs.peek("1", "list")).toBeNull();
    expect(await get("list")).toMatchObject({ formatted: made(1) });
    docs.forget("1");
    expect(docs.peek("1", "list")).toBeNull();
    await get("list");
    expect(calls).toHaveLength(2);
  });
});
