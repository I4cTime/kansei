import { describe, expect, it } from "vitest";
import { parseTabEntry, resumeCandidate, sessionIdOf, sessionUpdates, spawnArgs, tabEntry, uniqueCanvases, withResume } from "./resume";

const A = "aaaaaaaa-0000-4000-8000-000000000001";
const B = "bbbbbbbb-0000-4000-8000-000000000002";

describe("sessionIdOf", () => {
  it("accepts 8-4-4-4-12 hex only", () => {
    expect(sessionIdOf(A)).toBe(A);
    expect(sessionIdOf(A.toUpperCase())).toBe(A.toUpperCase());
    expect(sessionIdOf("agent-1234")).toBeNull();
    expect(sessionIdOf(`${A} --dangerously-skip-permissions`)).toBeNull();
    expect(sessionIdOf("aaaaaaaa-0000-4000-8000-00000000000g")).toBeNull();
    expect(sessionIdOf(42)).toBeNull();
    expect(sessionIdOf(null)).toBeNull();
  });
});

describe("parseTabEntry / tabEntry", () => {
  it("reads entries written before sessionId existed", () => {
    expect(parseTabEntry({ title: "kansei", cwd: "/w", command: "claude", args: [] })).toEqual({
      title: "kansei",
      cwd: "/w",
      command: "claude",
      args: [],
    });
  });

  it("keeps a valid sessionId and drops a malformed one", () => {
    expect(parseTabEntry({ title: "", cwd: "/w", command: "claude", args: [], sessionId: A })?.sessionId).toBe(A);
    const bad = parseTabEntry({ title: "", cwd: "/w", command: "claude", args: [], sessionId: "../etc" });
    expect(bad).not.toBeNull();
    expect(bad && "sessionId" in bad).toBe(false);
    const nul = parseTabEntry({ title: "", cwd: "/w", command: "claude", args: [], sessionId: null });
    expect(nul && "sessionId" in nul).toBe(false);
  });

  it("defaults title and args and refuses entries without cwd or command", () => {
    expect(parseTabEntry({ cwd: "/w", command: "/bin/bash", args: ["-l", 3] })).toEqual({ title: "", cwd: "/w", command: "/bin/bash", args: ["-l"] });
    expect(parseTabEntry({ cwd: "/w" })).toBeNull();
    expect(parseTabEntry({ command: "claude" })).toBeNull();
    expect(parseTabEntry(null)).toBeNull();
    expect(parseTabEntry("x")).toBeNull();
  });

  it("writes sessionId only when the tab has one, and round-trips", () => {
    const base = { title: "t", cwd: "/w", command: "claude", args: ["--add-dir", "/x"] };
    expect(tabEntry({ ...base, sessionId: null })).toEqual(base);
    expect("sessionId" in tabEntry({ ...base, sessionId: null })).toBe(false);
    const withId = tabEntry({ ...base, sessionId: A });
    expect(withId).toEqual({ ...base, sessionId: A });
    expect(parseTabEntry(JSON.parse(JSON.stringify(withId)))).toEqual(withId);
  });
});

describe("tabs.json canvas fields", () => {
  const base = { title: "t", cwd: "/w", command: "claude", args: [] };

  it("round-trips the canvas id and the open pane", () => {
    const open = tabEntry({ ...base, sessionId: null, canvas: "c-1", canvasOpen: true });
    expect(open).toEqual({ ...base, canvas: "c-1", canvasOpen: true });
    expect(parseTabEntry(JSON.parse(JSON.stringify(open)))).toEqual(open);
    const closed = tabEntry({ ...base, sessionId: A, canvas: "c-1", canvasOpen: false });
    expect(closed).toEqual({ ...base, sessionId: A, canvas: "c-1" });
    expect(parseTabEntry(JSON.parse(JSON.stringify(closed)))).toEqual(closed);
  });

  it("leaves the id out for an old or malformed entry, so the restore makes a new one", () => {
    expect(parseTabEntry(base)).toEqual(base);
    for (const canvas of ["../etc", "a/b", "", 7, null]) expect(parseTabEntry({ ...base, canvas, canvasOpen: "yes" })).toEqual(base);
  });
});

describe("uniqueCanvases", () => {
  it("keeps an id on its first tab only and the rest of a repeated entry", () => {
    const e = (title: string, canvas?: string) => ({ title, cwd: "/w", command: "claude", args: [], ...(canvas ? { canvas } : {}) });
    expect(uniqueCanvases([e("a", "c1"), e("b", "c1"), e("c", "c2"), e("d"), e("f", "c1")])).toEqual([e("a", "c1"), e("b"), e("c", "c2"), e("d"), e("f")]);
  });
});

describe("withResume", () => {
  it("puts --resume <id> first on plain args", () => {
    expect(withResume([], A)).toEqual(["--resume", A]);
    expect(withResume(["--add-dir", "/x"], A)).toEqual(["--resume", A, "--add-dir", "/x"]);
  });

  it("replaces an existing --resume <old> instead of adding a second flag", () => {
    expect(withResume(["--resume", B], A)).toEqual(["--resume", A]);
    expect(withResume(["--add-dir", "/x", "--resume", B, "--verbose"], A)).toEqual(["--resume", A, "--add-dir", "/x", "--verbose"]);
    expect(withResume(["-r", B], A)).toEqual(["--resume", A]);
    expect(withResume([`--resume=${B}`], A)).toEqual(["--resume", A]);
  });

  it("removes a bare --resume / -r without eating the next flag", () => {
    expect(withResume(["--resume", "--verbose"], A)).toEqual(["--resume", A, "--verbose"]);
    expect(withResume(["-r"], A)).toEqual(["--resume", A]);
  });

  it("drops --continue, -c and --fork-session", () => {
    expect(withResume(["-c", "--add-dir", "/x"], A)).toEqual(["--resume", A, "--add-dir", "/x"]);
    expect(withResume(["--continue"], A)).toEqual(["--resume", A]);
    expect(withResume(["--resume", B, "--fork-session"], A)).toEqual(["--resume", A]);
  });

  it("does not change the given array", () => {
    const args = ["--resume", B];
    withResume(args, A);
    expect(args).toEqual(["--resume", B]);
  });
});

describe("resumeCandidate / spawnArgs", () => {
  it("only for a Claude tab with a remembered session and the pref on", () => {
    expect(resumeCandidate({ command: "claude", resumeSession: A }, true)).toBe(A);
    expect(resumeCandidate({ command: "claude", resumeSession: A }, false)).toBeNull();
    expect(resumeCandidate({ command: "claude", resumeSession: null }, true)).toBeNull();
    expect(resumeCandidate({ command: "/bin/bash", resumeSession: A }, true)).toBeNull();
    expect(resumeCandidate({ command: "/home/me/.local/bin/claude", resumeSession: A }, true)).toBeNull();
  });

  it("merges the flag only when the transcript is resumable", () => {
    expect(spawnArgs(["--add-dir", "/x"], A, true)).toEqual(["--resume", A, "--add-dir", "/x"]);
    expect(spawnArgs(["--add-dir", "/x"], A, false)).toEqual(["--add-dir", "/x"]);
    // Opened from Sessions, new transcript missing: the saved args as they are.
    expect(spawnArgs(["--resume", B], A, false)).toEqual(["--resume", B]);
    expect(spawnArgs(["--resume", B], null, true)).toEqual(["--resume", B]);
  });
});

describe("sessionUpdates", () => {
  const tabs = [
    { key: "k1", pid: 10, sessionId: null },
    { key: "k2", pid: 20, sessionId: A },
    { key: "k3", pid: null, sessionId: B },
    { key: "k4", pid: 40, sessionId: B },
  ];

  it("reports tabs whose pid has a new session id; the newest wins", () => {
    const list = [
      { pid: 10, sessionId: A },
      { pid: 20, sessionId: B }, // after /clear
      { pid: 40, sessionId: B }, // unchanged
      { pid: 99, sessionId: A }, // no tab
    ];
    expect(sessionUpdates(tabs, list)).toEqual([
      ["k1", A],
      ["k2", B],
    ]);
  });

  it("keeps the remembered id when the pid is gone or reports a malformed id", () => {
    expect(sessionUpdates(tabs, [])).toEqual([]);
    expect(sessionUpdates(tabs, [{ pid: 20, sessionId: "not-a-session" }])).toEqual([]);
  });
});
