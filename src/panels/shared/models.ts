// Which model did the work (CONTRACT.md "Model breakdown"): pure helpers
// shared by the Calendar's Usage block and the Sessions panel's session tree.
// Model ids are shortened by rule, never from a list of known names; shares
// are whole percentages.
import type { SessionBreakdown, SessionThread, UsageBucket, UsageDay } from "../../lib/ipc";

const EMPTY: UsageBucket = { turns: 0, input: 0, cacheCreate: 0, cacheRead: 0, output: 0 };

function add(into: UsageBucket, b: UsageBucket): void {
  into.turns += b.turns;
  into.input += b.input;
  into.cacheCreate += b.cacheCreate;
  into.cacheRead += b.cacheRead;
  into.output += b.output;
}

/**
 * A model id for display: without the `claude-` prefix and without a date
 * suffix (`-20250929` or `@20250929`). "claude-sonnet-4-5-20250929" ->
 * "sonnet-4-5", "claude-fable-5-2" -> "fable-5-2"; anything else (unknown,
 * <synthetic>, another vendor's id) is kept as it is.
 */
export function shortModel(id: string): string {
  const out = id.replace(/^claude-/, "").replace(/[-@]\d{8}$/, "");
  return out || id;
}

/** Every token of a bucket: input, cache writes, cache reads and output. */
export function allTokens(b: UsageBucket): number {
  return b.input + b.cacheCreate + b.cacheRead + b.output;
}

/** `part / whole` as a whole percentage; "<1" when the part is above 0 but rounds to 0; null without a whole. */
export function percent(part: number, whole: number): string | null {
  if (whole <= 0) return null;
  const p = Math.round((part / whole) * 100);
  return p === 0 && part > 0 ? "<1" : String(p);
}

export type Split = { main: number; subagents: number };

/**
 * Output tokens split between the main thread and subagents as whole
 * percentages that add up to 100; null when there is no output.
 */
export function outputSplit(total: UsageBucket, subagents: UsageBucket): Split | null {
  if (total.output <= 0) return null;
  const sub = Math.min(total.output, Math.max(0, subagents.output));
  const s = Math.round((sub / total.output) * 100);
  return { main: 100 - s, subagents: s };
}

/** "main 78 % / subagents 22 %". */
export function splitLine(s: Split): string {
  return `main ${s.main} % / subagents ${s.subagents} %`;
}

export type ModelRow = {
  model: string;
  short: string;
  usage: UsageBucket;
  /** The subagents' part of `usage`. */
  subagents: UsageBucket;
  /** Share of all tokens of every row, 0..1. */
  share: number;
};

/** One row per model with turns, most tokens first (ties by id). */
export function modelRows(models: Record<string, UsageBucket>, subagentModels: Record<string, UsageBucket> = {}): ModelRow[] {
  const rows = Object.entries(models).filter(([, b]) => b.turns > 0);
  const all = rows.reduce((n, [, b]) => n + allTokens(b), 0);
  return rows
    .map(([model, usage]) => ({
      model,
      short: shortModel(model),
      usage,
      subagents: subagentModels[model] ?? { ...EMPTY },
      share: all > 0 ? allTokens(usage) / all : 0,
    }))
    .sort((a, b) => allTokens(b.usage) - allTokens(a.usage) || a.model.localeCompare(b.model));
}

export type ModelSummary = {
  total: UsageBucket;
  subagents: UsageBucket;
  models: Record<string, UsageBucket>;
  subagentModels: Record<string, UsageBucket>;
};

/** Days summed into one range: totals, the subagents' part and both per model. */
export function sumModels(days: UsageDay[]): ModelSummary {
  const out: ModelSummary = { total: { ...EMPTY }, subagents: { ...EMPTY }, models: {}, subagentModels: {} };
  const into = (rec: Record<string, UsageBucket>, model: string, b: UsageBucket) => add((rec[model] ??= { ...EMPTY }), b);
  for (const d of days) {
    add(out.total, d.total);
    // A day from a version 1 index has no subagent fields.
    if (d.subagents) add(out.subagents, d.subagents);
    for (const [m, b] of Object.entries(d.models)) into(out.models, m, b);
    for (const [m, b] of Object.entries(d.subagentModels ?? {})) into(out.subagentModels, m, b);
  }
  return out;
}

/** The subagent runs' tokens summed. */
export function subagentTotal(b: SessionBreakdown): UsageBucket {
  const out = { ...EMPTY };
  for (const t of b.subagents) add(out, t.total);
  return out;
}

/** The session's output split between main thread and subagents. */
export function sessionSplit(b: SessionBreakdown): Split | null {
  return outputSplit(b.total, subagentTotal(b));
}

/** A thread's models, shortened, most tokens first: "fable-5-2, opus-5-5". */
export function threadModels(t: SessionThread): string {
  return modelRows(t.models)
    .map((r) => r.short)
    .join(", ");
}

/** A subagent run's label: its type, else "subagent". */
export function threadLabel(t: SessionThread): string {
  return t.kind === "main" ? "main" : t.agentType || "subagent";
}
