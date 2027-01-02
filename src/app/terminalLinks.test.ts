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
const { openLink, hoverLink, linkHoverAtom } = await import("./terminalLinks");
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
  it("says how the file opens", async () => {
    for (const [mode, action] of [
      ["edit", "editor"],
      ["view", "editor"],
      ["project", "viewer"],
      [null, "manager"],
    ] as const) {
      ipc.mode = mode;
      hoverLink("k", null, "file:///p/a.rs", null);
      await vi.waitFor(() => expect(store.get(linkHoverAtom)?.action).toBe(action));
    }
    expect(did("check")[0]).toEqual(["check", "/p/a.rs", "/p"]);
  });
});
