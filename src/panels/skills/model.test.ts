import { beforeEach, describe, expect, it, vi } from "vitest";

// loadSkills against a fake disk: a path maps to its text, or to the error the backend answers with.
const disk = vi.hoisted(() => ({ dirs: [] as string[], files: {} as Record<string, string | { error: string }>, listError: null as string | null }));
vi.mock("../../lib/ipc", () => ({
  files: {
    list: async (dir: string) => {
      if (disk.listError) throw disk.listError;
      return disk.dirs.map((name) => ({ path: `${dir}/${name}`, name, isDir: name !== "notes.md", size: 0, modifiedMs: 1 }));
    },
    exists: async (path: string) => {
      const f = disk.files[path];
      // The allowlist refuses before it looks: exists fails too.
      if (typeof f === "object" && f.error.startsWith("path not allowed")) throw f.error;
      return path === "/p/skills" || f !== undefined;
    },
    readText: async (path: string) => {
      const f = disk.files[path];
      if (typeof f !== "string") throw f.error;
      return f;
    },
  },
}));
const { hiddenNote, loadSkills } = await import("./model");

const skill = (name: string) => `---\nname: ${name}\ndescription: About ${name}\n---\n`;

beforeEach(() => {
  disk.dirs = ["zeta", "linked", "alpha", "locked", "empty", "notes.md"];
  disk.files = {
    "/p/skills/zeta/SKILL.md": skill("a-first"),
    "/p/skills/alpha/SKILL.md": skill("b-second"),
    "/p/skills/linked/SKILL.md": { error: "path not allowed: /p/skills/linked/SKILL.md" },
    "/p/skills/locked/SKILL.md": { error: "cannot read /p/skills/locked/SKILL.md: Permission denied (os error 13)" },
  };
  disk.listError = null;
});

describe("loadSkills", () => {
  it("loads the others when one is refused or unreadable, and names those", async () => {
    const { list, hidden } = await loadSkills("/p/skills");
    expect(list.map((s) => [s.meta.name, s.dirName, s.path])).toEqual([
      ["a-first", "zeta", "/p/skills/zeta/SKILL.md"],
      ["b-second", "alpha", "/p/skills/alpha/SKILL.md"],
    ]);
    expect(hidden.map(hiddenNote)).toEqual([
      "linked: not shown (its file is outside what Kansei reads)",
      "locked: not shown (its file could not be read)",
    ]);
  });

  it("still fails when the folder itself cannot be listed", async () => {
    disk.listError = "cannot list /p/skills: Permission denied (os error 13)";
    await expect(loadSkills("/p/skills")).rejects.toBe(disk.listError);
  });
});
