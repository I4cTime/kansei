import { isValidElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { LinkCheck } from "../lib/ipc";
import type { OpenEditorOptions } from "../panels/shared/EditorSheet";

// What a click on a file link does, against a fake backend and the real editor sheet.
const ipc = vi.hoisted(() => ({
  mode: null as string | null,
  exists: true,
  checkFails: false,
  text: null as string | null,
  calls: [] as unknown[][],
  held: null as Promise<void> | null,
  hold: null as (() => void) | null,
}));
vi.mock("@tauri-apps/plugin-opener", () => ({
  openUrl: async (uri: string) => void ipc.calls.push(["browser", uri]),
  revealItemInDir: async (path: string) => void ipc.calls.push(["manager", path]),
}));
vi.mock("../lib/ipc", async (original) => ({
  ...(await original<object>()),
  files: {
    paths: async () => ({ home: "/home/me", appData: "/data" }),
    linkCheck: async (path: string, cwd?: string): Promise<LinkCheck> => {
      ipc.calls.push(["check", path, cwd]);
      await ipc.held;
      if (ipc.checkFails) throw new Error("no");
      return { exists: ipc.exists, mode: ipc.mode as LinkCheck["mode"], reason: null };
    },
    readProject: async (cwd: string, path: string) => {
      ipc.calls.push(["read", cwd, path]);
      if (ipc.text === null) throw new Error("cannot show it");
      return ipc.text;
    },
  },
}));
const { openLink, hoverLink, leaveLink, linkHoverAtom } = await import("./terminalLinks");
const { tabsAtom } = await import("./tabState");
const { store } = await import("./store");
const { overlayAtom } = await import("../lib/overlay");

/** The open editor sheet: the options it was given and its first render. */
function sheet() {
  const node = store.get(overlayAtom)?.node;
  if (!isValidElement<{ opts: OpenEditorOptions }>(node)) return null;
  return { opts: node.props.opts, html: renderToStaticMarkup(node) };
}
const did = (what: string) => ipc.calls.filter((c) => c[0] === what);
const SAVE = 'title="Save (Ctrl+S)"';

beforeEach(() => {
  Object.assign(ipc, { mode: null, exists: true, checkFails: false, text: null, calls: [] });
  store.set(overlayAtom, null);
  store.set(tabsAtom, [{ key: "k", cwd: "/p" }] as never);
});

describe("openLink with a file", () => {
  it("opens a config file editable, as before", async () => {
    ipc.mode = "edit";
    expect(await openLink("k", "file:///p/CLAUDE.md#L3")).toBe("editor");
    const s = sheet()!;
    expect(s.opts).toEqual({ path: "/p/CLAUDE.md", readOnly: false, line: 3 });
    expect(s.html).toContain(SAVE);
    expect(s.html).not.toContain("read only");
    expect(did("read")).toEqual([]);
  });

  it("opens a file the allowlist only reads as a view, as before", async () => {
    ipc.mode = "view";
    expect(await openLink("k", "file:///home/me/.claude/plugins/x/.mcp.json")).toBe("editor");
    expect(sheet()!.opts.readOnly).toBe(true);
    expect(sheet()!.opts.load).toBeUndefined();
  });

  it("opens a project file read only, at its line, with the text it read", async () => {
    Object.assign(ipc, { mode: "project", text: "fn main() {}" });
    expect(await openLink("k", "file:///p/src/main.rs:12")).toBe("editor");
    expect(did("check")).toEqual([["check", "/p/src/main.rs", "/p"]]);
    expect(did("read")).toEqual([["read", "/p", "/p/src/main.rs"]]);
    expect(did("manager")).toEqual([]);
    const s = sheet()!;
    expect(s.opts).toMatchObject({ path: "/p/src/main.rs", readOnly: true, line: 12 });
    expect(await s.opts.load!()).toBe("fn main() {}");
    expect(s.html).toContain("read only");
    expect(s.html).toContain("Read-only: Kansei shows the files of a project");
    expect(s.html).not.toContain(SAVE);
    // Nothing to lose: Esc closes it without a question.
    expect(store.get(overlayAtom)!.onEscape!()).toBe(true);
  });

  it("does not wrap a project file with a very long line", async () => {
    for (const [text, wrap] of [["# a\nb", undefined], ["a".repeat(10_001), false]] as const) {
      Object.assign(ipc, { mode: "project", text });
      await openLink("k", "file:///p/notes.md");
      expect(sheet()!.opts.wrap).toBe(wrap);
    }
  });

  it("marks disguising characters in the header and reads the real path", async () => {
    Object.assign(ipc, { mode: "project", text: "x" });
    await openLink("k", "file:///p/a%E2%80%AEgnp.sh");
    expect(did("read")).toEqual([["read", "/p", "/p/a\u202egnp.sh"]]);
    expect(sheet()!.html).toContain("a\ufffdgnp.sh");
    expect(sheet()!.html).not.toContain("\u202e");
  });

  it("opens an empty project file too", async () => {
    Object.assign(ipc, { mode: "project", text: "" });
    expect(await openLink("k", "file:///p/empty.txt")).toBe("editor");
  });

  it("shows a refused file in the file manager", async () => {
    expect(await openLink("k", "file:///p/.env")).toBe("manager");
    expect(did("manager")).toEqual([["manager", "/p/.env"]]);
    expect(did("read")).toEqual([]);
    expect(sheet()).toBeNull();
  });

  it("falls back to the file manager when the read or the check fails", async () => {
    ipc.mode = "project";
    expect(await openLink("k", "file:///p/gone.rs")).toBe("manager");
    ipc.checkFails = true;
    expect(await openLink("k", "file:///p/a.rs")).toBe("manager");
    expect(sheet()).toBeNull();
  });

  it("shows any file in the file manager with Ctrl", async () => {
    Object.assign(ipc, { mode: "project", text: "x" });
    expect(await openLink("k", "file:///p/a.rs", { ctrlKey: true })).toBe("manager");
    expect(did("read")).toEqual([]);
  });

  it("asks without a folder for a tab that is gone, and opens nothing for a missing file", async () => {
    expect(await openLink("other", "file:///p/a.rs")).toBe("manager");
    expect(did("check")).toEqual([["check", "/p/a.rs", undefined]]);
    ipc.exists = false;
    expect(await openLink("k", "file:///p/a.rs")).toBe("missing");
    expect(did("manager")).toHaveLength(1);
  });
});

describe("hoverLink", () => {
  const A = "file:///p/a.rs";
  const hover = (uri = A) => hoverLink("k", null, uri, null);
  const action = () => store.get(linkHoverAtom)?.action;
  const wait = (ms: number) => vi.advanceTimersByTimeAsync(ms);
  const asked = () => did("check").map((c) => c[1]);

  beforeEach(() => {
    vi.useFakeTimers();
    return async () => {
      leaveLink("k");
      ipc.hold?.();
      ipc.hold = null;
      await wait(1000);
      vi.useRealTimers();
    };
  });

  /** Checks stay open until the returned function is called. */
  const holdChecks = () => {
    let open: () => void = () => {};
    ipc.held = new Promise<void>((r) => (open = r));
    ipc.hold = () => {
      ipc.held = null;
      open();
    };
    return ipc.hold;
  };

  it.each([
    ["edit", "editor"],
    ["view", "editor"],
    ["project", "viewer"],
    [null, "manager"],
  ])("says how a file with mode %s opens", async (mode, want) => {
    ipc.mode = mode;
    hover();
    expect(action()).toBeNull();
    await wait(150);
    expect(action()).toBe(want);
    expect(did("check")).toEqual([["check", "/p/a.rs", "/p"]]);
  });

  it("asks once, about the last of three links hovered in a row", async () => {
    for (const name of ["a", "b", "c"]) {
      hover(`file:///p/${name}.rs`);
      await wait(50);
      leaveLink("k");
    }
    hover("file:///p/c.rs");
    await wait(1000);
    expect(asked()).toEqual(["/p/c.rs"]);
  });

  it("asks nothing for a link left before the delay, or a web link", async () => {
    hover();
    await wait(100);
    leaveLink("k");
    await wait(1000);
    hover("https://a.dev");
    await wait(1000);
    expect(asked()).toEqual([]);
  });

  it("asks once per finished check while a link is redrawn all the time", async () => {
    const release = holdChecks();
    const redraw = async (ms: number) => {
      for (let t = 0; t < ms; t += 10) {
        leaveLink("k");
        hover();
        await wait(10);
      }
    };
    await redraw(2000);
    expect(asked()).toHaveLength(1);
    ipc.mode = "project";
    release();
    await redraw(300);
    // Answered, asked again after the delay, and the strip keeps the answer meanwhile.
    expect(asked().length).toBeGreaterThan(1);
    expect(asked().length).toBeLessThanOrEqual(4);
    leaveLink("k");
    hover();
    expect(action()).toBe("viewer");
  });

  it("drops the answer for a link that is no longer hovered and asks about the one that is", async () => {
    const release = holdChecks();
    hover();
    await wait(150);
    for (const name of ["b", "c"]) {
      hover(`file:///p/${name}.rs`);
      await wait(200);
    }
    expect(asked()).toEqual(["/p/a.rs"]);
    release();
    await wait(0);
    expect(asked()).toEqual(["/p/a.rs", "/p/c.rs"]);
    expect(store.get(linkHoverAtom)).toMatchObject({ uri: "file:///p/c.rs", action: "manager" });
  });

  it("drops the answer after the pointer left, and forgets an old one", async () => {
    const release = holdChecks();
    hover();
    await wait(150);
    leaveLink("k");
    release();
    await wait(1000);
    expect(store.get(linkHoverAtom)).toBeNull();
    hover();
    await wait(150);
    expect(action()).toBe("manager");
    leaveLink("k");
    await wait(1000);
    hover();
    expect(action()).toBeNull();
  });
});
