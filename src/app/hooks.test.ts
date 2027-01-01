import { describe, expect, it } from "vitest";
import { hasMcpFlag, hasSettingsFlag, sessionArgs, sessionFiles } from "./hooks";
import { spawnArgs } from "./resume";

const DATA = "/home/me/.local/share/kansei";
const HOOKS = `${DATA}/hooks/settings.json`;
const CANVAS = `${DATA}/canvas/settings.json`;
const BOTH = `${DATA}/canvas/settings-hooks.json`;
const MCP = `${DATA}/canvas/mcp.json`;
const ID = "aaaaaaaa-0000-4000-8000-000000000001";

describe("hasSettingsFlag", () => {
  it("finds --settings in both spellings, not after --", () => {
    expect(hasSettingsFlag([])).toBe(false);
    expect(hasSettingsFlag(["--model", "opus"])).toBe(false);
    expect(hasSettingsFlag(["--settings", "/x.json"])).toBe(true);
    expect(hasSettingsFlag(["--settings={}"])).toBe(true);
    expect(hasSettingsFlag(["--setting-sources", "user"])).toBe(false);
    expect(hasSettingsFlag(["--", "--settings"])).toBe(false);
  });
});

describe("hasMcpFlag", () => {
  it("finds --mcp-config and --strict-mcp-config in both spellings, not after --", () => {
    for (const args of [["--mcp-config", "/x.json"], ["--mcp-config=/x.json"], ["--strict-mcp-config"], ["--strict-mcp-config=true"]]) {
      expect(hasMcpFlag(["--model", "opus", ...args]), args[0]).toBe(true);
    }
    for (const args of [[], ["--mcp-debug"], ["--", "--mcp-config", "x"]]) expect(hasMcpFlag(args)).toBe(false);
  });
});

describe("sessionFiles", () => {
  it("joins a data dir with or without a trailing slash", () => {
    const want = { hooks: HOOKS, canvas: CANVAS, canvasHooks: BOTH, mcp: MCP };
    expect(sessionFiles(DATA)).toEqual(want);
    expect(sessionFiles(`${DATA}/`)).toEqual(want);
  });
});

describe("sessionArgs", () => {
  const base = { command: "claude", dataDir: DATA, hookEvents: true, canvas: true };
  const hooksOnly = { ...base, canvas: false };

  it("picks the files for the four pref combinations", () => {
    const args = ["--model", "opus"];
    expect(sessionArgs({ ...base, args })).toEqual({ args: ["--mcp-config", MCP, "--settings", BOTH, ...args], hookEvents: true });
    expect(sessionArgs({ ...base, hookEvents: false, args })).toEqual({ args: ["--mcp-config", MCP, "--settings", CANVAS, ...args], hookEvents: false });
    expect(sessionArgs({ ...hooksOnly, args })).toEqual({ args: ["--settings", HOOKS, ...args], hookEvents: true });
    expect(sessionArgs({ ...hooksOnly, hookEvents: false, args })).toEqual({ args, hookEvents: false });
  });

  it("composes with --resume from the resume rules", () => {
    const resumed = spawnArgs(["--model", "opus", "-r", "old"], ID, true);
    expect(sessionArgs({ ...base, args: resumed }).args).toEqual(["--mcp-config", MCP, "--settings", BOTH, "--resume", ID, "--model", "opus"]);
    // Not resumable: the tab's own args, still wired.
    expect(sessionArgs({ ...hooksOnly, args: spawnArgs(["-c"], ID, false) }).args).toEqual(["--settings", HOOKS, "-c"]);
  });

  it("leaves a tab's own --settings alone and still adds the tools", () => {
    for (const args of [["--settings", "/mine.json"], ['--settings={"model":"opus"}', "--resume", ID]]) {
      expect(sessionArgs({ ...base, args })).toEqual({ args: ["--mcp-config", MCP, ...args], hookEvents: false });
      expect(sessionArgs({ ...hooksOnly, args })).toEqual({ args, hookEvents: false });
    }
  });

  it("leaves a tab's own MCP flags alone and still adds the settings", () => {
    for (const args of [["--mcp-config", "/mine.json"], ["--mcp-config=/mine.json"], ["--strict-mcp-config"], ["--strict-mcp-config=true"]]) {
      expect(sessionArgs({ ...base, args })).toEqual({ args: ["--settings", BOTH, ...args], hookEvents: true });
      expect(sessionArgs({ ...base, args: [...args, "--settings", "/s"] })).toEqual({ args: [...args, "--settings", "/s"], hookEvents: false });
    }
  });

  it("does nothing for other commands", () => {
    expect(sessionArgs({ ...base, command: "/bin/bash", args: ["-l"] })).toEqual({ args: ["-l"], hookEvents: false });
  });

  it("never lets --mcp-config swallow a word of the tab's args", () => {
    const own = ["--settings", "/mine.json"];
    const cases: string[][] = [
      [],
      ["fix it"],
      ["-"],
      [""],
      ["--", "fix it"],
      ["-c", "fix it"],
      ["fix it", ...own],
      ["-", ...own],
      ["", ...own],
      ["fix it", "--settings={}", "--", "more"],
      [...own, "fix it"],
      ["--model", "opus", ...own, "--", "fix it"],
      ["fix it", "--", ...own],
    ];
    for (const args of cases) {
      for (const hookEvents of [true, false]) {
        const out = sessionArgs({ ...base, hookEvents, args }).args;
        const i = out.indexOf("--mcp-config");
        expect(out[i + 1]).toBe(MCP);
        // The next word is a flag, and the tab's own words keep their order.
        expect(out[i + 2], JSON.stringify(args)).toMatch(/^--?[a-z]/);
        const rest = out.filter((_, n) => n !== i && n !== i + 1);
        expect(rest.slice(rest.length - args.length)).toEqual(args);
      }
    }
    expect(sessionArgs({ ...base, args: ["fix it", ...own] }).args).toEqual(["fix it", "--mcp-config", MCP, ...own]);
  });

  it("never changes the array it was given", () => {
    const args = ["fix it", "--settings", "/mine.json"];
    sessionArgs({ ...base, args });
    expect(args).toEqual(["fix it", "--settings", "/mine.json"]);
  });
});
