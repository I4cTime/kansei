// Terminal links (CONTRACT.md "Terminal links"): what a click on a link in a
// terminal does, and the strip that shows a hovered link's real target at the
// bottom left of its pane. The pure parts live in links.ts.
import { atom } from "jotai";
import type { IBufferRange, Terminal } from "@xterm/xterm";
import { openUrl, revealItemInDir } from "@tauri-apps/plugin-opener";
import { files } from "../lib/ipc";
import { overlayAtom } from "../lib/overlay";
import { openEditorIn } from "../panels/shared/EditorSheet";
import { describeLink, fileTarget, linkKind, tildePath, type FileAction, type LinkStripText } from "./links";
import { splitAtom } from "./split";
import { getPaths, store, toastError } from "./store";
import { activeKeyAtom, getTab } from "./tabState";

/** The hovered link: which tab's pane shows the strip and what it says. */
export type LinkHover = {
  key: string;
  uri: string;
  /** The link's on-screen text (OSC 8 links; null for a plain URL, whose text is the target). */
  visible: string | null;
  /** File links: how a plain click opens, null while fs_link_check is in flight. */
  action: FileAction | null;
  strip: LinkStripText;
  /** The link sits in the pane's bottom rows: show the strip at the top so it does not cover it. */
  top: boolean;
};

export const linkHoverAtom = atom<LinkHover | null>(null);

/** What a click did (for the dev driver). */
export type OpenResult = "browser" | "editor" | "manager" | "missing" | "refused" | "busy" | "error";

let home: string | null = null;
let seq = 0;

/** Approximate width of one strip character (11 px monospace) in px. */
const CHAR_PX = 6.6;

/** Room for the target in characters: most of the pane, minus the note. */
function room(paneWidth: number, strip: Omit<LinkStripText, "target">): number {
  const chars = Math.floor((paneWidth * 0.85) / CHAR_PX) - 4;
  const note = strip.note ? strip.note.length + 3 : 0;
  const warn = strip.mismatch ? 28 : 0;
  return Math.max(24, chars - note - warn);
}

function describe(uri: string, visible: string | null, action: FileAction | null, paneWidth: number): LinkStripText {
  const first = describeLink(uri, { home, max: 10_000, action, visible });
  return describeLink(uri, { home, max: room(paneWidth, first), action, visible });
}

/** The text a link range covers on screen (1-based, end inclusive, may span rows). */
export function rangeText(term: Terminal, range: IBufferRange): string {
  const buf = term.buffer.active;
  let out = "";
  for (let y = range.start.y; y <= range.end.y; y++) {
    const line = buf.getLine(y - 1);
    if (!line) continue;
    const from = y === range.start.y ? range.start.x - 1 : 0;
    const to = y === range.end.y ? range.end.x : undefined;
    out += line.translateToString(true, from, to);
  }
  return out;
}

/**
 * A link in tab `key`'s terminal is under the pointer: show its strip. File
 * links ask fs_link_check how they open and fill in the note when it answers.
 */
export function hoverLink(key: string, term: Terminal | null, uri: string, visible: string | null, ev?: MouseEvent) {
  const paneWidth = term?.element?.clientWidth || 600;
  const box = term?.element?.getBoundingClientRect();
  const top = !!(box && ev && box.bottom - ev.clientY < 48);
  const id = ++seq;
  store.set(linkHoverAtom, { key, uri, visible, action: null, strip: describe(uri, visible, null, paneWidth), top });
  const target = linkKind(uri) === "file" ? fileTarget(uri) : null;
  if (!target) return;
  files
    .linkCheck(target.path, getTab(key)?.cwd)
    .then((c): FileAction => (c.mode === "project" ? "viewer" : c.mode ? "editor" : "manager"))
    .catch((): FileAction => "manager")
    .then((action) => {
      const h = store.get(linkHoverAtom);
      if (id !== seq || !h || h.key !== key) return;
      store.set(linkHoverAtom, { ...h, action, strip: describe(uri, visible, action, paneWidth) });
    });
}

/** The pointer left a link in tab `key` (or the tab scrolled or got input). */
export function leaveLink(key: string) {
  if (store.get(linkHoverAtom)?.key === key) clearLinkHover();
}

export function clearLinkHover() {
  seq++;
  if (store.get(linkHoverAtom)) store.set(linkHoverAtom, null);
}

let tracking = false;

/** Hide the strip on tab switches, split changes and when a sheet opens; load home for `~`. */
export function startLinkTracking() {
  if (tracking) return;
  tracking = true;
  getPaths().then(
    (p) => {
      home = p.home;
    },
    () => {},
  );
  store.sub(activeKeyAtom, clearLinkHover);
  store.sub(splitAtom, clearLinkHover);
  store.sub(overlayAtom, () => {
    if (store.get(overlayAtom)) clearLinkHover();
  });
}

type Modifiers = { ctrlKey?: boolean; metaKey?: boolean };

/**
 * Open a link clicked in tab `key`'s terminal. Web and mail links go to the
 * system handler. A file link opens in the editor sheet when fs_link_check
 * allows it (read only for "view" and for a text file of the tab's project),
 * else it is shown in the file manager; Ctrl+click (Cmd on macOS) always shows
 * it in the file manager. Anything else is refused.
 */
export async function openLink(key: string | null, uri: string, ev?: Modifiers): Promise<OpenResult> {
  clearLinkHover();
  let url: URL;
  try {
    url = new URL(uri);
  } catch {
    toastError(uri, "Not a link Kansei can open");
    return "refused";
  }
  if (url.protocol === "http:" || url.protocol === "https:" || url.protocol === "mailto:") {
    try {
      await openUrl(uri);
      return "browser";
    } catch (e) {
      toastError(e, "Could not open the browser");
      return "error";
    }
  }
  if (url.protocol === "file:") return openFileLink(key, uri, !!(ev?.ctrlKey || ev?.metaKey));
  toastError(uri, "Not a link Kansei can open");
  return "refused";
}

const PROJECT_NOTE = "Read-only: Kansei shows the files of a project but does not edit them.";

async function openFileLink(key: string | null, uri: string, reveal: boolean): Promise<OpenResult> {
  const target = fileTarget(uri);
  if (!target) {
    toastError(uri, "Not a link Kansei can open");
    return "refused";
  }
  const cwd = key ? getTab(key)?.cwd : undefined;
  const check = await files.linkCheck(target.path, cwd).catch(() => null);
  if (check && !check.exists) {
    toastError(tildePath(target.path, home), "File not found");
    return "missing";
  }
  const line = target.line ?? undefined;
  if (!reveal && check?.mode === "project" && cwd) {
    // Read before the sheet opens: a file that changed since the check still has the file manager.
    const text = await files.readProject(cwd, target.path).catch(() => null);
    if (text !== null) {
      const opened = openEditorIn(store, { path: target.path, readOnly: true, line, note: PROJECT_NOTE, load: async () => text });
      return opened ? "editor" : "busy";
    }
  } else if (!reveal && check?.mode) {
    const opened = openEditorIn(store, { path: target.path, readOnly: check.mode === "view", line });
    return opened ? "editor" : "busy";
  }
  try {
    await revealItemInDir(target.path);
    return "manager";
  } catch (e) {
    toastError(e, "Could not show the file");
    return "error";
  }
}
