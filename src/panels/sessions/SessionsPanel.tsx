import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useAtom, useAtomValue, useSetAtom } from "jotai";
import { ChevronRight, Play, RefreshCw, Trash } from "lucide-react";
import { files, pty, search, sessions, type SearchHit, type Session, type SessionBreakdown, type SessionThread } from "../../lib/ipc";
import { CLAUDE, activateTab, openTab, tabsAtom } from "../../app/tabs";
import { activityAtom } from "../../app/activity";
import { useAreaReload, useWatching } from "../../app/watch";
import { Badge, Button, IconButton, Select, cx } from "../ui";
import { formatTokens, inputTokens } from "../calendar/usage";
import { modelRows, sessionSplit, splitLine, subagentTotal, threadLabel } from "../shared/models";
import { breakdownLoadingAtom, breakdownsAtom, loadBreakdown } from "./breakdown";
import { getPaths, useToast } from "../shared/hooks";
import { ConfirmBar, EmptyState, Panel, SearchInput, SectionHeader } from "../shared/list";
import {
  absoluteTime,
  filterSessions,
  formatSize,
  groupByProject,
  plural,
  projectLabel,
  projectKey,
  projectOptions,
  relativeTime,
  sessionsListAtom,
  sessionsProjectFilterAtom,
  type SessionGroup,
} from "./model";
import {
  QUERY_DEBOUNCE_MS,
  ensureFreshIndex,
  filterHits,
  indexStatusAtom,
  indexingAtom,
  refreshIndex,
  snippetParts,
  wantsTranscripts,
} from "./search";

const AUTO_REFRESH_MS = 15_000;
/**
 * While the watcher covers `sessions` (CONTRACT.md "File watching"): what it
 * cannot see, a claude that died without removing its sessions file (LIVE is
 * a pid check), the pty list and the relative times.
 */
const WATCHING_REFRESH_MS = 60_000;

type Snapshot = { list: Session[]; ptyPids: Map<string, number>; home: string };

const SESSION_AREAS = ["sessions"] as const;
/** A busy claude reports `sessions` every 2 s; the list reloads at most once per 5 s (trailing). */
const SESSION_WATCH_MIN_MS = 5_000;

/**
 * Load sessions plus the pty pid map. Manual loads show the spinner and toast
 * every error; background loads are silent and toast only on a new failure.
 */
function useSessions() {
  const toast = useToast();
  const [data, setData] = useState<Snapshot | null>(null);
  const [loading, setLoading] = useState(false);
  const seq = useRef(0);
  const failing = useRef(false);
  const shareList = useSetAtom(sessionsListAtom);

  const load = useCallback(
    async (silent: boolean) => {
      const my = ++seq.current;
      if (!silent) setLoading(true);
      try {
        const [list, ptys, paths] = await Promise.all([sessions.list(), pty.list(), getPaths()]);
        const ptyPids = new Map<string, number>();
        for (const p of ptys) if (p.alive && typeof p.pid === "number") ptyPids.set(p.id, p.pid);
        if (my === seq.current) {
          setData({ list, ptyPids, home: paths.home });
          shareList(list);
        }
        failing.current = false;
      } catch (e) {
        if (my === seq.current && (!silent || !failing.current)) toast.error(e, "Could not list sessions");
        failing.current = true;
      } finally {
        if (my === seq.current) setLoading(false);
      }
    },
    [toast, shareList],
  );

  // The palette reuses the list only while this panel keeps it fresh.
  useEffect(() => () => shareList(null), [shareList]);

  useEffect(() => {
    void load(false);
  }, [load]);

  const watching = useWatching(SESSION_AREAS);
  useEffect(() => {
    const t = window.setInterval(
      () => {
        if (!document.hidden) void load(true);
      },
      watching ? WATCHING_REFRESH_MS : AUTO_REFRESH_MS,
    );
    return () => window.clearInterval(t);
  }, [load, watching]);
  useAreaReload(SESSION_AREAS, () => void load(true), { minIntervalMs: SESSION_WATCH_MIN_MS, name: "sessions" });

  return { data, loading, reload: load };
}

/**
 * Transcript hits for `q` (CONTRACT.md "Session search"): from MIN_QUERY
 * characters on, debounced, after a refresh when the index is stale. A newer
 * query or a finished refresh supersedes a running one. null = not searching.
 */
function useTranscriptHits(q: string) {
  const toast = useToast();
  const indexAt = useAtomValue(indexStatusAtom)?.at;
  const [hits, setHits] = useState<SearchHit[] | null>(null);
  const [searching, setSearching] = useState(false);
  const active = wantsTranscripts(q);

  useEffect(() => {
    if (!active) {
      setHits(null);
      setSearching(false);
      return;
    }
    let live = true;
    setSearching(true);
    const t = window.setTimeout(() => {
      // The refresh, when one starts, bumps indexAt and reruns this effect.
      ensureFreshIndex().catch((e) => live && toast.error(e, "Could not index transcripts"));
      search.query({ query: q.trim() }).then(
        (h) => {
          if (!live) return;
          setHits(h);
          setSearching(false);
        },
        (e) => {
          if (!live) return;
          setSearching(false);
          toast.error(e, "Transcript search failed");
        },
      );
    }, QUERY_DEBOUNCE_MS);
    return () => {
      live = false;
      window.clearTimeout(t);
    };
  }, [q, active, indexAt, toast]);

  return { active, hits: active ? hits : null, searching };
}

export function SessionsPanel() {
  const toast = useToast();
  const { data, loading, reload } = useSessions();
  const tabs = useAtomValue(tabsAtom);
  const [q, setQ] = useState("");
  const [project, setProject] = useState("");
  const [confirmDelete, setConfirmDelete] = useState<string | null>(null);
  /** Rows showing their model breakdown. */
  const [expanded, setExpanded] = useState<Set<string>>(() => new Set());
  const toggleExpanded = (id: string) =>
    setExpanded((prev) => {
      const next = new Set(prev);
      if (!next.delete(id)) next.add(id);
      return next;
    });
  const [busy, setBusy] = useState(false);
  const [now, setNow] = useState(() => Date.now());
  const [preset, setPreset] = useAtom(sessionsProjectFilterAtom);
  const transcripts = useTranscriptHits(q);

  // Another panel (Projects) asked for this project's sessions.
  useEffect(() => {
    if (preset === null) return;
    setProject(preset);
    setQ("");
    setPreset(null);
  }, [preset, setPreset]);

  const list = data?.list ?? [];
  const home = data?.home;

  // Keep relative times fresh between loads.
  useEffect(() => setNow(Date.now()), [data]);

  // A tab opened or closed changes which pids are ours; refresh quietly.
  const tabIds = tabs.map((t) => t.id ?? "").join(",");
  const first = useRef(true);
  useEffect(() => {
    if (first.current) {
      first.current = false;
      return;
    }
    void reload(true);
  }, [tabIds, reload]);

  /** live pid -> the tab whose pty child it is. */
  const tabByPid = useMemo(() => {
    const m = new Map<number, { key: string; title: string }>();
    if (!data) return m;
    for (const t of tabs) {
      const pid = t.id ? data.ptyPids.get(t.id) : undefined;
      if (pid !== undefined) m.set(pid, { key: t.key, title: t.title });
    }
    return m;
  }, [data, tabs]);

  const options = useMemo(() => projectOptions(list, home), [list, home]);
  // Drop a filter whose project no longer has sessions.
  useEffect(() => {
    if (project && data && !options.some((o) => o.key === project)) setProject("");
  }, [project, options, data]);

  const shown = useMemo(() => filterSessions(list, q, project), [list, q, project]);
  const groups: SessionGroup[] = useMemo(
    () => (project ? [{ key: project, project: shown[0]?.project ?? null, sessions: shown }] : groupByProject(shown)),
    [shown, project],
  );
  const liveCount = list.filter((s) => s.live).length;
  const selected = options.find((o) => o.key === project);

  const byId = useMemo(() => new Map(list.map((s) => [s.id, s])), [list]);
  const hits = useMemo(() => filterHits(transcripts.hits ?? [], projectKey, project), [transcripts.hits, project]);

  /** Enter or click on a transcript hit: Resume, or point at the running session. */
  const resumeHit = (h: SearchHit) => {
    const s = byId.get(h.sessionId);
    if (s?.live) {
      const tab = tabByPid.get(s.live.pid);
      toast.info(tab ? `Already running, open in tab ${tab.title}` : "Already running");
      if (tab) activateTab(tab.key);
      return;
    }
    if (!home) return;
    const cwd = h.project ?? s?.project ?? home;
    openTab({ cwd, command: CLAUDE, args: ["--resume", h.sessionId], title: `${projectLabel(cwd, home)} (resumed)` });
  };

  const resume = (s: Session) => {
    if (s.live || !home) return;
    const cwd = s.project ?? home;
    openTab({ cwd, command: CLAUDE, args: ["--resume", s.id], title: `${projectLabel(cwd, home)} (resumed)` });
  };

  const remove = async (s: Session) => {
    if (s.live || !s.transcriptPath) return;
    setBusy(true);
    try {
      await files.remove(s.transcriptPath);
      toast.info("Deleted transcript");
      setConfirmDelete(null);
      await reload(false);
    } catch (e) {
      toast.error(e, "Delete failed");
    } finally {
      setBusy(false);
    }
  };

  return (
    <Panel
      title="Sessions"
      loading={loading}
      onRefresh={() => void reload(false)}
      actions={
        data && (
          <span className="shrink-0 text-[11px] text-fg-muted tabular-nums" title={`${plural(list.length, "session")}, ${liveCount} live`}>
            {list.length} sessions, {liveCount} live
          </span>
        )
      }
    >
      {list.length > 0 && (
        <>
          <SearchInput value={q} onChange={setQ} placeholder="Search sessions" />
          <div className="px-3 pt-2">
            <Select value={project} onChange={(e) => setProject(e.target.value)} title={selected ? (selected.project ?? "(unknown project)") : "All projects"} aria-label="Project filter">
              <option value="">All projects</option>
              {options.map((o) => (
                <option key={o.key} value={o.key} title={o.project ?? "Project folder could not be resolved"}>
                  {o.label} ({o.count})
                </option>
              ))}
            </Select>
          </div>
        </>
      )}

      {data && list.length === 0 && (
        <EmptyState title="No sessions yet">
          Sessions come from ~/.claude/history.jsonl, the transcripts under ~/.claude/projects and the running Claude processes.
        </EmptyState>
      )}
      {list.length > 0 && shown.length === 0 && !(hits.length > 0) && (
        <EmptyState title="No sessions match">{q ? <>Nothing matches "{q}" in this view.</> : "This project has no sessions."}</EmptyState>
      )}

      {groups.map((g) =>
        g.sessions.length === 0 ? null : (
          <div key={g.key}>
            <div title={g.project ?? "Project folder could not be resolved"}>
              <SectionHeader title={project ? "Sessions" : projectLabel(g.project, home)} count={g.sessions.length} />
            </div>
            {g.sessions.map((s) => (
              <div key={s.id}>
                <SessionRow
                  s={s}
                  now={now}
                  tab={s.live ? tabByPid.get(s.live.pid) : undefined}
                  onResume={() => resume(s)}
                  onDelete={() => setConfirmDelete(s.id)}
                  expanded={expanded.has(s.id)}
                  onToggle={() => toggleExpanded(s.id)}
                />
                {expanded.has(s.id) && <BreakdownView s={s} />}
                {confirmDelete === s.id && (
                  <ConfirmBar
                    text={<>Delete this transcript ({formatSize(s.transcriptBytes)})? It cannot be resumed afterwards.</>}
                    busy={busy}
                    onConfirm={() => void remove(s)}
                    onCancel={() => setConfirmDelete(null)}
                  />
                )}
              </div>
            ))}
          </div>
        ),
      )}
      {transcripts.active && list.length > 0 && (
        <TranscriptSection hits={hits} searching={transcripts.searching && transcripts.hits === null} now={now} home={home} byId={byId} tabByPid={tabByPid} onResume={resumeHit} />
      )}
      <div className="h-3" />
    </Panel>
  );
}

function SessionRow({
  s,
  now,
  tab,
  onResume,
  onDelete,
  expanded,
  onToggle,
}: {
  s: Session;
  now: number;
  tab?: { key: string; title: string };
  onResume: () => void;
  onDelete: () => void;
  expanded: boolean;
  onToggle: () => void;
}) {
  const resumeTip = s.live ? "Already running" + (tab ? `, open in tab ${tab.title}` : "") : `claude --resume ${s.id}`;
  const deleteTip = s.live ? "Cannot delete while the session is running" : s.transcriptPath ? `Delete ${s.transcriptPath}` : "No transcript on disk";
  const liveTip = s.live ? [`pid ${s.live.pid}`, s.live.status, s.live.name].filter(Boolean).join(", ") : undefined;
  // A session open in a tab shows the tab's status (with waiting); others the session file's.
  const tabStatus = Object.values(useAtomValue(activityAtom)).find((a) => a.sessionId === s.id)?.status;
  const liveStatus = tabStatus ?? s.live?.status ?? null;
  return (
    <div className="group px-3 py-1.5 hover:bg-bg-hover">
      <div className="flex min-w-0 items-start gap-1.5">
        <span title={s.title} className="min-w-0 flex-1 break-words text-[13px] leading-snug text-fg line-clamp-2">
          {s.title}
        </span>
        {s.live && (
          <Badge tone={liveStatus === "waiting" ? "warn" : "ok"} title={liveTip}>
            {liveStatus ? `LIVE ${liveStatus}` : "LIVE"}
          </Badge>
        )}
      </div>
      <div className="mt-0.5 flex min-w-0 items-center gap-1">
        <div className="flex min-w-0 flex-1 flex-wrap items-center gap-x-2 text-[11px] leading-snug text-fg-muted tabular-nums">
          {s.transcriptPath && (
            <button
              type="button"
              aria-expanded={expanded}
              data-breakdown-toggle={s.id}
              title={expanded ? "Hide models and subagents" : "Show which models did the work: main thread and subagents"}
              onClick={onToggle}
              className="-ml-1 flex cursor-pointer items-center rounded-sm text-fg-muted hover:text-fg"
            >
              <ChevronRight size={12} className={cx(expanded && "rotate-90")} />
            </button>
          )}
          <span title={absoluteTime(s.lastTs)}>{relativeTime(s.lastTs, now)}</span>
          <span>{plural(s.prompts, "prompt")}</span>
          {s.transcriptPath && <span title={s.transcriptPath}>{formatSize(s.transcriptBytes)}</span>}
          {tab && (
            <button
              type="button"
              className="min-w-0 max-w-full cursor-pointer truncate text-ok hover:underline"
              title={`Switch to tab ${tab.title}`}
              onClick={() => activateTab(tab.key)}
            >
              in tab {tab.title}
            </button>
          )}
        </div>
        <div className="flex shrink-0 items-center gap-0.5 opacity-0 group-hover:opacity-100 group-focus-within:opacity-100">
          <span title={resumeTip}>
            <Button variant="primary" icon={Play} onClick={onResume} disabled={!!s.live} className="px-1.5 py-0.5">
              Resume
            </Button>
          </span>
          <span title={deleteTip}>
            <IconButton icon={Trash} title={deleteTip} danger onClick={onDelete} disabled={!!s.live || !s.transcriptPath} />
          </span>
        </div>
      </div>
    </div>
  );
}

/** "Index: N sessions, as of <time>" with a Refresh button; "Indexing..." while a refresh runs. */
function IndexStatusLine({ now }: { now: number }) {
  const toast = useToast();
  const state = useAtomValue(indexStatusAtom);
  const indexing = useAtomValue(indexingAtom);
  const s = state?.status;
  const tip = s ? `${s.files} transcripts, ${formatSize(s.bytes)} index, last refresh ${s.indexed} re-read in ${s.tookMs} ms` : undefined;
  return (
    <div data-search-status className="flex items-center gap-1 px-3 pb-1 text-[11px] text-fg-muted tabular-nums">
      <span className="min-w-0 flex-1 truncate" title={tip}>
        {indexing ? "Indexing..." : s && state ? `Index: ${plural(s.sessions, "session")}, as of ${relativeTime(state.at, Math.max(now, state.at))}` : "Index: not built yet"}
      </span>
      <IconButton
        icon={RefreshCw}
        title="Refresh the transcript index"
        className="h-5 w-5"
        disabled={indexing}
        onClick={() => void refreshIndex().catch((e) => toast.error(e, "Could not index transcripts"))}
      />
    </div>
  );
}

function TranscriptSection({
  hits,
  searching,
  now,
  home,
  byId,
  tabByPid,
  onResume,
}: {
  hits: SearchHit[];
  searching: boolean;
  now: number;
  home?: string;
  byId: Map<string, Session>;
  tabByPid: Map<number, { key: string; title: string }>;
  onResume: (h: SearchHit) => void;
}) {
  return (
    <div data-transcripts>
      <SectionHeader title="Transcripts" count={searching ? undefined : hits.length} />
      <IndexStatusLine now={now} />
      {searching && <div className="px-3 py-1 text-[11px] text-fg-muted">Searching...</div>}
      {!searching && hits.length === 0 && <div className="px-3 py-1 text-[11px] text-fg-muted">No transcript matches.</div>}
      {hits.map((h) => {
        const s = byId.get(h.sessionId);
        const tab = s?.live ? tabByPid.get(s.live.pid) : undefined;
        return <TranscriptRow key={h.sessionId} h={h} now={now} home={home} live={!!s?.live} tab={tab} onResume={() => onResume(h)} />;
      })}
    </div>
  );
}

function TranscriptRow({
  h,
  now,
  home,
  live,
  tab,
  onResume,
}: {
  h: SearchHit;
  now: number;
  home?: string;
  live: boolean;
  tab?: { key: string; title: string };
  onResume: () => void;
}) {
  const tip = live ? "Already running" + (tab ? `, open in tab ${tab.title}` : "") : `Resume: claude --resume ${h.sessionId}`;
  return (
    <div
      role="button"
      tabIndex={0}
      data-transcript-hit={h.sessionId}
      title={tip}
      onClick={onResume}
      onKeyDown={(e) => {
        if (e.key === "Enter" && e.target === e.currentTarget) {
          e.preventDefault();
          onResume();
        }
      }}
      className="cursor-pointer px-3 py-1.5 outline-none hover:bg-bg-hover focus-visible:bg-bg-hover"
    >
      <div className="flex min-w-0 items-start gap-1.5">
        <span className="min-w-0 flex-1 truncate text-[13px] leading-snug text-fg">{h.title}</span>
        {live && <Badge tone="ok">LIVE</Badge>}
      </div>
      <div className="mt-0.5 line-clamp-3 break-words text-[11.5px] leading-snug text-fg-muted" data-snippet>
        <span className="text-fg-muted">{h.role === "assistant" ? "Claude: " : "You: "}</span>
        {snippetParts(h.snippet).map((p, i) =>
          p.mark ? (
            <mark key={i} className="bg-transparent font-semibold text-accent">
              {p.text}
            </mark>
          ) : (
            <span key={i}>{p.text}</span>
          ),
        )}
      </div>
      <div className="mt-0.5 flex min-w-0 flex-wrap items-center gap-x-2 text-[11px] leading-snug text-fg-muted tabular-nums">
        <span title={h.project ?? "Project folder could not be resolved"}>{projectLabel(h.project, home)}</span>
        <span title={absoluteTime(h.ts)}>{relativeTime(h.ts, now)}</span>
        <span>{plural(h.hits, "hit")}</span>
      </div>
    </div>
  );
}

/** "1.2M in · 86k out · 41 turns · 12 tools" for a thread. */
function threadLine(t: SessionThread): string {
  return [`${formatTokens(inputTokens(t.total))} in`, `${formatTokens(t.total.output)} out`, plural(t.total.turns, "turn"), plural(t.toolUses, "tool")].join(" · ");
}

function threadTip(t: SessionThread): string {
  const models = modelRows(t.models).map(
    (r) => `${r.model}: input ${r.usage.input.toLocaleString()}, cache write ${r.usage.cacheCreate.toLocaleString()}, cache read ${r.usage.cacheRead.toLocaleString()}, output ${r.usage.output.toLocaleString()} (${plural(r.usage.turns, "turn")})`,
  );
  return [t.kind === "main" ? "Main thread" : [threadLabel(t), t.description].filter(Boolean).join(": "), ...(t.agentId ? [`agent ${t.agentId}`] : []), ...(t.startTs ? [`started ${absoluteTime(t.startTs)}`] : []), ...models].join("\n");
}

function ThreadRow({ t }: { t: SessionThread }) {
  const models = modelRows(t.models).map((r) => r.short);
  return (
    <div className="min-w-0 py-0.5" style={{ paddingLeft: `${Math.max(0, t.depth) * 10}px` }} title={threadTip(t)} data-thread={t.kind === "main" ? "main" : (t.agentId ?? "")}>
      <div className="flex min-w-0 items-baseline gap-1.5 text-[11.5px]">
        <span className={cx("shrink-0", t.kind === "main" ? "font-medium text-fg" : "text-fg")}>{threadLabel(t)}</span>
        <span className="min-w-0 truncate text-accent">{models.length > 0 ? models.join(", ") : "no turns"}</span>
      </div>
      {t.description && <div className="truncate text-[11px] text-fg-muted">{t.description}</div>}
      <div className="text-[10.5px] text-fg-muted tabular-nums">{threadLine(t)}</div>
    </div>
  );
}

/** The expanded row: the output split, the main thread, then each subagent run in start order. */
function BreakdownView({ s }: { s: Session }) {
  const toast = useToast();
  const entry = useAtomValue(breakdownsAtom).get(s.id);
  const loading = useAtomValue(breakdownLoadingAtom).has(s.id);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(
    (force: boolean) => {
      setError(null);
      loadBreakdown(s.id, s.transcriptBytes, force).catch((e) => {
        setError(String(e));
        if (force) toast.error(e, "Could not read the session");
      });
    },
    [s.id, s.transcriptBytes, toast],
  );
  useEffect(() => load(false), [load]);

  const data: SessionBreakdown | undefined = entry?.data;
  const split = data ? sessionSplit(data) : null;
  const sub = data ? subagentTotal(data) : null;
  return (
    <div className="mx-3 mb-1.5 border-l border-border pl-2" data-breakdown={s.id}>
      <div className="flex items-center gap-1 text-[11px] text-fg-muted tabular-nums">
        <span className="min-w-0 flex-1 truncate" data-breakdown-split="">
          {data ? (
            split ? (
              <span title={`Output tokens: ${formatTokens(data.total.output - (sub?.output ?? 0))} main thread, ${formatTokens(sub?.output ?? 0)} subagents`}>
                <span className="text-fg">{splitLine(split)}</span> of output
              </span>
            ) : (
              "No output tokens"
            )
          ) : loading ? (
            `Reading ${formatSize(s.transcriptBytes)}...`
          ) : error ? (
            <span className="text-danger" title={error}>
              Could not read: {error}
            </span>
          ) : (
            "..."
          )}
        </span>
        <IconButton icon={RefreshCw} title={loading ? "Reading..." : "Read the transcripts again"} className="h-5 w-5" disabled={loading} onClick={() => load(true)} />
      </div>
      {data && (
        <>
          <ThreadRow t={data.main} />
          {data.subagents.map((t, i) => (
            <ThreadRow key={t.agentId ?? `run-${i}`} t={t} />
          ))}
          {data.subagents.length > 0 && <div className="pt-0.5 text-[10.5px] text-fg-muted">{plural(data.subagents.length, "subagent run")}</div>}
        </>
      )}
    </div>
  );
}
