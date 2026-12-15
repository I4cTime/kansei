// Session context presentation (CONTRACT.md "Session context"): order, totals
// and labels for the context_stack items. Pure, tested in model.test.ts.
import type { ContextItem } from "../../lib/ipc";
import { basename } from "../shared/paths";

/** Where an item is listed: in the total, loaded later on demand, or not loaded at all. */
export type Section = "counted" | "onDemand" | "skipped";

export function sectionOf(it: ContextItem): Section {
  if (it.counted) return "counted";
  if (it.onDemand) return "onDemand";
  return "skipped";
}

/** Token estimate: characters / 4, rounded. Always shown with "about". */
export function estimateTokens(chars: number): number {
  return Math.round(Math.max(0, chars) / 4);
}

/** 950 -> "950", 1234 -> "1.2k", 12345 -> "12k", 1.5e6 -> "1.5M". */
export function compactNumber(n: number): string {
  const v = Math.max(0, Math.round(n));
  const fmt = (x: number, unit: string) => (x < 10 ? `${(Math.round(x * 10) / 10).toString()}${unit}` : `${Math.round(x)}${unit}`);
  if (v >= 999_500) return fmt(v / 1e6, "M");
  if (v >= 1000) return fmt(v / 1e3, "k");
  return String(v);
}

/** "about 1.2k tokens" for a character count. */
export function aboutTokens(chars: number): string {
  const t = estimateTokens(chars);
  return `about ${compactNumber(t)} ${t === 1 ? "token" : "tokens"}`;
}

/**
 * Counted items largest first, then the on-demand rules largest first, then
 * the items that do not load (missing, repeats, cycles) in load order. Ties keep
 * the load order.
 */
export function sortItems(items: ContextItem[]): ContextItem[] {
  const rank: Record<Section, number> = { counted: 0, onDemand: 1, skipped: 2 };
  return items
    .map((it, i) => ({ it, i }))
    .sort((a, b) => {
      const sa = sectionOf(a.it);
      const sb = sectionOf(b.it);
      if (sa !== sb) return rank[sa] - rank[sb];
      if (sa !== "skipped" && a.it.loadedChars !== b.it.loadedChars) return b.it.loadedChars - a.it.loadedChars;
      return a.i - b.i;
    })
    .map((x) => x.it);
}

export type Totals = {
  /** Counted files and what they load. */
  files: number;
  chars: number;
  tokens: number;
  lines: number;
  /** Path-scoped rules: listed, not in the total. */
  onDemandFiles: number;
  onDemandChars: number;
  onDemandTokens: number;
  /** Items that do not load (missing, repeats, cycles, too deep, too big). */
  skipped: number;
  /** Counted items cut to a cap (MEMORY.md). */
  capped: number;
};

export function totals(items: ContextItem[]): Totals {
  const t: Totals = { files: 0, chars: 0, tokens: 0, lines: 0, onDemandFiles: 0, onDemandChars: 0, onDemandTokens: 0, skipped: 0, capped: 0 };
  for (const it of items) {
    const s = sectionOf(it);
    if (s === "counted") {
      t.files += 1;
      t.chars += it.loadedChars;
      t.lines += it.loadedLines;
      if (it.capped) t.capped += 1;
    } else if (s === "onDemand") {
      t.onDemandFiles += 1;
      t.onDemandChars += it.loadedChars;
    } else {
      t.skipped += 1;
    }
  }
  t.tokens = estimateTokens(t.chars);
  t.onDemandTokens = estimateTokens(t.onDemandChars);
  return t;
}

/** Largest loaded size among the counted items (the bars' 100 %). */
export function maxLoaded(items: ContextItem[]): number {
  return items.reduce((m, it) => (it.counted ? Math.max(m, it.loadedChars) : m), 0);
}

/** Bar width in percent of the largest counted item; a non-empty file gets at least 1 %. */
export function barPercent(it: ContextItem, max: number): number {
  if (max <= 0 || it.loadedChars <= 0) return 0;
  return Math.min(100, Math.max(1, Math.round((it.loadedChars / max) * 100)));
}

/** The kind chip: rules under ~/.claude/rules read "user rule". */
export function kindLabel(it: ContextItem, claudeDir?: string): string {
  if (it.kind === "rule" && claudeDir && it.path.startsWith(`${claudeDir.replace(/\/+$/, "")}/rules/`)) return "user rule";
  return it.kind;
}

/** "12 lines", or "200 of 250 lines" when MEMORY.md is capped. */
export function linesLabel(it: ContextItem): string {
  const n = it.counted || it.onDemand ? it.loadedLines : it.lines;
  if (it.capped) return `${it.loadedLines} of ${it.lines} lines`;
  return `${n} ${n === 1 ? "line" : "lines"}`;
}

/** "imported by CLAUDE.md" for imports, else null. */
export function importedBy(it: ContextItem): string | null {
  return it.parent ? `imported by ${basename(it.parent)}` : null;
}

/** The headline: "about 6.2k tokens before your first message". */
export function headline(t: Totals): string {
  return `${aboutTokens(t.chars)} before your first message`;
}

/** Items that can be opened: a file that exists and was measured (context_read needs bytes > 0). */
export function canOpen(it: ContextItem): boolean {
  return it.bytes > 0;
}
