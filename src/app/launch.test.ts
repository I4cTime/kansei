import { describe, expect, it } from "vitest";
import {
  DEFAULT_FORM,
  LAUNCH_MEMORY_MAX,
  OTHER,
  argsFromForm,
  folderKey,
  formFromArgs,
  generatedWorktreeName,
  isDefaultForm,
  joinArgs,
  launchChips,
  parseExtra,
  recallLaunch,
  rememberLaunch,
  sanitizeLaunchMemory,
  splitArgs,
  worktreeOf,
  type LaunchForm,
} from "./launch";
import { withResume } from "./resume";
import { hookArgs } from "./hooks";

const form = (patch: Partial<LaunchForm>): LaunchForm => ({ ...DEFAULT_FORM, ...patch });
const ok = (r: ReturnType<typeof argsFromForm>) => {
  if ("error" in r) throw new Error(r.error);
  return r.args;
};

describe("splitArgs", () => {
  it("splits on whitespace and keeps quoted spaces", () => {
    expect(splitArgs("")).toEqual({ args: [] });
    expect(splitArgs("  --a  b\t--c\n")).toEqual({ args: ["--a", "b", "--c"] });
    expect(splitArgs(`--append-system-prompt "be brief, please" --x 'a b'`)).toEqual({ args: ["--append-system-prompt", "be brief, please", "--x", "a b"] });
  });

  it("joins adjacent pieces and handles escapes", () => {
    expect(splitArgs(`--x="a b"c`)).toEqual({ args: ["--x=a bc"] });
    expect(splitArgs(`a\\ b`)).toEqual({ args: ["a b"] });
    expect(splitArgs(`"say \\"hi\\" \\\\ \\n"`)).toEqual({ args: [`say "hi" \\ \\n`] });
    expect(splitArgs(`'it'\\''s'`)).toEqual({ args: ["it's"] });
    expect(splitArgs(`'' ""`)).toEqual({ args: ["", ""] });
    expect(splitArgs(`'$HOME' "$HOME"`)).toEqual({ args: ["$HOME", "$HOME"] });
  });

  it("reports an unclosed quote or a trailing backslash", () => {
    expect(splitArgs(`--x 'a`)).toEqual({ error: "Unclosed ' quote" });
    expect(splitArgs(`--x "a`)).toEqual({ error: 'Unclosed " quote' });
    expect(splitArgs(`--x a\\`)).toEqual({ error: "Trailing backslash" });
  });

  it("round-trips through joinArgs", () => {
    const words = ["--add-dir", "/a b/c", "it's", "", "--x=1", "$HOME", 'q"uote', "opus[1m]"];
    const line = joinArgs(words);
    expect(splitArgs(line)).toEqual({ args: words });
    expect(joinArgs(["--add-dir", "/p/q"])).toBe("--add-dir /p/q");
  });
});

describe("parseExtra", () => {
  it("rejects the flags Kansei manages, in every spelling", () => {
    for (const f of ["--resume x", "-r", "--resume=abc", "--continue", "-c", "--fork-session", "--settings /x.json", "--settings={}"]) {
      const r = parseExtra(f);
      expect("error" in r, f).toBe(true);
    }
    expect(parseExtra("--resume")).toMatchObject({ error: expect.stringContaining("--resume is not allowed here") });
    expect(parseExtra("--settings x")).toMatchObject({ error: expect.stringContaining("--settings is not allowed here") });
  });

  it("sends a flag with its own field to that field", () => {
    expect(parseExtra("--model opus")).toEqual({ error: "--model: use the Model field above." });
    expect(parseExtra("--permission-mode=plan")).toEqual({ error: "--permission-mode: use the Permission mode field above." });
    expect(parseExtra("-w x")).toEqual({ error: "-w: use the Worktree field above." });
    expect(parseExtra("--effort high")).toEqual({ error: "--effort: use the Effort field above." });
  });

  it("lets a quoted value that only looks like a flag through", () => {
    expect(parseExtra(`--append-system-prompt "--resume is managed"`)).toEqual({ args: ["--append-system-prompt", "--resume is managed"] });
  });

  it("passes splitter errors on", () => {
    expect(parseExtra(`"a`)).toEqual({ error: 'Unclosed " quote' });
  });
});

describe("argsFromForm", () => {
  it("is empty for the default form", () => {
    expect(ok(argsFromForm(DEFAULT_FORM))).toEqual([]);
  });

  it("adds each flag only when not Default, in a fixed order", () => {
    expect(ok(argsFromForm(form({ model: "opus" })))).toEqual(["--model", "opus"]);
    expect(ok(argsFromForm(form({ permissionMode: "plan" })))).toEqual(["--permission-mode", "plan"]);
    expect(
      ok(argsFromForm(form({ extra: "--add-dir ../lib", effort: "high", worktree: true, worktreeName: "wt-1", permissionMode: "acceptEdits", model: "sonnet[1m]" }))),
    ).toEqual(["--model", "sonnet[1m]", "--permission-mode", "acceptEdits", "--effort", "high", "--worktree", "wt-1", "--add-dir", "../lib"]);
  });

  it("uses the model id for Other and checks it", () => {
    expect(ok(argsFromForm(form({ model: OTHER, modelId: " claude-sonnet-5 " })))).toEqual(["--model", "claude-sonnet-5"]);
    expect(argsFromForm(form({ model: OTHER, modelId: "" }))).toMatchObject({ field: "modelId" });
    expect(argsFromForm(form({ model: OTHER, modelId: "two words" }))).toMatchObject({ field: "modelId" });
    expect(argsFromForm(form({ model: OTHER, modelId: "--resume" }))).toMatchObject({ field: "modelId" });
  });

  it("names the worktree from the field, else the fallback, and checks the name", () => {
    expect(ok(argsFromForm(form({ worktree: true }), "kansei-00ff"))).toEqual(["--worktree", "kansei-00ff"]);
    expect(ok(argsFromForm(form({ worktree: true, worktreeName: " mine " }), "kansei-00ff"))).toEqual(["--worktree", "mine"]);
    expect(argsFromForm(form({ worktree: true }))).toMatchObject({ field: "worktreeName" });
    for (const bad of ["a/b", "#12", ".x", "-x", "a b", "x".repeat(65)]) {
      expect(argsFromForm(form({ worktree: true, worktreeName: bad })), bad).toMatchObject({ field: "worktreeName" });
    }
    // The name is ignored when the box is off.
    expect(ok(argsFromForm(form({ worktree: false, worktreeName: "a/b" })))).toEqual([]);
  });

  it("reports extra-argument errors on the extra field", () => {
    expect(argsFromForm(form({ model: "opus", extra: "--continue" }))).toMatchObject({ field: "extra", error: expect.stringContaining("--continue") });
  });

  it("composes with resume and hook settings at spawn time", () => {
    const args = ok(argsFromForm(form({ model: "haiku", permissionMode: "plan", worktree: true, worktreeName: "wt" })));
    const resumed = withResume(args, "aaaaaaaa-0000-4000-8000-000000000001");
    expect(resumed).toEqual(["--resume", "aaaaaaaa-0000-4000-8000-000000000001", "--model", "haiku", "--permission-mode", "plan", "--worktree", "wt"]);
    const hooked = hookArgs({ command: "claude", args: resumed, settingsPath: "/data/hooks/settings.json", enabled: true });
    expect(hooked.args.slice(0, 4)).toEqual(["--settings", "/data/hooks/settings.json", "--resume", "aaaaaaaa-0000-4000-8000-000000000001"]);
    expect(hooked.hookEvents).toBe(true);
  });
});

describe("formFromArgs", () => {
  it("reads the fields back and keeps the rest as extra", () => {
    const f = form({ model: "opus", permissionMode: "plan", effort: "max", worktree: true, worktreeName: "wt", extra: "--add-dir '/a b'" });
    const args = ok(argsFromForm(f));
    expect(formFromArgs(args)).toEqual(f);
  });

  it("puts a non-alias model in Other and accepts = and -w spellings", () => {
    expect(formFromArgs(["--model=claude-opus-5-5", "-w", "x", "--permission-mode=auto"])).toEqual(
      form({ model: OTHER, modelId: "claude-opus-5-5", worktree: true, worktreeName: "x", permissionMode: "auto" }),
    );
    expect(formFromArgs(["--worktree=y"])).toEqual(form({ worktree: true, worktreeName: "y" }));
    // A bare --worktree (Claude names it) and one followed by a flag.
    expect(formFromArgs(["--worktree"])).toEqual(form({ worktree: true }));
    expect(formFromArgs(["-w", "--model", "haiku"])).toEqual(form({ worktree: true, model: "haiku" }));
  });

  it("leaves unknown modes and levels, and a second --model, in the extra arguments", () => {
    expect(formFromArgs(["--permission-mode", "weird"]).extra).toBe("--permission-mode weird");
    expect(formFromArgs(["--effort", "ultracode"]).extra).toBe("--effort ultracode");
    expect(formFromArgs(["--model", "opus", "--model", "haiku"])).toMatchObject({ model: "opus", extra: "--model haiku" });
  });

  it("keeps everything after -- as extra", () => {
    expect(formFromArgs(["--", "--model", "opus"])).toEqual(form({ extra: "-- --model opus" }));
  });
});

describe("launchChips", () => {
  it("is empty for a plain claude, a resume and the hook settings", () => {
    expect(launchChips([])).toEqual([]);
    expect(launchChips(["--resume", "abc"])).toEqual([]);
    expect(launchChips(["--settings", "/x.json", "--resume=abc", "--continue", "-c", "--fork-session"])).toEqual([]);
  });

  it("names the model, mode, effort and worktree", () => {
    expect(launchChips(["--model", "opus", "--permission-mode", "plan"])).toEqual(["opus", "plan"]);
    expect(launchChips(["--model", "claude-sonnet-5", "--permission-mode", "acceptEdits", "--effort", "xhigh", "--worktree", "wt"])).toEqual([
      "sonnet-5",
      "accept edits",
      "xhigh effort",
      "worktree wt",
    ]);
    expect(launchChips(["--permission-mode", "bypassPermissions"])).toEqual(["bypass"]);
    expect(launchChips(["--dangerously-skip-permissions"])).toEqual(["bypass"]);
    expect(launchChips(["-w"])).toEqual(["worktree"]);
  });

  it("counts --add-dir folders and the other flags", () => {
    expect(launchChips(["--add-dir", "/a", "--add-dir", "/b"])).toEqual(["+2 dirs"]);
    expect(launchChips(["--add-dir", "/a", "/b", "/c"])).toEqual(["+3 dirs"]);
    expect(launchChips(["--add-dir=/a"])).toEqual(["+1 dir"]);
    expect(launchChips(["--model", "haiku", "--verbose", "--chrome"])).toEqual(["haiku", "+2 args"]);
    expect(launchChips(["explain this"])).toEqual(["+1 arg"]);
  });
});

describe("worktreeOf", () => {
  it("returns a valid worktree name from the args", () => {
    expect(worktreeOf(["--model", "opus", "--worktree", "wt"])).toBe("wt");
    expect(worktreeOf(["-w", "x"])).toBe("x");
    expect(worktreeOf(["--worktree"])).toBeNull();
    expect(worktreeOf(["--worktree", "#12"])).toBeNull();
    expect(worktreeOf([])).toBeNull();
  });
});

describe("generatedWorktreeName", () => {
  it("is kansei- and four hex digits", () => {
    expect(generatedWorktreeName(() => 0)).toBe("kansei-0000");
    expect(generatedWorktreeName(() => 0.99999)).toBe("kansei-ffff");
    expect(generatedWorktreeName()).toMatch(/^kansei-[0-9a-f]{4}$/);
  });
});

describe("per-folder memory", () => {
  it("remembers the last form per folder, newest first, without the worktree name", () => {
    let list = rememberLaunch([], "/p/a/", form({ model: "opus" }));
    list = rememberLaunch(list, "/p/b", form({ permissionMode: "plan", worktree: true, worktreeName: "wt" }));
    expect(list.map((e) => e.folder)).toEqual(["/p/b", "/p/a"]);
    expect(list[0].form).toEqual(form({ permissionMode: "plan", worktree: true }));
    list = rememberLaunch(list, "/p/a", form({ model: "haiku" }));
    expect(list.map((e) => e.folder)).toEqual(["/p/a", "/p/b"]);
    expect(recallLaunch(list, "/p/a/")).toEqual(form({ model: "haiku" }));
    expect(recallLaunch(list, "/p/c")).toEqual(DEFAULT_FORM);
  });

  it("forgets a folder started with all defaults", () => {
    const list = rememberLaunch([], "/p/a", form({ model: "opus" }));
    expect(rememberLaunch(list, "/p/a", DEFAULT_FORM)).toEqual([]);
    expect(rememberLaunch([], "/p/a", form({ worktreeName: "only-a-name" }))).toEqual([]);
  });

  it("drops the oldest folder past the limit", () => {
    let list: ReturnType<typeof rememberLaunch> = [];
    for (let i = 0; i <= LAUNCH_MEMORY_MAX; i++) list = rememberLaunch(list, `/p/${i}`, form({ model: "opus" }));
    expect(list).toHaveLength(LAUNCH_MEMORY_MAX);
    expect(list[0].folder).toBe(`/p/${LAUNCH_MEMORY_MAX}`);
    expect(list.some((e) => e.folder === "/p/0")).toBe(false);
  });

  it("returns a copy, so editing the sheet never changes the memory", () => {
    const list = rememberLaunch([], "/p/a", form({ model: "opus" }));
    const f = recallLaunch(list, "/p/a");
    f.model = "haiku";
    expect(list[0].form.model).toBe("opus");
  });

  it("sanitizes what prefs.json holds", () => {
    expect(sanitizeLaunchMemory(null)).toEqual([]);
    expect(sanitizeLaunchMemory("x")).toEqual([]);
    const raw = [
      { folder: "/p/a/", form: { model: "opus", permissionMode: "nope", effort: "max", worktreeName: "kept?", extra: "--verbose" } },
      { folder: "/p/a", form: { model: "haiku" } },
      { folder: "relative", form: { model: "opus" } },
      { folder: "/p/b", form: { model: "other", modelId: "" } },
      { folder: "/p/c", form: { model: "other", modelId: " claude-x " } },
      { folder: "/p/d", form: { model: "gpt" } },
      7,
      { folder: 3 },
    ];
    expect(sanitizeLaunchMemory(raw)).toEqual([
      { folder: "/p/a", form: form({ model: "opus", effort: "max", extra: "--verbose" }) },
      { folder: "/p/c", form: form({ model: OTHER, modelId: "claude-x" }) },
    ]);
    const many = Array.from({ length: LAUNCH_MEMORY_MAX + 5 }, (_, i) => ({ folder: `/p/${i}`, form: { model: "opus" } }));
    expect(sanitizeLaunchMemory(many)).toHaveLength(LAUNCH_MEMORY_MAX);
  });

  it("isDefaultForm and folderKey", () => {
    expect(isDefaultForm(DEFAULT_FORM)).toBe(true);
    expect(isDefaultForm(form({ extra: "   " }))).toBe(true);
    expect(isDefaultForm(form({ extra: "--verbose" }))).toBe(false);
    expect(folderKey("/a/b//")).toBe("/a/b");
    expect(folderKey("/")).toBe("/");
  });
});
