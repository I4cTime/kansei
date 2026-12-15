import { describe, expect, it } from "vitest";
import type { Plugin, PluginContents } from "../../lib/ipc";
import { applyEnabled, cliCommand, contentSummary, groupByMarketplace, invocation, searchPlugins, shellQuote, sourceLabel, switchState } from "./model";

const empty: PluginContents = { skills: [], commands: [], agents: [], hooks: [], mcpServers: [], lspServers: [], outputStyles: [], workflows: [], themes: [], monitors: [], bin: [] };

function plugin(id: string, over: Partial<Plugin> = {}): Plugin {
  const [name, marketplace] = id.split("@");
  return {
    id,
    name,
    marketplace: marketplace ?? null,
    namespace: name,
    displayName: null,
    version: "1.0.0",
    installPath: `/h/.claude/plugins/cache/${marketplace}/${name}/1.0.0`,
    scope: "user",
    projectPath: null,
    installs: [],
    description: null,
    author: null,
    homepage: null,
    license: null,
    manifestPath: null,
    manifestSource: "plugin",
    defaultEnabled: true,
    enabled: true,
    enabledBy: null,
    states: { user: null, project: null, local: null, managed: null },
    contents: empty,
    notes: [],
    ...over,
  };
}

describe("groupByMarketplace", () => {
  it("groups by marketplace, sorts groups and labels, puts the unnamed group last", () => {
    const list = [plugin("zeta@b"), plugin("alpha@b", { displayName: "Zz top" }), plugin("solo"), plugin("mid@a")];
    const g = groupByMarketplace(list);
    expect(g.map((x) => x.marketplace)).toEqual(["a", "b", "(no marketplace)"]);
    // Sorted by label: "zeta" before the display name "Zz top".
    expect(g[1].plugins.map((p) => p.id)).toEqual(["zeta@b", "alpha@b"]);
  });
});

describe("searchPlugins", () => {
  const list = [
    plugin("vercel@official", { description: "Deploy web apps", contents: { ...empty, skills: [{ name: "ai-sdk", description: null, path: null }], hooks: ["SessionStart"] } }),
    plugin("qring@q-ring", { author: "I4cTime", contents: { ...empty, mcpServers: ["q-ring"] } }),
  ];
  it("matches id, description, author and contributed names, every word", () => {
    expect(searchPlugins(list, "").length).toBe(2);
    expect(searchPlugins(list, "DEPLOY").map((p) => p.id)).toEqual(["vercel@official"]);
    expect(searchPlugins(list, "ai-sdk").map((p) => p.id)).toEqual(["vercel@official"]);
    expect(searchPlugins(list, "sessionstart").map((p) => p.id)).toEqual(["vercel@official"]);
    expect(searchPlugins(list, "i4c q-ring").map((p) => p.id)).toEqual(["qring@q-ring"]);
    expect(searchPlugins(list, "vercel q-ring")).toEqual([]);
  });
});

describe("switchState", () => {
  const states = (user: boolean | null, project: boolean | null, local: boolean | null, managed: boolean | null = null) => ({ user, project, local, managed });
  it("falls back to the default when nothing sets the id", () => {
    expect(switchState({ states: states(null, null, null), defaultEnabled: false }, "user")).toEqual({ on: false, from: "default", overriddenBy: null, effective: false, explicit: false });
  });
  it("reads the value at or below the scope and reports a higher override", () => {
    const p = { states: states(true, null, false), defaultEnabled: true };
    expect(switchState(p, "user")).toEqual({ on: true, from: "user", overriddenBy: "local", effective: false, explicit: true });
    expect(switchState(p, "project")).toEqual({ on: true, from: "user", overriddenBy: "local", effective: false, explicit: false });
    expect(switchState(p, "local")).toEqual({ on: false, from: "local", overriddenBy: null, effective: false, explicit: true });
  });
  it("a higher source with the same value is not an override; managed wins", () => {
    expect(switchState({ states: states(true, true, null), defaultEnabled: false }, "user").overriddenBy).toBeNull();
    const m = switchState({ states: states(true, null, null, false), defaultEnabled: true }, "local");
    expect(m).toMatchObject({ on: true, overriddenBy: "managed", effective: false });
  });
});

describe("applyEnabled", () => {
  it("sets the id and keeps every other key in order", () => {
    const s = { theme: "dark", enabledPlugins: { "a@m": true }, hooks: {} };
    const out = applyEnabled(s, "b@m", false);
    expect(Object.keys(out)).toEqual(["theme", "enabledPlugins", "hooks"]);
    expect(out.enabledPlugins).toEqual({ "a@m": true, "b@m": false });
    expect(s.enabledPlugins).toEqual({ "a@m": true });
  });
  it("creates enabledPlugins when missing and clears with null", () => {
    expect(applyEnabled({ model: "x" }, "a@m", true)).toEqual({ model: "x", enabledPlugins: { "a@m": true } });
    expect(applyEnabled({ enabledPlugins: { "a@m": true, "b@m": false } }, "a@m", null)).toEqual({ enabledPlugins: { "b@m": false } });
    const same = { enabledPlugins: {} };
    expect(applyEnabled(same, "a@m", null)).toBe(same);
  });
  it("refuses a non-object enabledPlugins", () => {
    expect(() => applyEnabled({ enabledPlugins: ["a@m"] }, "a@m", true)).toThrow(/not an object/);
  });
});

describe("cliCommand", () => {
  it("adds --scope and a cd for project and local installs", () => {
    expect(cliCommand("update", "vercel@official")).toBe("claude plugin update vercel@official");
    expect(cliCommand("uninstall", "vercel@official", "user", "/x")).toBe("claude plugin uninstall vercel@official");
    expect(cliCommand("install", "f@m", "project", "/home/me/my app")).toBe("cd '/home/me/my app' && claude plugin install f@m --scope project");
    expect(cliCommand("update", "f@m", "managed", "/p")).toBe("claude plugin update f@m --scope managed");
    expect(cliCommand("uninstall", "f@m", "local", null)).toBe("claude plugin uninstall f@m --scope local");
  });
  it("quotes only what needs it", () => {
    expect(shellQuote("a-b_c@d.e/f")).toBe("a-b_c@d.e/f");
    expect(shellQuote("it's")).toBe(`'it'\\''s'`);
  });
});

describe("labels", () => {
  it("summarises non-empty kinds in order", () => {
    const c: PluginContents = { ...empty, agents: [{ name: "a", description: null, path: null }], skills: [{ name: "s", description: null, path: null }, { name: "t", description: null, path: null }], hooks: ["Stop"] };
    expect(contentSummary(c).map((x) => x.label)).toEqual(["2 skills", "1 agent", "1 hook event"]);
  });
  it("names how items are invoked and where marketplaces come from", () => {
    expect(invocation("vercel", "commands", "deploy")).toBe("/vercel:deploy");
    expect(invocation("vercel", "agents", "team/lead")).toBe("vercel:team:lead");
    expect(invocation("vercel", "themes", "dark")).toBeNull();
    expect(sourceLabel({ sourceType: "directory", source: "/home/me/src/mk" }, "/home/me")).toBe("directory ~/src/mk");
    expect(sourceLabel({ sourceType: "github", source: "anthropics/claude-plugins-official" })).toBe("github anthropics/claude-plugins-official");
    expect(sourceLabel({ sourceType: null, source: null })).toBe("unknown source");
  });
});
