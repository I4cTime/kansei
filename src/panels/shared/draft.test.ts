import { describe, expect, it } from "vitest";
import { edited, onLoaded, reverted, sameShape, seedDecision, type DraftSpec, type DraftState } from "./draft";

type Data = { key: string; text: string };
const spec: DraftSpec<Data, { text: string }> = {
  keyOf: (d) => d.key,
  draftOf: (d) => ({ text: d.text }),
  same: (a, b) => a.text === b.text,
};
const edit = (s: DraftState<Data, { text: string }>, text: string) => ({ ...s, draft: { text } });

describe("seedDecision", () => {
  it("seeds an untouched form, keeps a touched one, reseeds on another file", () => {
    expect(seedDecision("user", "user", false)).toBe("seed");
    expect(seedDecision("user", "user", true)).toBe("keep");
    expect(seedDecision("user", "/p", true)).toBe("seed");
    expect(seedDecision(null, "user", false)).toBe("seed");
  });
});

describe("onLoaded", () => {
  const a: Data = { key: "user", text: "a" };
  it("first result seeds", () => {
    const s = onLoaded(null, a, spec);
    expect(s.draft).toEqual({ text: "a" });
    expect(s.base).toBe(a);
    expect(s.diskMoved).toBe(false);
  });

  it("a new result for a clean form reseeds", () => {
    const b: Data = { key: "user", text: "b" };
    const s = onLoaded(onLoaded(null, a, spec), b, spec);
    expect(s.draft).toEqual({ text: "b" });
    expect(s.base).toBe(b);
  });

  it("a new result for an edited form keeps the edit and its base, and remembers that disk moved", () => {
    const b: Data = { key: "user", text: "b" };
    const s = onLoaded(edit(onLoaded(null, a, spec), "typed"), b, spec);
    expect(s.draft).toEqual({ text: "typed" });
    // The save-time conflict check compares with the base: it still sees the change.
    expect(s.base).toBe(a);
    expect(s.latest).toBe(b);
    expect(s.diskMoved).toBe(true);
    // Revert goes to the newest result.
    const r = reverted(s, spec);
    expect(r.draft).toEqual({ text: "b" });
    expect(r.base).toBe(b);
    expect(r.diskMoved).toBe(false);
  });

  it("a result for another scope always reseeds, even over an edit", () => {
    const p: Data = { key: "/proj", text: "p" };
    const s = onLoaded(edit(onLoaded(null, a, spec), "typed"), p, spec);
    expect(s.key).toBe("/proj");
    expect(s.draft).toEqual({ text: "p" });
    expect(s.base).toBe(p);
  });

  it("a result equal to the edit (the form's own save) reseeds", () => {
    const saved: Data = { key: "user", text: "typed" };
    const s = onLoaded(edit(onLoaded(null, a, spec), "typed"), saved, spec);
    expect(s.base).toBe(saved);
    expect(s.diskMoved).toBe(false);
  });

  it("reseed after the panel's own save takes the new result even when it differs", () => {
    const written: Data = { key: "user", text: "typed, cleaned" };
    const s = onLoaded({ ...edit(onLoaded(null, a, spec), "typed"), reseed: true }, written, spec);
    expect(s.draft).toEqual({ text: "typed, cleaned" });
    expect(s.reseed).toBeUndefined();
  });
});

// Hooks-like: `same` ignores empty rows (nothing to save), the shape does not.
type H = Record<string, { command: string }[]>;
type HData = { key: string; hooks: H };
const clean = (h: H) => JSON.stringify(Object.fromEntries(Object.entries(h).map(([k, v]) => [k, v.filter((x) => x.command)]).filter(([, v]) => v.length)));
const hspec: DraftSpec<HData, H> = {
  keyOf: (d) => d.key,
  draftOf: (d) => structuredClone(d.hooks),
  same: (a, b) => clean(a) === clean(b),
};
const base: HData = { key: "/p", hooks: { Pre: [{ command: "x" }] } };
const addEmpty = (h: H): H => ({ ...h, Stop: [...(h.Stop ?? []), { command: "" }] });

describe("touched but not dirty (an empty row)", () => {
  it("sameShape ignores key order and an event emptied again, not an empty row", () => {
    expect(sameShape({ a: 1, b: [1] }, { b: [1], a: 1 })).toBe(true);
    expect(sameShape({ Pre: [{ command: "x" }], Stop: [] }, { Pre: [{ command: "x" }] })).toBe(true);
    expect(sameShape(addEmpty({}), {})).toBe(false);
  });

  it("an empty row survives a new result for the same file; base stays, latest advances", () => {
    const s0 = edited(onLoaded(null, base, hspec), addEmpty, hspec);
    expect(hspec.same(s0.draft, hspec.draftOf(s0.base))).toBe(true); // no Unsaved bar
    const moved: HData = { key: "/p", hooks: { Pre: [{ command: "y" }] } };
    const s1 = onLoaded(s0, moved, hspec);
    expect(s1.draft.Stop).toEqual([{ command: "" }]);
    expect(s1.base).toBe(base);
    expect(s1.latest).toBe(moved);
    expect(s1.diskMoved).toBe(true);
    // Also when the rewrite left the hooks as they were.
    const same: HData = { key: "/p", hooks: { Pre: [{ command: "x" }] } };
    expect(onLoaded(s0, same, hspec).draft.Stop).toEqual([{ command: "" }]);
  });

  it("removing the row again adopts the newest result", () => {
    const moved: HData = { key: "/p", hooks: { Pre: [{ command: "y" }] } };
    const s1 = onLoaded(edited(onLoaded(null, base, hspec), addEmpty, hspec), moved, hspec);
    const s2 = edited(s1, (h) => ({ ...h, Stop: [] }), hspec);
    expect(s2.base).toBe(moved);
    expect(s2.draft).toEqual({ Pre: [{ command: "y" }] });
    expect(s2.diskMoved).toBe(false);
    // Without a newer result the edit is just applied.
    const s3 = edited(edited(onLoaded(null, base, hspec), addEmpty, hspec), (h) => ({ ...h, Stop: [] }), hspec);
    expect(s3.base).toBe(base);
    expect(s3.draft.Stop).toEqual([]);
  });

  it("a dirty draft still survives, an untouched one still reseeds", () => {
    const moved: HData = { key: "/p", hooks: { Pre: [{ command: "y" }] } };
    const dirty = edited(onLoaded(null, base, hspec), (h) => ({ ...h, Stop: [{ command: "echo" }] }), hspec);
    expect(onLoaded(dirty, moved, hspec).draft.Stop).toEqual([{ command: "echo" }]);
    const untouched = onLoaded(onLoaded(null, base, hspec), moved, hspec);
    expect(untouched.base).toBe(moved);
    expect(untouched.draft).toEqual({ Pre: [{ command: "y" }] });
  });

  it("a key change reseeds a touched draft; reseedNext still wins", () => {
    const touched = edited(onLoaded(null, base, hspec), addEmpty, hspec);
    const user: HData = { key: "user", hooks: {} };
    const s = onLoaded(touched, user, hspec);
    expect(s.key).toBe("user");
    expect(s.draft).toEqual({});
    const saved: HData = { key: "/p", hooks: { Pre: [{ command: "x" }] } };
    expect(onLoaded({ ...touched, reseed: true }, saved, hspec).draft).toEqual({ Pre: [{ command: "x" }] });
  });
});
