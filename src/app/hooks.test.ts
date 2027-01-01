import { describe, expect, it } from "vitest";
import { hasMcpFlag, hasSettingsFlag, isConfined, sessionArgs, sessionFiles } from "./hooks";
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

describe("isConfined", () => {
  it("finds the three flags in both spellings, also after --", () => {
    for (const flag of ["--restricted", "--safe-mode", "--bare"]) {
      expect(isConfined(["--model", "opus", flag]), flag).toBe(true);
      expect(isConfined([`${flag}=true`]), flag).toBe(true);
      expect(isConfined(["--append-system-prompt", "--", flag]), flag).toBe(true);
    }
    for (const args of [[], ["--model", "opus"], ["--barely"], ["--name=--bare"], ["bare"]]) expect(isConfined(args), args[0]).toBe(false);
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

  it("gives a confined tab no canvas: the hook events alone, or nothing", () => {
    for (const flag of ["--restricted", "--safe-mode", "--bare", "--restricted=true"]) {
      const args = ["--model", "opus", flag];
      expect(sessionArgs({ ...base, args }), flag).toEqual({ args: ["--settings", HOOKS, ...args], hookEvents: true });
      expect(sessionArgs({ ...base, hookEvents: false, args }), flag).toEqual({ args, hookEvents: false });
      const own = [flag, "--settings", "/mine.json"];
      expect(sessionArgs({ ...base, args: own }), flag).toEqual({ args: own, hookEvents: false });
    }
  });

  it("puts --mcp-config at the very front, before a long flag, or leaves it out", () => {
    const own = ["--settings", "/mine.json"];
    // The tab's args, and whether it gets the canvas server.
    const cases: [string[], boolean][] = [
      [[], true],
      [["fix it"], true],
      [["-"], true],
      [[""], true],
      [["--", "fix it"], true],
      [["-c", "fix it"], true],
      [["fix it", ...own], false],
      [["-", ...own], false],
      [["", ...own], false],
      [["fix it", "--settings={}", "--", "more"], false],
      [[...own, "fix it"], true],
      [["--model", "opus", ...own, "--", "fix it"], true],
      [["fix it", "--", ...own], true],
      [["-c", ...own], false],
      [["-5", ...own], false],
      [["fix", "--append-system-prompt", "--settings=x"], false],
      [["--append-system-prompt", "--", ...own], true],
    ];
    for (const [args, server] of cases) {
      for (const hookEvents of [true, false]) {
        const out = sessionArgs({ ...base, hookEvents, args }).args;
        const at = JSON.stringify(args);
        expect(out.includes("--mcp-config"), at).toBe(server);
        // The tab's own words stay together and in order, at the end.
        expect(out.slice(out.length - args.length), at).toEqual(args);
        if (!server) {
          expect(out, at).toEqual(args);
          continue;
        }
        expect(out.slice(0, 2), at).toEqual(["--mcp-config", MCP]);
        expect(out[2], at).toMatch(/^--[a-z]/);
      }
    }
  });

  it("passes Kansei's settings when a -- hides the tab's own", () => {
    // The scan stops at any --, also one that is a flag's value. The placement is still safe.
    const args = ["--append-system-prompt", "--", "--settings", "/m"];
    expect(sessionArgs({ ...base, args })).toEqual({ args: ["--mcp-config", MCP, "--settings", BOTH, ...args], hookEvents: true });
  });

  it("never changes the array it was given", () => {
    const args = ["fix it", "--settings", "/mine.json"];
    sessionArgs({ ...base, args });
    expect(args).toEqual(["fix it", "--settings", "/mine.json"]);
  });
});
