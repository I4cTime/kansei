// Plugins panel state and actions (CONTRACT.md "Plugins"): the last
// plugins_list report, a plugin to reveal (set by "Show in Plugins" in the MCPs
// panel), and the one write: enabledPlugins in a settings file.
import { atom } from "jotai";
import { plugins, type PluginsReport } from "../../lib/ipc";
import { store } from "../../app/store";
import { setPrefs } from "../../app/prefs";
import { readJsonObject, writeJson } from "../shared/hooks";
import { applyEnabled } from "./model";

/** The last plugins_list result; null until the panel first loads. */
export const reportAtom = atom<PluginsReport | null>(null);
/** A plugin id the panel should expand and scroll to, then clear. */
export const focusAtom = atom<string | null>(null);

/** plugins_list for `project` (the active project's root, or none), kept in reportAtom. */
export async function loadPlugins(project?: string | null): Promise<PluginsReport> {
  const r = await plugins.list(project ?? undefined);
  store.set(reportAtom, r);
  return r;
}

/** Open the Plugins panel on plugin `id`. */
export function showPlugin(id: string) {
  store.set(focusAtom, id);
  setPrefs({ sidebarSection: "plugins", sidebarCollapsed: false });
}

/**
 * Set `enabledPlugins[id]` in the settings file at `path` (null removes the
 * entry), re-reading the file first and keeping every other key. Never
 * installs, updates or removes a plugin. Returns whether the file was written.
 */
export async function setEnabled(path: string, id: string, value: boolean | null): Promise<boolean> {
  const settings = await readJsonObject(path);
  const next = applyEnabled(settings, id, value);
  if (next === settings) return false;
  await writeJson(path, next);
  return true;
}
