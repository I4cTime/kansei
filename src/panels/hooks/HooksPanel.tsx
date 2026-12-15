import { useCallback, useEffect, useMemo, useState } from "react";
import { ChevronDown, ChevronRight, FileText, Plus, Trash, Undo2 } from "lucide-react";
import { Badge, Button, IconButton, TextArea, TextInput, cx } from "../ui";
import { useOpenEditor } from "../shared/EditorSheet";
import { useDraft } from "../shared/draft";
import { getPaths, readJsonObject, useLoad, usePaths, useToast, writeJson } from "../shared/hooks";
import { ConfirmBar, Note, Panel } from "../shared/list";
import { joinPath, tildify } from "../shared/paths";
import { ScopeSwitch, useScope } from "../shared/ScopeSwitch";
import { refreshProject } from "../../app/project";
import { useAreaReload } from "../../app/watch";
import { EVENTS, EVENT_INFO, applyHooks, readHooks, sameHooks, type HookEntry, type HooksMap, type MatcherGroup } from "./model";

export function HooksPanel() {
  const toast = useToast();
  const openEditor = useOpenEditor();
  const paths = usePaths();
  const { scope, choice, setScope, project } = useScope();
  const projectRoot = scope === "project" ? (project?.root ?? null) : null;
  const [open, setOpen] = useState<Record<string, boolean>>({});
  const [conflict, setConflict] = useState(false);
  const [saving, setSaving] = useState(false);
  const fileKey = projectRoot ?? "user";

  // The load only returns data; the draft seeds from the accepted result (useDraft).
  const loaded = useLoad(
    useCallback(async () => {
      const path = projectRoot ? joinPath(projectRoot, ".claude", "settings.json") : (await getPaths()).settings;
      const settings = await readJsonObject(path);
      let hooks: HooksMap = {};
      let error: string | null = null;
      try {
        hooks = readHooks(settings.hooks);
      } catch (e) {
        error = e instanceof Error ? e.message : String(e);
      }
      return { key: projectRoot ?? "user", path, hooks, error, rawHooks: JSON.stringify(settings.hooks ?? null) };
    }, [projectRoot]),
    [projectRoot],
  );
  const form = useDraft(loaded.data, fileKey, {
    keyOf: (d) => d.key,
    draftOf: (d) => structuredClone(d.hooks),
    same: sameHooks,
  });
  const { base, draft, dirty } = form;
  const loadError = base?.error ?? null;
  const setDraft = form.setDraft;
  useEffect(() => {
    setConflict(false);
    if (!base) return;
    setOpen((o) => {
      const next = { ...o };
      for (const k of Object.keys(base.hooks)) if (next[k] === undefined) next[k] = true;
      return next;
    });
  }, [base]);
  const shownPath = base ? tildify(base.path, paths?.home) : projectRoot ? "<project>/.claude/settings.json" : "~/.claude/settings.json";

  // A change on disk while the hooks are edited waits until they are saved or reverted.
  useAreaReload(projectRoot ? ["project"] : ["user"], () => void loaded.refresh(), { paused: dirty });
  const events = useMemo(() => [...EVENTS, ...Object.keys(draft ?? {}).filter((k) => !(EVENTS as readonly string[]).includes(k))], [draft]);

  const update = (event: string, fn: (groups: MatcherGroup[]) => MatcherGroup[]) =>
    setDraft((d) => ({ ...d, [event]: fn(d[event] ?? []) }));

  const save = async (force = false) => {
    if (!draft || !base || loadError) return;
    setSaving(true);
    try {
      // Against the result the draft started from: a change on disk since then is a conflict.
      const fresh = await readJsonObject(base.path);
      if (!force && JSON.stringify(fresh.hooks ?? null) !== base.rawHooks) {
        setConflict(true);
        return;
      }
      // A missing file reads as {}, so a first save creates it with just the hooks.
      await writeJson(base.path, applyHooks(fresh, draft));
      toast.info("Saved hooks to settings.json");
      form.reseedNext();
      await loaded.reload();
      if (projectRoot) void refreshProject();
    } catch (e) {
      toast.error(e, "Save failed");
    } finally {
      setSaving(false);
    }
  };

  const openRaw = () => {
    if (!base) return;
    if (dirty) {
      toast.error("Save or revert the hook changes before editing settings.json raw");
      return;
    }
    openEditor({
      path: base.path,
      create: "{}\n",
      onSaved: () => {
        void loaded.reload();
        if (projectRoot) void refreshProject();
      },
    });
  };

  return (
    <Panel
      title="Hooks"
      loading={loaded.loading}
      onRefresh={() => {
        if (dirty) toast.error("Unsaved hook changes: save or revert first");
        else void loaded.reload();
      }}
      actions={<IconButton icon={FileText} title="Open settings.json raw" onClick={openRaw} disabled={!base} />}
    >
      <ScopeSwitch
        value={choice}
        project={project}
        onChange={(s) => {
          if (s === choice) return;
          if (dirty) {
            toast.error("Unsaved hook changes: save or revert first");
            return;
          }
          setScope(s);
        }}
      />
      {dirty && !conflict && (
        <div className="sticky top-0 z-20 flex items-center gap-1.5 border-b border-border bg-bg-raised px-3 py-1.5">
          <span className="flex-1 text-[11px] text-warn">Unsaved changes</span>
          <Button variant="ghost" icon={Undo2} onClick={form.revert} disabled={saving}>
            Revert
          </Button>
          <Button variant="primary" onClick={() => void save()} disabled={saving}>
            Save
          </Button>
        </div>
      )}
      {conflict && (
        <ConfirmBar
          text="Hooks in settings.json changed on disk since they were loaded. Overwrite them?"
          confirmLabel="Overwrite"
          busy={saving}
          onConfirm={() => {
            setConflict(false);
            void save(true);
          }}
          onCancel={() => setConflict(false)}
        />
      )}
      {loadError && (
        <div className="mx-3 my-2 rounded-ui border border-danger px-2 py-1.5 text-[11px] text-danger">
          {loadError}
        </div>
      )}
      <Note className="pt-2">
        Command hooks from <span className="font-mono">{shownPath}</span>
        {projectRoot && project && !project.exists.settings ? " (created on first save)" : ""}. Each runs a shell command with the event JSON on stdin; timeout is in seconds.
      </Note>

      {draft &&
        !loadError &&
        events.map((ev) => {
          const groups = draft[ev] ?? [];
          const count = groups.reduce((n, g) => n + g.hooks.length, 0);
          const isOpen = !!open[ev];
          const info = EVENT_INFO[ev];
          const usesMatcher = info ? !!info.matcher : true;
          return (
            <div key={ev} className="border-b border-border last:border-b-0">
              <div className="flex items-center gap-1 px-2 py-1.5 hover:bg-bg-hover">
                <button
                  type="button"
                  className="flex min-w-0 flex-1 cursor-pointer items-center gap-1 text-left"
                  onClick={() => setOpen((o) => ({ ...o, [ev]: !isOpen }))}
                  aria-expanded={isOpen}
                >
                  {isOpen ? <ChevronDown size={13} className="shrink-0 text-fg-muted" /> : <ChevronRight size={13} className="shrink-0 text-fg-muted" />}
                  <span className={cx("truncate font-mono text-xs", count > 0 ? "text-fg" : "text-fg-muted")}>{ev}</span>
                  <span className="flex-1" />
                  {count > 0 && (
                    <span
                      className="inline-flex h-4 min-w-4 shrink-0 items-center justify-center rounded-full bg-accent/15 px-1 text-[10px] font-semibold text-accent"
                      title={`${count} command${count === 1 ? "" : "s"}`}
                      aria-label={`${count} command${count === 1 ? "" : "s"}`}
                    >
                      {count}
                    </span>
                  )}
                </button>
                <IconButton
                  icon={Plus}
                  title={`Add a ${usesMatcher ? "matcher group" : "hook"} to ${ev}`}
                  onClick={() => {
                    update(ev, (gs) => [...gs, { ...(usesMatcher ? { matcher: "" } : {}), hooks: [{ type: "command", command: "" }] }]);
                    setOpen((o) => ({ ...o, [ev]: true }));
                  }}
                />
              </div>
              {isOpen && (
                <div className="flex flex-col gap-2 px-2 pb-2">
                  {info && <div className="px-1 text-[11px] text-fg-muted">{info.about}</div>}
                  {groups.length === 0 && <div className="px-1 text-[11px] text-fg-muted">No hooks. Use + to add one.</div>}
                  {groups.map((g, gi) => (
                    <GroupEditor
                      key={gi}
                      group={g}
                      matcherHint={info?.matcher}
                      showMatcher={usesMatcher || g.matcher !== undefined}
                      onChange={(ng) => update(ev, (gs) => gs.map((x, i) => (i === gi ? ng : x)))}
                      onRemove={() => update(ev, (gs) => gs.filter((_, i) => i !== gi))}
                    />
                  ))}
                </div>
              )}
            </div>
          );
        })}
      <div className="h-3" />
    </Panel>
  );
}

function GroupEditor({
  group,
  matcherHint,
  showMatcher,
  onChange,
  onRemove,
}: {
  group: MatcherGroup;
  matcherHint?: string;
  showMatcher: boolean;
  onChange: (g: MatcherGroup) => void;
  onRemove: () => void;
}) {
  const setHook = (i: number, h: HookEntry) => onChange({ ...group, hooks: group.hooks.map((x, j) => (j === i ? h : x)) });
  return (
    <div className="flex flex-col gap-1.5 rounded-ui border border-border bg-bg-raised p-2">
      <div className="flex items-center gap-1">
        {showMatcher ? (
          <TextInput
            className="font-mono"
            value={group.matcher ?? ""}
            onChange={(e) => onChange({ ...group, matcher: e.target.value })}
            placeholder="matcher (empty = all)"
            title={matcherHint}
            aria-label="Matcher"
          />
        ) : (
          <span className="flex-1 text-[11px] text-fg-muted">Runs on every event</span>
        )}
        <IconButton icon={Trash} title="Remove this group" danger onClick={onRemove} />
      </div>
      {group.hooks.map((h, i) =>
        h.type === "command" ? (
          <div key={i} className="flex flex-col gap-1 border-l-2 border-border pl-2">
            <TextArea
              rows={2}
              value={h.command ?? ""}
              onChange={(e) => setHook(i, { ...h, command: e.target.value })}
              placeholder="command, e.g. ~/.claude/hooks/check.sh"
              aria-label="Command"
            />
            <div className="flex items-center gap-1.5">
              <span className="text-[11px] text-fg-muted">timeout</span>
              <TextInput
                type="number"
                min={1}
                className="w-16"
                value={h.timeout ?? ""}
                placeholder="60"
                onChange={(e) => setHook(i, { ...h, timeout: e.target.value === "" ? undefined : Number(e.target.value) })}
                aria-label="Timeout in seconds"
              />
              <span className="text-[11px] text-fg-muted">s</span>
              <span className="flex-1" />
              <IconButton icon={Trash} title="Remove this command" danger onClick={() => onChange({ ...group, hooks: group.hooks.filter((_, j) => j !== i) })} />
            </div>
          </div>
        ) : (
          <div key={i} className="flex items-center gap-1 border-l-2 border-border pl-2">
            <Badge>{h.type}</Badge>
            <span className="min-w-0 flex-1 truncate font-mono text-[11px] text-fg-muted" title={JSON.stringify(h)}>
              {JSON.stringify(h)}
            </span>
            <IconButton icon={Trash} title="Remove this hook" danger onClick={() => onChange({ ...group, hooks: group.hooks.filter((_, j) => j !== i) })} />
          </div>
        ),
      )}
      <Button variant="ghost" icon={Plus} className="self-start" onClick={() => onChange({ ...group, hooks: [...group.hooks, { type: "command", command: "" }] })}>
        Add command
      </Button>
      {group.hooks.some((h) => h.type !== "command") && <div className="text-[11px] text-fg-muted">Non-command hooks are kept as is; edit them raw.</div>}
    </div>
  );
}
