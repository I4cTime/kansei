import { describe, expect, it } from "vitest";
import { DEFAULT_PREFS, defaultWorkspaceRoot, sanitizeBoard, sanitizePrefs } from "./prefs";

describe("sanitizePrefs theme keys", () => {
  it("defaults the new keys", () => {
    const p = sanitizePrefs({});
    expect(p.theme).toBe("system");
    expect(p.effects).toBe(true);
    expect(p.claudeTheme).toBe(true);
    expect(p.claudeThemeRestore).toBeNull();
    expect(p).toEqual(DEFAULT_PREFS);
  });

  it("keeps known theme sources and bundled presets only", () => {
    for (const t of ["system", "dark", "light", "omarchy", "preset:night-city", "preset:outrun"]) expect(sanitizePrefs({ theme: t }).theme).toBe(t);
    for (const t of ["preset:nope", "preset:", "solarized", 3, null]) expect(sanitizePrefs({ theme: t }).theme).toBe("system");
  });

  it("type-checks effects, claudeTheme and claudeThemeRestore", () => {
    const p = sanitizePrefs({ effects: false, claudeTheme: false, claudeThemeRestore: "dark-ansi" });
    expect([p.effects, p.claudeTheme, p.claudeThemeRestore]).toEqual([false, false, "dark-ansi"]);
    const q = sanitizePrefs({ effects: "no", claudeTheme: 0, claudeThemeRestore: 5 });
    expect([q.effects, q.claudeTheme, q.claudeThemeRestore]).toEqual([true, true, null]);
  });
});

describe("sanitizePrefs board", () => {
  const board = { owner: "acme", projectNumber: 7, hubRepo: "acme/hub", projectId: "PVT_x", url: "https://github.com/users/acme/projects/7", title: "Plans" };

  it("defaults to not configured", () => {
    expect(DEFAULT_PREFS.board).toBeNull();
    expect(sanitizePrefs({}).board).toBeNull();
    expect(sanitizePrefs({ board: null }).board).toBeNull();
  });

  it("keeps a complete config, trimmed", () => {
    expect(sanitizePrefs({ board }).board).toEqual(board);
    expect(sanitizeBoard({ ...board, owner: " acme ", hubRepo: "acme/hub " })).toEqual(board);
    expect(sanitizeBoard({ ...board, hubRepo: "my.org/some_repo-2" })?.hubRepo).toBe("my.org/some_repo-2");
  });

  it("drops the whole object when a field is missing or wrong", () => {
    const bad: Record<string, unknown>[] = [
      { owner: "" },
      { owner: "   " },
      { owner: 5 },
      { projectNumber: 0 },
      { projectNumber: -1 },
      { projectNumber: 1.5 },
      { projectNumber: "7" },
      { hubRepo: "hub" },
      { hubRepo: "acme/hub/x" },
      { hubRepo: "acme/h b" },
      { projectId: "" },
      { url: null },
      { title: undefined },
    ];
    for (const patch of bad) expect(sanitizePrefs({ board: { ...board, ...patch } }).board, JSON.stringify(patch)).toBeNull();
    expect(sanitizePrefs({ board: "acme/7" }).board).toBeNull();
  });
});

describe("sanitizePrefs tab status keys", () => {
  it("defaults to a 200k window with notifications on", () => {
    expect([DEFAULT_PREFS.contextWindow, DEFAULT_PREFS.notifyWaiting]).toEqual([200_000, true]);
  });

  it("clamps the window to 50k..2M and type-checks notifyWaiting", () => {
    expect(sanitizePrefs({ contextWindow: 1000 }).contextWindow).toBe(50_000);
    expect(sanitizePrefs({ contextWindow: 5_000_000 }).contextWindow).toBe(2_000_000);
    expect(sanitizePrefs({ contextWindow: 500_000.4 }).contextWindow).toBe(500_000);
    expect(sanitizePrefs({ contextWindow: "1M" }).contextWindow).toBe(200_000);
    expect(sanitizePrefs({ notifyWaiting: false }).notifyWaiting).toBe(false);
    expect(sanitizePrefs({ notifyWaiting: "no" }).notifyWaiting).toBe(true);
  });
});

describe("sanitizePrefs resumeOnRestart", () => {
  it("defaults to on and keeps only booleans", () => {
    expect(DEFAULT_PREFS.resumeOnRestart).toBe(true);
    expect(sanitizePrefs({}).resumeOnRestart).toBe(true);
    expect(sanitizePrefs({ resumeOnRestart: false }).resumeOnRestart).toBe(false);
    expect(sanitizePrefs({ resumeOnRestart: "no" }).resumeOnRestart).toBe(true);
  });
});

describe("sanitizePrefs hookEvents", () => {
  it("defaults to on and keeps only booleans", () => {
    expect(DEFAULT_PREFS.hookEvents).toBe(true);
    expect(sanitizePrefs({}).hookEvents).toBe(true);
    expect(sanitizePrefs({ hookEvents: false }).hookEvents).toBe(false);
    expect(sanitizePrefs({ hookEvents: 0 }).hookEvents).toBe(true);
  });
});

describe("sanitizePrefs watchFiles", () => {
  it("defaults to on and keeps only booleans", () => {
    expect(DEFAULT_PREFS.watchFiles).toBe(true);
    expect(sanitizePrefs({}).watchFiles).toBe(true);
    expect(sanitizePrefs({ watchFiles: false }).watchFiles).toBe(false);
    expect(sanitizePrefs({ watchFiles: "no" }).watchFiles).toBe(true);
  });
});

describe("sanitizePrefs launchMemory", () => {
  it("defaults to empty and keeps valid entries only", () => {
    expect(DEFAULT_PREFS.launchMemory).toEqual([]);
    expect(sanitizePrefs({}).launchMemory).toEqual([]);
    expect(sanitizePrefs({ launchMemory: "x" }).launchMemory).toEqual([]);
    const kept = sanitizePrefs({ launchMemory: [{ folder: "/p/a/", form: { model: "opus" } }, { folder: "rel", form: { model: "opus" } }] }).launchMemory;
    expect(kept).toHaveLength(1);
    expect(kept[0]).toMatchObject({ folder: "/p/a", form: { model: "opus", permissionMode: "" } });
  });
});

describe("sanitizePrefs paletteRecent", () => {
  it("defaults to empty, keeps strings in order without duplicates, caps at 8", () => {
    expect(DEFAULT_PREFS.paletteRecent).toEqual([]);
    expect(sanitizePrefs({ paletteRecent: "panel:board" }).paletteRecent).toEqual([]);
    expect(sanitizePrefs({ paletteRecent: ["panel:board", 3, "", "panel:board", " theme:dark "] }).paletteRecent).toEqual(["panel:board", "theme:dark"]);
    const ten = Array.from({ length: 10 }, (_, i) => `panel:p${i}`);
    expect(sanitizePrefs({ paletteRecent: ten }).paletteRecent).toEqual(ten.slice(0, 8));
  });
});

describe("sanitizePrefs projectAccents", () => {
  it("defaults to on and keeps a boolean", () => {
    expect(DEFAULT_PREFS.projectAccents).toBe(true);
    expect(sanitizePrefs({}).projectAccents).toBe(true);
    expect(sanitizePrefs({ projectAccents: false }).projectAccents).toBe(false);
    expect(sanitizePrefs({ projectAccents: "off" }).projectAccents).toBe(true);
  });
});

describe("sanitizePrefs memoryView", () => {
  it("defaults to the list and keeps list or graph only", () => {
    expect(DEFAULT_PREFS.memoryView).toBe("list");
    expect(sanitizePrefs({}).memoryView).toBe("list");
    expect(sanitizePrefs({ memoryView: "graph" }).memoryView).toBe("graph");
    expect(sanitizePrefs({ memoryView: "list" }).memoryView).toBe("list");
    expect(sanitizePrefs({ memoryView: "tree" }).memoryView).toBe("list");
    expect(sanitizePrefs({ memoryView: true }).memoryView).toBe("list");
  });
});

describe("sanitizePrefs scratchpad", () => {
  it("defaults to closed at 220 px", () => {
    expect(sanitizePrefs({}).scratchOpen).toBe(false);
    expect(sanitizePrefs({}).scratchHeight).toBe(220);
  });

  it("type-checks scratchOpen and keeps scratchHeight from 120 to 4000, rounded", () => {
    expect(sanitizePrefs({ scratchOpen: true }).scratchOpen).toBe(true);
    expect(sanitizePrefs({ scratchOpen: "yes" }).scratchOpen).toBe(false);
    expect(sanitizePrefs({ scratchHeight: 333.6 }).scratchHeight).toBe(334);
    expect(sanitizePrefs({ scratchHeight: 10 }).scratchHeight).toBe(120);
    expect(sanitizePrefs({ scratchHeight: 99999 }).scratchHeight).toBe(4000);
    expect(sanitizePrefs({ scratchHeight: "300" }).scratchHeight).toBe(220);
    expect(sanitizePrefs({ scratchHeight: Number.POSITIVE_INFINITY }).scratchHeight).toBe(220);
  });
});

describe("sanitizePrefs canvas", () => {
  it("defaults to 480 px, opening when a card arrives", () => {
    expect([DEFAULT_PREFS.canvasWidth, DEFAULT_PREFS.canvasAutoOpen]).toEqual([480, true]);
    expect(sanitizePrefs({}).canvasWidth).toBe(480);
    expect(sanitizePrefs({}).canvasAutoOpen).toBe(true);
  });

  it("keeps canvasWidth from 320 to 4000, rounded, and type-checks canvasAutoOpen", () => {
    expect(sanitizePrefs({ canvasWidth: 612.4 }).canvasWidth).toBe(612);
    expect(sanitizePrefs({ canvasWidth: 10 }).canvasWidth).toBe(320);
    expect(sanitizePrefs({ canvasWidth: 99999 }).canvasWidth).toBe(4000);
    expect(sanitizePrefs({ canvasWidth: "500" }).canvasWidth).toBe(480);
    expect(sanitizePrefs({ canvasWidth: Number.NaN }).canvasWidth).toBe(480);
    expect(sanitizePrefs({ canvasAutoOpen: false }).canvasAutoOpen).toBe(false);
    expect(sanitizePrefs({ canvasAutoOpen: "no" }).canvasAutoOpen).toBe(true);
  });

  it("has the tools and the images Claude reads on by default and keeps only booleans", () => {
    for (const key of ["canvas", "canvasAutoImages"] as const) {
      expect(DEFAULT_PREFS[key], key).toBe(true);
      expect(sanitizePrefs({})[key], key).toBe(true);
      expect(sanitizePrefs({ [key]: false })[key], key).toBe(false);
      expect(sanitizePrefs({ [key]: 0 })[key], key).toBe(true);
    }
  });
});

describe("defaultWorkspaceRoot", () => {
  it("is <home>/Develop for the normal data dir", () => {
    expect(defaultWorkspaceRoot({ home: "/home/me", appDataOverride: false })).toBe("/home/me/Develop");
  });

  it("is none when the data dir comes from KANSEI_DATA_DIR", () => {
    expect(defaultWorkspaceRoot({ home: "/home/me", appDataOverride: true })).toBeNull();
  });
});
