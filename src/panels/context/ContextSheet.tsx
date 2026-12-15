// "Session context" sheet (CONTRACT.md "Session context"): what a session in a
// folder loads before the first message, largest first, with an estimate. Read
// only; a click opens the file in the editor sheet and closing that comes back.
import { useEffect, useMemo, useState } from "react";
import { context, type ContextItem, type Paths } from "../../lib/ipc";
import { Badge, cx } from "../ui";
import { errText, getPaths } from "../shared/hooks";
import { tildify } from "../shared/paths";
import { openSheet, Sheet } from "../shared/Sheet";
import { useOpenEditor } from "../shared/EditorSheet";
import { aboutTokens, barPercent, canOpen, headline, importedBy, kindLabel, linesLabel, maxLoaded, sectionOf, sortItems, totals, type Section } from "./model";

/** What Kansei cannot measure from files; shown under the total. */
export const NOT_COUNTED =
  "Not counted: tool and MCP server definitions, the skills list and the system prompt, which Kansei cannot measure from files. Tokens are estimated as characters / 4.";

const SECTION_TITLE: Record<Section, string> = {
  counted: "Loaded at launch",
  onDemand: "On demand (not in the total)",
  skipped: "Not loaded",
};

/** Open the sheet for a session started in `cwd`. False when another overlay is open. */
export function openContextSheet(cwd: string): boolean {
  return openSheet((close) => <ContextSheet cwd={cwd} close={close} />);
}

function ContextSheet({ cwd, close }: { cwd: string; close: () => void }) {
  const openEditor = useOpenEditor();
  const [paths, setPaths] = useState<Paths>();
  const [items, setItems] = useState<ContextItem[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    getPaths().then(setPaths, () => {});
  }, []);

  useEffect(() => {
    let live = true;
    context.stack(cwd).then(
      (list) => live && setItems(list),
      (e) => live && setError(errText(e)),
    );
    return () => {
      live = false;
    };
  }, [cwd]);

  const home = paths?.home;
  const sorted = useMemo(() => (items ? sortItems(items) : []), [items]);
  const t = useMemo(() => totals(items ?? []), [items]);
  const max = useMemo(() => maxLoaded(items ?? []), [items]);

  const open = (it: ContextItem) => {
    if (!canOpen(it)) return;
    close();
    const back = () => openContextSheet(cwd);
    if (it.editable) openEditor({ path: it.path, onClosed: back });
    else
      openEditor({
        path: it.path,
        readOnly: true,
        load: () => context.read(cwd, it.path),
        note: "Outside the files Kansei edits: view only.",
        onClosed: back,
      });
  };

  const sections: Section[] = ["counted", "onDemand", "skipped"];

  return (
    <Sheet title="Session context" subtitle={tildify(cwd, home)} onClose={close} wide>
      <div data-context-sheet={cwd}>
        {error ? (
          <div className="p-4 text-xs text-danger">Could not read the session context: {error}</div>
        ) : items === null ? (
          <div className="p-4 text-xs text-fg-muted">Loading...</div>
        ) : (
          <>
            <div className="border-b border-border px-3 py-2.5">
              <div className="text-sm font-medium text-fg" data-context-total>
                {headline(t)}
              </div>
              <div className="mt-0.5 text-[11px] text-fg-muted tabular-nums">
                {t.files} {t.files === 1 ? "file" : "files"}, {t.lines} {t.lines === 1 ? "line" : "lines"}
                {t.onDemandFiles > 0 && `; plus ${aboutTokens(t.onDemandChars)} in ${t.onDemandFiles === 1 ? "1 rule that loads" : `${t.onDemandFiles} rules that load`} on demand`}
              </div>
              <div className="mt-1 text-[11px] leading-snug text-fg-muted" data-context-not-counted>
                {NOT_COUNTED}
              </div>
            </div>
            {items.length === 0 && <div className="p-4 text-xs text-fg-muted">No instruction files load in this folder.</div>}
            {sections.map((s) => {
              const rows = sorted.filter((it) => sectionOf(it) === s);
              if (rows.length === 0) return null;
              return (
                <div key={s} data-context-section={s}>
                  <div className="border-b border-border bg-bg-raised px-3 py-1 text-[11px] font-medium text-fg-muted">
                    {SECTION_TITLE[s]} <span className="tabular-nums">{rows.length}</span>
                  </div>
                  {rows.map((it, i) => (
                    <Row key={`${it.path}-${i}`} it={it} max={max} home={home} claudeDir={paths?.claudeDir} onOpen={() => open(it)} />
                  ))}
                </div>
              );
            })}
          </>
        )}
      </div>
    </Sheet>
  );
}

function Row({ it, max, home, claudeDir, onOpen }: { it: ContextItem; max: number; home?: string; claudeDir?: string; onOpen: () => void }) {
  const section = sectionOf(it);
  const openable = canOpen(it);
  const by = importedBy(it);
  const pct = barPercent(it, max);
  const tokens = section === "skipped" ? null : aboutTokens(it.loadedChars);
  return (
    <button
      type="button"
      onClick={onOpen}
      disabled={!openable}
      data-context-path={it.path}
      data-counted={it.counted ? "" : undefined}
      title={openable ? `Open ${it.path}${it.editable ? "" : " (view only)"}` : it.path}
      className={cx(
        "block w-full border-b border-border px-3 py-1.5 text-left",
        openable ? "cursor-pointer hover:bg-bg-hover" : "cursor-default",
        section !== "counted" && "opacity-70",
      )}
    >
      <div className="flex min-w-0 items-center gap-2">
        <span className="min-w-0 flex-1 truncate font-mono text-[12px] text-fg">{tildify(it.path, home)}</span>
        <Badge tone={it.kind === "memory" ? "accent" : "muted"}>{kindLabel(it, claudeDir)}</Badge>
        {tokens && <span className="shrink-0 text-[11px] text-fg tabular-nums">{tokens}</span>}
        <span className="w-24 shrink-0 text-right text-[11px] text-fg-muted tabular-nums">{openable ? linesLabel(it) : ""}</span>
      </div>
      {section !== "skipped" && (
        <div className="mt-1 h-1 w-full overflow-hidden rounded-full bg-bg-hover" aria-hidden>
          <div className={cx("h-full rounded-full", section === "counted" ? "bg-accent" : "bg-fg-muted")} style={{ width: `${pct}%` }} />
        </div>
      )}
      {(by || it.note) && (
        <div className="mt-0.5 flex min-w-0 flex-wrap gap-x-2 text-[11px] leading-snug text-fg-muted">
          {by && <span title={it.parent ?? undefined}>{by}</span>}
          {it.note && <span className={cx(it.capped && "text-warn")}>{it.note}</span>}
        </div>
      )}
    </button>
  );
}
