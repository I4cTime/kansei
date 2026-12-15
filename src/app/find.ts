// Find in terminal scrollback (CONTRACT.md "Find in terminal"): the pure rules.
// The live state is in findState.ts, the bar in FindBar.tsx, and each
// terminal's SearchAddon is loaded in terminals.ts.
import type { ISearchOptions } from "@xterm/addon-search";

export type FindFlags = { caseSensitive: boolean; regex: boolean };

/** The addon's onDidChangeResults payload: index -1 when no match is selected. */
export type FindResults = { index: number; count: number };

/** One terminal's find bar. Kept when the bar closes, so reopening restores the query. */
export type FindState = FindFlags & {
  open: boolean;
  query: string;
  /** null until a search ran for the current query and flags. */
  results: FindResults | null;
};

export const EMPTY_FIND: FindState = { open: false, query: "", caseSensitive: false, regex: false, results: null };

/** Matches highlighted (and counted) at most; the addon's default. */
export const HIGHLIGHT_LIMIT = 1000;

/** Why the query cannot be searched, or null. Only regex queries can fail. */
export function queryError(query: string, regex: boolean): string | null {
  if (!regex || !query) return null;
  let re: RegExp;
  try {
    // The flags the addon builds the pattern with (no "u").
    re = new RegExp(query, "gi");
  } catch {
    return "Invalid pattern";
  }
  // The addon skips empty matches, so a pattern that matches "" finds nothing useful.
  if (re.test("")) return "Matches empty text";
  return null;
}

export type CounterTone = "muted" | "danger";

/**
 * The counter: nothing for an empty query, the pattern error, "No results",
 * "3 of 17", "17 matches" while none is selected, and "1000+" past the limit.
 */
export function counterText(s: Pick<FindState, "query" | "regex" | "results">): { text: string; tone: CounterTone } {
  if (!s.query) return { text: "", tone: "muted" };
  const err = queryError(s.query, s.regex);
  if (err) return { text: err, tone: "danger" };
  if (!s.results) return { text: "", tone: "muted" };
  const { index, count } = s.results;
  if (count === 0) return { text: "No results", tone: "danger" };
  const total = count >= HIGHLIGHT_LIMIT ? `${HIGHLIGHT_LIMIT}+` : String(count);
  if (index < 0) return { text: count === 1 ? "1 match" : `${total} matches`, tone: "muted" };
  return { text: `${index + 1} of ${total}`, tone: "muted" };
}

/** Theme tokens the match colours come from (CSS values as read from the document). */
export type FindTokens = { bg: string; accent: string; warn: string };

/** The decoration colours: all "#rrggbb", as the addon requires for backgrounds. */
export type MatchColors = {
  match: string;
  matchBorder: string;
  active: string;
  activeBorder: string;
};

/** A CSS colour as "#rrggbb": "#rgb", "#rrggbb", "#rrggbbaa" (alpha dropped) or "rgb()/rgba()"; else null. */
export function toHex6(v: string): string | null {
  const s = v.trim().toLowerCase();
  let m = /^#([0-9a-f]{3})$/.exec(s);
  if (m) return "#" + [...m[1]].map((c) => c + c).join("");
  m = /^#([0-9a-f]{6})(?:[0-9a-f]{2})?$/.exec(s);
  if (m) return `#${m[1]}`;
  const rgb = /^rgba?\(\s*(\d{1,3})[\s,]+(\d{1,3})[\s,]+(\d{1,3})/.exec(s);
  if (rgb) return "#" + rgb.slice(1, 4).map((c) => Math.min(255, Number(c)).toString(16).padStart(2, "0")).join("");
  return null;
}

function mixHex(a: string, b: string, t: number): string {
  const ch = (h: string, i: number) => parseInt(h.slice(1 + i * 2, 3 + i * 2), 16);
  return "#" + [0, 1, 2].map((i) => Math.round(ch(a, i) + (ch(b, i) - ch(a, i)) * t).toString(16).padStart(2, "0")).join("");
}

const FALLBACK: FindTokens = { bg: "#0f1115", accent: "#7aa2f7", warn: "#e0af68" };

/**
 * Every match gets the accent mixed 30 % into the background with an accent
 * outline; the selected match the warn colour at 45 % with a warn outline.
 * Mixing keeps the terminal's foreground readable on dark and light themes.
 */
export function matchColors(tokens: FindTokens): MatchColors {
  const bg = toHex6(tokens.bg) ?? FALLBACK.bg;
  const accent = toHex6(tokens.accent) ?? FALLBACK.accent;
  const warn = toHex6(tokens.warn) ?? FALLBACK.warn;
  return { match: mixHex(bg, accent, 0.3), matchBorder: accent, active: mixHex(bg, warn, 0.45), activeBorder: warn };
}

/** The options for findNext / findPrevious: the flags, with decorations so the results event fires. */
export function searchOptions(flags: FindFlags, colors: MatchColors, incremental = false): ISearchOptions {
  return {
    caseSensitive: flags.caseSensitive,
    regex: flags.regex,
    incremental,
    decorations: {
      matchBackground: colors.match,
      matchBorder: colors.matchBorder,
      matchOverviewRuler: colors.matchBorder,
      activeMatchBackground: colors.active,
      activeMatchBorder: colors.activeBorder,
      activeMatchColorOverviewRuler: colors.activeBorder,
    },
  };
}
