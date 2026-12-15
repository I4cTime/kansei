import { describe, expect, it } from "vitest";
import {
  addRule,
  applyPermissions,
  covers,
  crossListDuplicates,
  effectiveMode,
  emptyDraft,
  filterEffective,
  inListDuplicates,
  mergeEffective,
  moveRule,
  parseRule,
  readPermissions,
  removeRule,
  sameDraft,
  validateRule,
  type PermDraft,
  type Source,
} from "./permissions";

const d = (p: Partial<PermDraft>): PermDraft => ({ ...emptyDraft(), ...p });
const errs = (r: string, list: "allow" | "ask" | "deny" = "allow", scope: "user" | "project" | "local" = "project") => validateRule(r, list, scope).errors;
const warns = (r: string, list: "allow" | "ask" | "deny" = "allow", scope: "user" | "project" | "local" = "project") => validateRule(r, list, scope).warnings;

describe("parseRule", () => {
  it("splits tool and specifier", () => {
    expect(parseRule("Bash")).toEqual({ tool: "Bash", specifier: null });
    expect(parseRule("Bash(npm run *)")).toEqual({ tool: "Bash", specifier: "npm run *" });
    expect(parseRule("  Read(./.env)  ")).toEqual({ tool: "Read", specifier: "./.env" });
  });
  it("keeps parentheses inside the specifier literal", () => {
    expect(parseRule("Bash(echo (a))")).toEqual({ tool: "Bash", specifier: "echo (a)" });
  });
  it("refuses text after the closing parenthesis and other malformed rules", () => {
    expect(parseRule("Bash(ls) x")).toBeNull();
    expect(parseRule("Bash(ls")).toBeNull();
    expect(parseRule("(ls)")).toBeNull();
    expect(parseRule("Stop Task")).toBeNull();
    expect(parseRule("")).toBeNull();
  });
});

describe("validateRule", () => {
  it("accepts the documented forms", () => {
    for (const r of [
      "Bash",
      "Bash(*)",
      "Bash(npm run build)",
      "Bash(npm run *)",
      "Bash(ls:*)",
      "Read(./.env)",
      "Read(~/Documents/*.pdf)",
      "Edit(/src/**/*.ts)",
      "Read(//tmp/x/**)",
      "WebFetch(domain:example.com)",
      "WebFetch(domain:*.example.com)",
      "mcp__puppeteer",
      "mcp__puppeteer__*",
      "mcp__puppeteer__puppeteer_navigate",
      "mcp__github__get_*",
      "mcp__plugin_my-plugin_database-tools__*",
      "PowerShell(Get-ChildItem *)",
      "Cd(~/code/**)",
    ]) {
      expect(validateRule(r, "allow", "project"), r).toEqual({ errors: [], warnings: [] });
    }
    for (const r of ["Agent(Explore)", "Agent(model:opus)", "Bash(run_in_background:true)", "mcp__*", "*", "Skill(skill:deploy)"]) {
      expect(validateRule(r, "deny", "project"), r).toEqual({ errors: [], warnings: [] });
    }
  });

  it("refuses empty and malformed rules", () => {
    expect(errs("   ")).toEqual(["Empty rule"]);
    expect(errs("Bash(ls) x")[0]).toMatch(/must end at the closing/);
    expect(errs("Stop Task")[0]).toMatch(/canonical name/);
    expect(errs("Bash()")[0]).toMatch(/Empty specifier/);
    expect(errs("Bash ()")[0]).toMatch(/canonical name/);
  });

  it("refuses bad tool name characters, with a hint for dotted MCP names", () => {
    expect(errs("mcp__my.server__x")[0]).toMatch(/becomes _/);
    expect(errs("Bash$")[0]).toMatch(/letters, digits/);
  });

  it("refuses mcp__ rules with parentheses", () => {
    expect(errs("mcp__github__create_issue(repo:x)", "deny")[0]).toMatch(/skips mcp__ rules with parentheses/);
  });

  it("refuses unanchored tool-name globs in allow, accepts them in ask and deny", () => {
    for (const r of ["*", "B*", "mcp__*", "mcp__*__x"]) expect(errs(r, "allow").length, r).toBe(1);
    for (const r of ["*", "B*", "mcp__*"]) {
      expect(errs(r, "deny"), r).toEqual([]);
      expect(errs(r, "ask"), r).toEqual([]);
    }
  });

  it("refuses parameter rules on the primary content field", () => {
    expect(errs("Bash(command:rm *)", "deny")[0]).toMatch(/ignores Bash\(command:/);
    expect(errs("Read(file_path:/x)", "deny")[0]).toMatch(/ignores Read\(file_path:/);
    expect(errs("Grep( path : x)", "ask")[0]).toMatch(/ignores Grep\(path:/);
    expect(errs("WebFetch(url:https://x)", "deny")[0]).toMatch(/WebFetch\(domain:host\)/);
  });

  it("warns about parameter rules in allow", () => {
    expect(warns("Agent(model:opus)", "allow")[0]).toMatch(/only in ask and deny/);
    expect(warns("Agent(model:opus)", "deny")).toEqual([]);
  });

  it("warns about :* in the middle and a * before the rest of a command in allow", () => {
    expect(warns("Bash(git:* push)", "deny")[0]).toMatch(/colon is a literal/);
    expect(warns("Bash(git * main)", "allow")[0]).toMatch(/after the subcommand/);
    expect(warns("Bash(git * main)", "deny")).toEqual([]);
    expect(warns("Bash(git log *)", "allow")).toEqual([]);
    expect(warns("Bash(ls*)", "allow")).toEqual([]);
  });

  it("warns about WebFetch without domain:", () => {
    expect(warns("WebFetch(example.com)")[0]).toMatch(/domain:host/);
  });

  it("warns about path rules Claude Code never matches", () => {
    expect(warns("Write(docs/**)", "deny")[0]).toMatch(/Edit\(docs\/\*\*\)/);
    expect(warns("Grep(docs/**)", "deny")[0]).toMatch(/Read\(docs\/\*\*\)/);
    expect(warns("Write(*)", "deny")).toEqual([]);
  });

  it("warns that a single leading slash in user settings anchors at ~/.claude", () => {
    expect(warns("Read(/secrets/**)", "deny", "user")[0]).toMatch(/~\/\.claude\/path/);
    expect(warns("Read(/secrets/**)", "deny", "project")).toEqual([]);
    expect(warns("Read(//secrets/**)", "deny", "user")).toEqual([]);
  });

  it("warns about unknown tool names, not about MCP or glob names", () => {
    expect(warns("Bsh(ls)", "deny")[0]).toMatch(/not a Claude Code tool name/);
    expect(warns("mcp__x__y", "deny")).toEqual([]);
    expect(warns("Ba*", "deny")).toEqual([]);
  });
});

describe("readPermissions", () => {
  it("reads the managed keys and ignores the rest", () => {
    const s = { permissions: { allow: ["Bash(ls *)"], deny: ["Read(./.env)"], defaultMode: "plan", additionalDirectories: ["/x"] } };
    expect(readPermissions(s)).toEqual({ allow: ["Bash(ls *)"], ask: [], deny: ["Read(./.env)"], defaultMode: "plan" });
  });
  it("treats a missing block as empty", () => {
    expect(readPermissions({})).toEqual(emptyDraft());
  });
  it("throws on shapes it cannot edit", () => {
    expect(() => readPermissions({ permissions: [] })).toThrow(/not an object/);
    expect(() => readPermissions({ permissions: { allow: "Bash" } })).toThrow(/permissions.allow is not a list/);
    expect(() => readPermissions({ permissions: { ask: ["ok", 3] } })).toThrow(/permissions.ask\[1\]/);
    expect(() => readPermissions({ permissions: { defaultMode: 1 } })).toThrow(/defaultMode/);
  });
});

describe("applyPermissions", () => {
  it("keeps other keys, their order and additionalDirectories", () => {
    const s = {
      model: "opus",
      permissions: { additionalDirectories: ["/a"], allow: ["Bash(ls *)"], disableBypassPermissionsMode: "disable", deny: ["X"] },
      theme: "dark",
    };
    const out = applyPermissions(s, d({ allow: ["Bash(ls *)", "Read"], deny: ["X"], defaultMode: "acceptEdits" }));
    expect(Object.keys(out)).toEqual(["model", "permissions", "theme"]);
    const p = out.permissions as Record<string, unknown>;
    expect(Object.keys(p)).toEqual(["additionalDirectories", "allow", "disableBypassPermissionsMode", "deny", "defaultMode"]);
    expect(p.additionalDirectories).toEqual(["/a"]);
    expect(p.allow).toEqual(["Bash(ls *)", "Read"]);
    expect(p.defaultMode).toBe("acceptEdits");
    expect(s.permissions.allow).toEqual(["Bash(ls *)"]); // input untouched
  });

  it("keeps an emptied list that existed as [], drops keys that never existed", () => {
    const out = applyPermissions({ permissions: { allow: ["A"], ask: [] } }, d({}));
    expect(out.permissions).toEqual({ allow: [], ask: [] });
  });

  it("removes defaultMode when cleared", () => {
    const out = applyPermissions({ permissions: { defaultMode: "plan", allow: ["Read"] } }, d({ allow: ["Read"] }));
    expect(out.permissions).toEqual({ allow: ["Read"] });
  });

  it("adds permissions at the end of a file that had none, and nothing when the draft is empty", () => {
    expect(applyPermissions({ model: "x" }, d({ ask: ["Bash(rm *)"] }))).toEqual({ model: "x", permissions: { ask: ["Bash(rm *)"] } });
    expect(applyPermissions({ model: "x" }, d({}))).toEqual({ model: "x" });
    expect(applyPermissions({}, d({}))).toEqual({});
  });

  it("round-trips unchanged", () => {
    const s = { a: 1, permissions: { allow: ["Read"], ask: [], deny: ["Bash(rm *)"], defaultMode: "default", additionalDirectories: [] }, z: 2 };
    expect(JSON.stringify(applyPermissions(s, readPermissions(s)))).toBe(JSON.stringify(s));
  });
});

describe("editing", () => {
  it("adds trimmed, validated rules and refuses duplicates in the same list", () => {
    const r1 = addRule(emptyDraft(), "allow", "  Bash(ls *) ", "user");
    expect(r1.ok).toBe(true);
    if (!r1.ok) return;
    expect(r1.draft.allow).toEqual(["Bash(ls *)"]);
    const r2 = addRule(r1.draft, "allow", "Bash(ls *)", "user");
    expect(r2).toEqual({ ok: false, error: "Bash(ls *) is already in allow" });
    const r3 = addRule(r1.draft, "deny", "Bash(ls *)", "user");
    expect(r3.ok).toBe(true);
    expect(addRule(emptyDraft(), "allow", "Bash(ls) x", "user").ok).toBe(false);
  });

  it("returns warnings with an accepted rule", () => {
    const r = addRule(emptyDraft(), "allow", "Bash(git * main)", "user");
    expect(r.ok && r.warnings.length).toBe(1);
  });

  it("removes and moves rules", () => {
    const x = d({ allow: ["A", "B"], deny: ["B"] });
    expect(removeRule(x, "allow", "A").allow).toEqual(["B"]);
    expect(moveRule(x, "allow", "ask", "A")).toEqual(d({ allow: ["B"], ask: ["A"], deny: ["B"] }));
    // Target already has it: the source copy goes, no duplicate appears.
    expect(moveRule(x, "allow", "deny", "B")).toEqual(d({ allow: ["A"], deny: ["B"] }));
    expect(moveRule(x, "allow", "allow", "A")).toBe(x);
    expect(moveRule(x, "ask", "deny", "A")).toBe(x);
  });

  it("flags rules in several lists with the winner (deny, then ask, then allow)", () => {
    const m = crossListDuplicates(d({ allow: ["A", "B", "C"], ask: ["A", "C"], deny: ["C"] }));
    expect(m.get("A")).toEqual({ lists: ["ask", "allow"], winner: "ask" });
    expect(m.get("C")).toEqual({ lists: ["deny", "ask", "allow"], winner: "deny" });
    expect(m.has("B")).toBe(false);
  });

  it("finds duplicates inside one list", () => {
    expect([...inListDuplicates(["A", "B", "A"])]).toEqual(["A"]);
  });

  it("compares drafts", () => {
    expect(sameDraft(d({ allow: ["A"] }), d({ allow: ["A"] }))).toBe(true);
    expect(sameDraft(d({ allow: ["A", "B"] }), d({ allow: ["B", "A"] }))).toBe(false);
    expect(sameDraft(d({ defaultMode: "plan" }), d({}))).toBe(false);
  });
});

describe("covers", () => {
  it("decides the cases readable from the text", () => {
    expect(covers("Bash(ls *)", "Bash(ls *)")).toBe(true);
    expect(covers("Bash", "Bash(git push *)")).toBe(true);
    expect(covers("Bash(*)", "Bash(git push *)")).toBe(true);
    expect(covers("mcp__*", "mcp__github__get_issue")).toBe(true);
    expect(covers("*", "Read(./x)")).toBe(true);
    expect(covers("mcp__github", "mcp__github__get_issue")).toBe(true);
    expect(covers("mcp__github__*", "mcp__github__get_issue")).toBe(true);
    expect(covers("Bash(git *)", "Bash(git push *)")).toBe(false); // pattern overlap is not decided
    expect(covers("Read", "Edit(./x)")).toBe(false);
    expect(covers("mcp__git", "mcp__github__x")).toBe(false);
  });
});

describe("effective view", () => {
  const sources: Source[] = [
    { scope: "user", path: "/h/.claude/settings.json", draft: d({ allow: ["Bash(git push *)", "Read"], deny: ["Read(./.env)"], defaultMode: "auto" }) },
    { scope: "project", path: "/p/.claude/settings.json", draft: d({ allow: ["Bash(npm run *)"], ask: ["Bash(git push *)"], defaultMode: "bypassPermissions" }) },
    { scope: "local", path: "/p/.claude/settings.local.json", draft: d({ allow: ["Bash(ls *)"], deny: ["Bash"] }) },
  ];

  it("orders deny, ask, allow, and within each list local, project, user", () => {
    const e = mergeEffective(sources);
    expect(e.map((r) => `${r.list}:${r.scope}:${r.rule}`)).toEqual([
      "deny:local:Bash",
      "deny:user:Read(./.env)",
      "ask:project:Bash(git push *)",
      "allow:local:Bash(ls *)",
      "allow:project:Bash(npm run *)",
      "allow:user:Bash(git push *)",
      "allow:user:Read",
    ]);
  });

  it("marks rules an earlier list always beats, and project allow rules that wait for trust", () => {
    const e = mergeEffective(sources);
    const by = (rule: string, list: string) => e.find((r) => r.rule === rule && r.list === list)!;
    expect(by("Bash(git push *)", "ask").shadowedBy).toEqual({ rule: "Bash", list: "deny", scope: "local" });
    expect(by("Bash(git push *)", "allow").shadowedBy?.list).toBe("deny");
    expect(by("Read", "allow").shadowedBy).toBeUndefined();
    expect(by("Read(./.env)", "deny").shadowedBy).toBeUndefined();
    expect(by("Bash(npm run *)", "allow").needsTrust).toBe(true);
    expect(by("Bash(ls *)", "allow").needsTrust).toBeUndefined();
  });

  it("does not shadow by a rule in the same list", () => {
    const e = mergeEffective([
      { scope: "user", path: "u", draft: d({ allow: ["Bash"] }) },
      { scope: "local", path: "l", draft: d({ allow: ["Bash(ls *)"] }) },
    ]);
    expect(e.every((r) => !r.shadowedBy)).toBe(true);
  });

  it("picks defaultMode from the highest file, skipping auto and bypassPermissions outside user", () => {
    expect(effectiveMode(sources)).toEqual({ mode: "auto", scope: "user", ignored: [{ scope: "project", mode: "bypassPermissions" }] });
    expect(effectiveMode([{ scope: "local", path: "l", draft: d({ defaultMode: "plan" }) }, ...sources])).toEqual({ mode: "plan", scope: "local", ignored: [] });
    expect(effectiveMode([])).toEqual({ mode: "default", scope: null, ignored: [] });
  });

  it("filters by rule text, list name or scope label", () => {
    const e = mergeEffective(sources);
    expect(filterEffective(e, "GIT PUSH").length).toBe(2);
    expect(filterEffective(e, "deny").map((r) => r.rule)).toEqual(["Bash", "Read(./.env)"]);
    expect(filterEffective(e, "local").length).toBe(2);
    expect(filterEffective(e, "  ").length).toBe(e.length);
  });
});
