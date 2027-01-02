import { describe, expect, it } from "vitest";
import { edited, onLoaded, type DraftSpec } from "../shared/draft";
import { applyHooks, cleanHooks, hooksDraft, sameHooks, type HooksMap, type MatcherGroup } from "./model";

type Data = { key: string; hooks: HooksMap };
const spec: DraftSpec<Data, HooksMap> = { keyOf: (d) => d.key, ...hooksDraft };
const cmd = (command: string) => ({ type: "command", command });
const data = (hooks: HooksMap): Data => ({ key: "user", hooks });

const base = data({ PreToolUse: [{ matcher: "Bash", hooks: [cmd("x")] }] });
const moved = data({ PreToolUse: [{ matcher: "Bash", hooks: [cmd("y")] }] });
const start = () => onLoaded(null, base, spec);
const set = (event: string, groups: MatcherGroup[]) => (h: HooksMap): HooksMap => ({ ...h, [event]: groups });

/** The form after `fn`, then a changed file. */
const thenMoved = (fn: (h: HooksMap) => HooksMap) => onLoaded(edited(start(), fn, spec), moved, spec);

describe("an added group whose rows were removed again", () => {
  const added = set("Stop", [{ hooks: [cmd("")] }]);
  const emptied = set("Stop", [{ hooks: [] }]);

  it("disk changed first: removing the row takes the newest content", () => {
    const held = thenMoved(added);
    expect(held.draft.Stop).toEqual([{ hooks: [cmd("")] }]); // a new row is kept
    const s = edited(held, emptied, spec);
    expect(s.base).toBe(moved);
    expect(s.draft).toEqual(moved.hooks);
    expect(s.diskMoved).toBe(false);
  });

  it("row removed first: the next result reseeds", () => {
    const s = onLoaded(edited(edited(start(), added, spec), emptied, spec), moved, spec);
    expect(s.base).toBe(moved);
    expect(s.draft).toEqual(moved.hooks);
  });

  it("the same with a matcher, next to an existing group", () => {
    for (const matcher of ["", "Edit"]) {
      const s = thenMoved((h) => ({ ...h, PreToolUse: [...h.PreToolUse, { matcher, hooks: [] }] }));
      expect(s.draft).toEqual(moved.hooks);
    }
  });

  it("without a newer result the empty group stays on screen", () => {
    const s = edited(edited(start(), added, spec), emptied, spec);
    expect(s.base).toBe(base);
    expect(s.draft.Stop).toEqual([{ hooks: [] }]);
  });
});

describe("neighbouring edits", () => {
  it("a row added to an existing group and removed again does not hold the form", () => {
    const held = thenMoved(set("PreToolUse", [{ matcher: "Bash", hooks: [cmd("x"), cmd("")] }]));
    expect(held.diskMoved).toBe(true);
    expect(edited(held, set("PreToolUse", [{ matcher: "Bash", hooks: [cmd("x")] }]), spec).draft).toEqual(moved.hooks);
  });

  it("a matcher typed and cleared on a group that had none does not hold the form", () => {
    const none = data({ PreToolUse: [{ hooks: [cmd("x")] }] });
    const s = edited(onLoaded(null, none, spec), set("PreToolUse", [{ matcher: "", hooks: [cmd("x")] }]), spec);
    expect(onLoaded(s, moved, spec).draft).toEqual(moved.hooks);
  });

  it("clearing an existing matcher is a change", () => {
    const fn = set("PreToolUse", [{ matcher: "", hooks: [cmd("x")] }]);
    expect(sameHooks(fn(base.hooks), base.hooks)).toBe(false);
    expect(thenMoved(fn).base).toBe(base);
  });

  it("a whitespace-only command has nothing to save, but its row is kept like an empty one", () => {
    const fn = set("Stop", [{ hooks: [cmd("  \n")] }]);
    expect(sameHooks(fn(base.hooks), base.hooks)).toBe(true);
    expect(thenMoved(fn).draft.Stop).toEqual([{ hooks: [cmd("  \n")] }]);
  });

  it("removing all rows of an existing group is a change: saving removes the group", () => {
    const fn = set("PreToolUse", [{ matcher: "Bash", hooks: [] }]);
    expect(sameHooks(fn(base.hooks), base.hooks)).toBe(false);
    const s = thenMoved(fn);
    expect(s.base).toBe(base);
    expect(s.draft.PreToolUse).toEqual([{ matcher: "Bash", hooks: [] }]);
    expect(applyHooks({ hooks: base.hooks, model: "m" }, s.draft)).toEqual({ model: "m" });
  });

  it("a trailing space typed into a command is not taken away by a reload", () => {
    expect(thenMoved(set("PreToolUse", [{ matcher: "Bash", hooks: [cmd("x ")] }])).base).toBe(base);
  });
});

describe("cleanHooks", () => {
  it("trims, and drops blank rows, empty matchers, groups and events", () => {
    expect(
      cleanHooks({
        PreToolUse: [
          { matcher: " Bash ", hooks: [cmd(" x "), cmd(" ")], extra: 1 },
          { matcher: "Edit", hooks: [cmd("")] },
          { matcher: " ", hooks: [{ type: "prompt", prompt: "p", timeout: 0 }] },
        ],
        Stop: [{ hooks: [] }],
        SessionEnd: [],
      }),
    ).toEqual({
      PreToolUse: [{ matcher: "Bash", hooks: [cmd("x")], extra: 1 }, { hooks: [{ type: "prompt", prompt: "p" }] }],
    });
  });
});
