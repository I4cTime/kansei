// The skills of one scope: each folder in the skills dir with a SKILL.md.
import { files } from "../../lib/ipc";
import { listDir, parseDoc, type Doc } from "../shared/docs";
import { joinPath } from "../shared/paths";

export type Skill = Doc & { dirName: string };

/** A skill folder whose SKILL.md was not read: refused by the file allowlist (a link that leads out of it), or an error. */
export type HiddenSkill = { dirName: string; refused: boolean };

/**
 * The skills in `dir`, sorted by name. One that cannot be read is named in
 * `hidden` and does not keep the others from loading; only a `dir` that cannot
 * be listed is an error. A folder without a SKILL.md is no skill.
 */
export async function loadSkills(dir: string): Promise<{ list: Skill[]; hidden: HiddenSkill[] }> {
  const list: Skill[] = [];
  const hidden: HiddenSkill[] = [];
  await Promise.all(
    (await listDir(dir))
      .filter((e) => e.isDir)
      .map(async (e) => {
        const path = joinPath(e.path, "SKILL.md");
        try {
          if (!(await files.exists(path))) return;
          const text = await files.readText(path);
          list.push({ ...parseDoc({ path, name: "SKILL.md", modifiedMs: e.modifiedMs }, text), dirName: e.name });
        } catch (err) {
          hidden.push({ dirName: e.name, refused: String(err).includes("path not allowed") });
        }
      }),
  );
  list.sort((a, b) => (a.meta.name || a.dirName).localeCompare(b.meta.name || b.dirName));
  hidden.sort((a, b) => a.dirName.localeCompare(b.dirName));
  return { list, hidden };
}

/** The line that stands for a skill that is not in the list. */
export function hiddenNote(s: HiddenSkill): string {
  return `${s.dirName}: not shown (its file ${s.refused ? "is outside what Kansei reads" : "could not be read"})`;
}
