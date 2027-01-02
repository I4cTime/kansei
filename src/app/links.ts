// Terminal links: pure helpers for the link target strip and file links
// (CONTRACT.md "Terminal links"). No DOM, no IPC; tested in links.test.ts.
import { printable } from "../panels/shared/paths";

/** A `file://` link resolved to a local path, with the line it asks for. */
export type FileTarget = { path: string; line: number | null };

/** What a hovered link's strip says. */
export type LinkStripText = {
  /** The target, possibly middle-truncated: a URL, or a file path with `~` for home. */
  target: string;
  /** What a click does, when it is not obvious ("opens in editor", ...). */
  note: string | null;
  /** The link's visible text looks like a URL on a different host than the target. */
  mismatch: boolean;
};

/** How a file link will open: Kansei's editor sheet, the same sheet read only (a project file), or the file manager. */
export type FileAction = "editor" | "viewer" | "manager";

/** Ellipsis used for middle truncation. */
export const ELLIPSIS = "…";

/**
 * Split a line suffix off a path: `#L12` (also `#L12-L20`, `#L12C3`) or a
 * trailing `:12` / `:12:3`. Returns the bare path and the 1-based line, or
 * null when there is none (or it is 0).
 */
export function splitLineSuffix(path: string): FileTarget {
  let m = /#L(\d+)(?:C\d+)?(?:-L?\d+(?:C\d+)?)?$/.exec(path);
  if (!m) m = /:(\d+)(?::\d+)?$/.exec(path);
  if (!m) return { path, line: null };
  const line = Number(m[1]);
  return { path: path.slice(0, m.index), line: Number.isSafeInteger(line) && line > 0 ? line : null };
}

/**
 * The local path a `file://` URI points at, with its line suffix split off.
 * Null for anything that is not a parseable `file:` URI with an absolute path.
 */
export function fileTarget(uri: string): FileTarget | null {
  let url: URL;
  try {
    url = new URL(uri);
  } catch {
    return null;
  }
  if (url.protocol !== "file:") return null;
  let path: string;
  try {
    path = decodeURIComponent(url.pathname);
  } catch {
    path = url.pathname;
  }
  // A `#L12` fragment is the URL's hash, not part of its pathname; any other
  // fragment (and the query) is not part of the file's path either.
  const t = splitLineSuffix(path);
  if (!t.path.startsWith("/") || t.path.includes("\0")) return null;
  const fromHash = splitLineSuffix(url.hash).line;
  return { path: t.path, line: /^#L\d/.test(url.hash) ? fromHash : t.line };
}

/** Replace the home prefix with `~`. */
export function tildePath(path: string, home: string | null | undefined): string {
  if (!home) return path;
  const h = home.replace(/\/+$/, "");
  if (!h) return path;
  if (path === h) return "~";
  return path.startsWith(`${h}/`) ? `~${path.slice(h.length)}` : path;
}

/**
 * Shorten `text` to at most `max` characters by cutting its middle. The first
 * `keep` characters (a URL's scheme and host) are never cut, even when that
 * leaves the result longer than `max`. `tailShare` is the part of the
 * remaining room that goes to the end (file names live there).
 */
export function middleTruncate(text: string, max: number, keep = 0, tailShare = 0.5): string {
  if (text.length <= max) return text;
  const head = text.slice(0, keep);
  const rest = text.slice(keep);
  const room = Math.max(max - head.length - ELLIPSIS.length, 6);
  if (rest.length <= room + ELLIPSIS.length) return text;
  const tail = Math.round(room * tailShare);
  const lead = room - tail;
  return `${head}${rest.slice(0, lead)}${ELLIPSIS}${rest.slice(rest.length - tail)}`;
}

/** Length of `scheme://user@host:port` at the start of a URL, 0 when there is no authority. */
export function authorityLength(uri: string): number {
  const m = /^[a-z][a-z0-9+.-]*:\/\/[^/?#\s]*/i.exec(uri);
  return m ? m[0].length : 0;
}

/** A URL target shortened for the strip: scheme and host stay whole. */
export function truncateUrl(uri: string, max: number): string {
  return middleTruncate(uri, max, authorityLength(uri), 0.5);
}

/** A path shortened for the strip: two thirds of the room keep the end (the file name). */
export function truncatePath(path: string, max: number): string {
  return middleTruncate(path, max, 0, 2 / 3);
}

const BARE_HOST = /^(?:[a-z0-9](?:[a-z0-9-]*[a-z0-9])?\.)+[a-z]{2,63}(?::\d+)?(?:[/?#]\S*)?$/i;

/**
 * The host a link's visible text names, when the text itself looks like a URL
 * (`https://x.y/...`, `www.x.y`, `x.y/path`). Lower-cased, `www.` dropped.
 * Null when the text is not URL-like (a file name, a word, a sentence).
 */
export function textHost(text: string): string | null {
  const t = text
    .trim()
    .replace(/^[(\[{<'"]+/, "")
    .replace(/[)\]}>.,;:!?'"]+$/, "");
  if (!t || /\s/.test(t)) return null;
  let candidate: string | null = null;
  if (/^[a-z][a-z0-9+.-]*:\/\//i.test(t)) candidate = t;
  else if (BARE_HOST.test(t) && (/^www\./i.test(t) || /[/:]/.test(t))) candidate = `https://${t}`;
  if (!candidate) return null;
  try {
    const host = new URL(candidate).hostname.toLowerCase();
    return host ? host.replace(/^www\./, "") : null;
  } catch {
    return null;
  }
}

/** A target's host as `textHost` would name it ("" for a file or mailto link, null when unparseable). */
export function targetHost(uri: string): string | null {
  try {
    return new URL(uri).hostname.toLowerCase().replace(/^www\./, "");
  } catch {
    return null;
  }
}

/**
 * True when the visible text of a link looks like a URL whose host differs
 * from the target's: `[https://github.com/x](https://evil.example)`. Text that
 * is not URL-like never warns.
 */
export function hostMismatch(visible: string | null | undefined, uri: string): boolean {
  if (!visible) return false;
  const shown = textHost(visible);
  if (shown === null) return false;
  return targetHost(uri) !== shown;
}

/** The note for a file link: what a plain click does, and the modifier for the other. */
export function fileNote(action: FileAction | null): string {
  if (action === "editor") return "opens in editor, Ctrl+click shows in file manager";
  if (action === "viewer") return "opens read-only, Ctrl+click shows in file manager";
  if (action === "manager") return "shows in file manager";
  return "checking";
}

/** Schemes `openLink` opens (CONTRACT.md "Terminal links"). */
export function linkKind(uri: string): "web" | "mail" | "file" | "refused" {
  let url: URL;
  try {
    url = new URL(uri);
  } catch {
    return "refused";
  }
  if (url.protocol === "http:" || url.protocol === "https:") return "web";
  if (url.protocol === "mailto:") return "mail";
  if (url.protocol === "file:") return "file";
  return "refused";
}

/**
 * What the strip says for a hovered link. `max` is the room for the target in
 * characters; `action` is the file link's resolved action (null while the
 * check is in flight); `visible` is the link's on-screen text (OSC 8 links).
 */
export function describeLink(
  uri: string,
  opts: { home?: string | null; max: number; action?: FileAction | null; visible?: string | null },
): LinkStripText {
  const mismatch = hostMismatch(opts.visible, uri);
  const kind = linkKind(uri);
  const url = truncateUrl(printable(uri), opts.max);
  if (kind === "file") {
    const t = fileTarget(uri);
    if (t) {
      const shown = printable(tildePath(t.path, opts.home)) + (t.line ? `:${t.line}` : "");
      return { target: truncatePath(shown, opts.max), note: fileNote(opts.action ?? null), mismatch };
    }
    return { target: url, note: "cannot be opened", mismatch };
  }
  if (kind === "refused") return { target: url, note: "cannot be opened", mismatch };
  return { target: url, note: null, mismatch };
}

/** The strip as one line of text (what the driver reads back). */
export function stripLine(s: LinkStripText): string {
  const parts = [s.target];
  if (s.note) parts.push(s.note);
  if (s.mismatch) parts.push("different from the text");
  return parts.join(" - ");
}

/** A line of `text` has more than `max` characters. */
export function hasLongLine(text: string, max = 10_000): boolean {
  let start = 0;
  for (let i = 0; i <= text.length; i++) {
    const c = text.charCodeAt(i);
    if (i < text.length && c !== 10 && c !== 13) continue;
    if (i - start > max) return true;
    start = i + 1;
  }
  return false;
}

/** Mouse reports (`ESC [ M`, `ESC [ <`) and focus reports (`ESC [ I`, `ESC [ O`) reach onData too; they are not typed input. */
export function isTypedInput(data: string): boolean {
  return !/^\x1b\[(?:M|<|I$|O$)/.test(data);
}
