// File side of the permissions editor (CONTRACT.md "Permissions editor"):
// which settings file each scope means, loading every scope for the Effective
// view, and saving one file through the existing fs commands. The rules
// themselves live in the pure ./permissions model.
import { getPaths, readJsonObject, writeJson } from "../shared/hooks";
import { joinPath } from "../shared/paths";
import { applyPermissions, readPermissions, type FileScope, type PermDraft, type Source } from "./permissions";

/** The settings file a scope edits. Project scopes need the project root. */
export async function fileFor(scope: FileScope, root: string | null): Promise<string> {
  if (scope === "user") return (await getPaths()).settings;
  if (!root) throw new Error("project scope needs a project");
  return joinPath(root, ".claude", scope === "local" ? "settings.local.json" : "settings.json");
}

/** The managed slice of `permissions` as text, to tell whether the file changed under us. */
export const managedSnapshot = (settings: Record<string, unknown>): string => {
  const p = settings.permissions;
  if (!p || typeof p !== "object" || Array.isArray(p)) return JSON.stringify(p ?? null);
  const o = p as Record<string, unknown>;
  return JSON.stringify([o.allow ?? null, o.ask ?? null, o.deny ?? null, o.defaultMode ?? null]);
};

export type Loaded = { path: string; draft: PermDraft; snapshot: string };

/** Read one file's editable permissions. A missing file reads as empty. Throws on a shape it cannot edit. */
export async function loadFile(scope: FileScope, root: string | null): Promise<Loaded> {
  const path = await fileFor(scope, root);
  const settings = await readJsonObject(path);
  return { path, draft: readPermissions(settings), snapshot: managedSnapshot(settings) };
}

/**
 * Write `draft` into the file, keeping every other key. Returns "conflict"
 * (and writes nothing) when the managed keys changed on disk since `snapshot`,
 * unless `force`.
 */
export async function saveFile(path: string, draft: PermDraft, snapshot: string, force = false): Promise<"saved" | "conflict"> {
  const fresh = await readJsonObject(path);
  if (!force && managedSnapshot(fresh) !== snapshot) return "conflict";
  // A missing file reads as {}, so a first save creates it with just the permissions.
  await writeJson(path, applyPermissions(fresh, draft));
  return "saved";
}

export type LoadedSources = { sources: Source[]; errors: { scope: FileScope; path: string; error: string }[] };

/** Every scope that applies to `root` (user only without a project), for the Effective view. */
export async function loadSources(root: string | null): Promise<LoadedSources> {
  const scopes: FileScope[] = root ? ["local", "project", "user"] : ["user"];
  const out: LoadedSources = { sources: [], errors: [] };
  for (const scope of scopes) {
    const path = await fileFor(scope, root);
    try {
      const settings = await readJsonObject(path);
      out.sources.push({ scope, path, draft: readPermissions(settings) });
    } catch (e) {
      out.errors.push({ scope, path, error: e instanceof Error ? e.message : String(e) });
    }
  }
  return out;
}
