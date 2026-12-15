import { describe, expect, it } from "vitest";
import { hasSettingsFlag, hookArgs } from "./hooks";
import { spawnArgs } from "./resume";

const FILE = "/home/me/.local/share/kansei/hooks/settings.json";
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

describe("hookArgs", () => {
  const base = { command: "claude", settingsPath: FILE, enabled: true };

  it("puts --settings in front of a plain Claude tab's args", () => {
    expect(hookArgs({ ...base, args: [] })).toEqual({ args: ["--settings", FILE], hookEvents: true });
    expect(hookArgs({ ...base, args: ["--model", "opus", "--", "fix it"] })).toEqual({
      args: ["--settings", FILE, "--model", "opus", "--", "fix it"],
      hookEvents: true,
    });
  });

  it("composes with --resume from the resume rules", () => {
    const resumed = spawnArgs(["--model", "opus", "-r", "old"], ID, true);
    expect(hookArgs({ ...base, args: resumed }).args).toEqual(["--settings", FILE, "--resume", ID, "--model", "opus"]);
    // Not resumable: the tab's own args, still hooked.
    expect(hookArgs({ ...base, args: spawnArgs(["-c"], ID, false) }).args).toEqual(["--settings", FILE, "-c"]);
  });

  it("leaves a tab with its own --settings alone", () => {
    for (const args of [["--settings", "/mine.json"], ["--settings={\"model\":\"opus\"}", "--resume", ID]]) {
      expect(hookArgs({ ...base, args })).toEqual({ args, hookEvents: false });
    }
  });

  it("does nothing with the pref off, without the hook files, or for other commands", () => {
    expect(hookArgs({ ...base, enabled: false, args: ["-c"] })).toEqual({ args: ["-c"], hookEvents: false });
    expect(hookArgs({ ...base, settingsPath: null, args: [] })).toEqual({ args: [], hookEvents: false });
    expect(hookArgs({ ...base, command: "/bin/bash", args: ["-l"] })).toEqual({ args: ["-l"], hookEvents: false });
  });

  it("never changes the array it was given", () => {
    const args = ["--model", "opus"];
    hookArgs({ ...base, args });
    expect(args).toEqual(["--model", "opus"]);
  });
});
