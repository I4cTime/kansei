// Terminal links (CONTRACT.md "Terminal links"): what a click on a link in a
// terminal does, and the strip that shows a hovered link's real target at the
// bottom left of its pane. The pure parts live in links.ts.
import { atom } from "jotai";
import type { IBufferRange, Terminal } from "@xterm/xterm";
import { openUrl, revealItemInDir } from "@tauri-apps/plugin-opener";
import { files } from "../lib/ipc";
import { overlayAtom } from "../lib/overlay";
import { openEditorIn } from "../panels/shared/EditorSheet";
import { printable } from "../panels/shared/paths";
import { describeLink, fileTarget, hasLongLine, linkKind, tildePath, type FileAction, type LinkStripText } from "./links";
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

/** How long a file link is under the pointer before the backend is asked about it. */
const CHECK_DELAY_MS = 150;

/** The pane width of the last hover, to describe its link again. */
let hoverWidth = 600;
/** The pending look at the hovered link, and the link that started it. */
let timer: ReturnType<typeof setTimeout> | null = null;
let timerFor = "";
/** One fs_link_check at a time: it may read the whole file. */
let checking = false;
/** The last answer, kept while its link stays hovered so a redraw does not go back to "checking". */
let known: { id: string; action: FileAction } | null = null;

const linkId = (h: { key: string; uri: string }) => `${h.key}\n${h.uri}`;

/**
 * A link in tab `key`'s terminal is under the pointer: show its strip. File
 * links ask fs_link_check how they open and fill in the note when it answers.
 * xterm leaves and enters the link under a resting pointer again each time its
 * row is drawn, so the question is put off and never asked twice at once.
 */
export function hoverLink(key: string, term: Terminal | null, uri: string, visible: string | null, ev?: MouseEvent) {
  hoverWidth = term?.element?.clientWidth || 600;
  const box = term?.element?.getBoundingClientRect();
  const top = !!(box && ev && box.bottom - ev.clientY < 48);
  const id = linkId({ key, uri });
  if (known?.id !== id) known = null;
  const action = known?.action ?? null;
  store.set(linkHoverAtom, { key, uri, visible, action, strip: describe(uri, visible, action, hoverWidth), top });
  lookLater(id);
}

/** Look at the hovered link after the delay. The same link does not start it again, or steady output would put it off for ever. */
function lookLater(id: string) {
  if (timer && timerFor === id) return;
  if (timer) clearTimeout(timer);
  timerFor = id;
  timer = setTimeout(() => {
    timer = null;
    if (!store.get(linkHoverAtom)) known = null;
    checkHovered();
  }, CHECK_DELAY_MS);
}

/** Ask how the hovered link opens, unless a check runs: the end of that one looks again. */
function checkHovered() {
  const asked = store.get(linkHoverAtom);
  const target = asked && linkKind(asked.uri) === "file" ? fileTarget(asked.uri) : null;
  if (checking || !asked || !target) return;
  checking = true;
  const id = linkId(asked);
  files
    .linkCheck(target.path, getTab(asked.key)?.cwd)
    .then((c): FileAction => (c.mode === "project" ? "viewer" : c.mode ? "editor" : "manager"))
    .catch((): FileAction => "manager")
    .then((action) => {
      checking = false;
      const h = store.get(linkHoverAtom);
      if (h && linkId(h) === id) {
        known = { id, action };
        store.set(linkHoverAtom, { ...h, action, strip: describe(h.uri, h.visible, action, hoverWidth) });
      } else if (!timer) checkHovered();
    });
}

/** The pointer left a link in tab `key` (or the tab scrolled or got input). */
export function leaveLink(key: string) {
  if (store.get(linkHoverAtom)?.key === key) clearLinkHover();
}

export function clearLinkHover() {
  const h = store.get(linkHoverAtom);
  if (!h) return;
  store.set(linkHoverAtom, null);
  lookLater(linkId(h));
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
    toastError(printable(tildePath(target.path, home)), "File not found");
    return "missing";
  }
  const line = target.line ?? undefined;
  if (!reveal && check?.mode === "project" && cwd) {
    // Read before the sheet opens: a file that changed since the check still has the file manager.
    const text = await files.readProject(cwd, target.path).catch(() => null);
    if (text !== null) {
      const opened = openEditorIn(store, {
        path: target.path,
        readOnly: true,
        line,
        note: PROJECT_NOTE,
        load: async () => text,
        // One line of 2 MiB would wrap into tens of thousands of rows.
        wrap: hasLongLine(text) ? false : undefined,
      });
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
