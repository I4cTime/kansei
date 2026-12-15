// Settings, Permissions tab (CONTRACT.md "Permissions editor"): the allow /
// ask / deny rules and defaultMode of one settings file, and an Effective view
// of every scope merged in the order Claude Code evaluates them.
import { useCallback, useEffect, useMemo, useState } from "react";
import { AlertTriangle, FileText, Plus, Trash, Undo2 } from "lucide-react";
import { refreshProject } from "../../app/project";
import { useAreaReload } from "../../app/watch";
import { Badge, Button, IconButton, Select, TextInput, cx } from "../ui";
import { useOpenEditor } from "../shared/EditorSheet";
import { useDraft } from "../shared/draft";
import { useLoad, usePaths, useToast } from "../shared/hooks";
import { ConfirmBar, Note, SearchInput, SectionHeader } from "../shared/list";
import { tildify } from "../shared/paths";
import { ScopeSwitch, useScope } from "../shared/ScopeSwitch";
import {
  LISTS,
  LIST_INFO,
  MODES,
  MODE_INFO,
  SCOPE_FILE,
  SCOPE_LABEL,
  USER_ONLY_MODES,
  addRule,
  crossListDuplicates,
  effectiveMode,
  filterEffective,
  inListDuplicates,
  mergeEffective,
  moveRule,
  removeRule,
  sameDraft,
  validateRule,
  type FileScope,
  type ListName,
  type PermDraft,
} from "./permissions";
import { loadFile, loadSources, saveFile } from "./permissionsFiles";

type View = "edit" | "effective";

const LIST_TONE: Record<ListName, "ok" | "warn" | "danger"> = { allow: "ok", ask: "warn", deny: "danger" };
const LIST_TITLE: Record<ListName, string> = { allow: "Allow", ask: "Ask", deny: "Deny" };

function Segmented<T extends string>({ value, items, onChange, label }: { value: T; items: { id: T; label: string; title?: string }[]; onChange: (v: T) => void; label: string }) {
  return (
    <div role="radiogroup" aria-label={label} className="flex rounded-ui border border-border bg-bg-sunken p-0.5">
      {items.map((it) => (
        <button
          key={it.id}
          type="button"
          role="radio"
          aria-checked={value === it.id}
          title={it.title}
          onClick={() => onChange(it.id)}
          className={cx(
            "min-w-0 flex-1 cursor-pointer truncate rounded-ui px-2 py-0.5 text-xs font-medium",
            value === it.id ? "bg-bg-raised text-fg shadow-sm" : "text-fg-muted hover:text-fg",
          )}
        >
          {it.label}
        </button>
      ))}
    </div>
  );
}

export function PermissionsEditor({ reloadKey }: { reloadKey: number }) {
  const toast = useToast();
  const { scope, choice, setScope, project } = useScope();
  const [projectFile, setProjectFile] = useState<"project" | "local">("project");
  const [view, setView] = useState<View>("edit");
  const [dirty, setDirty] = useState(false);
  const fileScope: FileScope = scope === "project" && project ? projectFile : "user";
  const root = project?.root ?? null;

  const guard = (fn: () => void) => {
    if (dirty) toast.error("Unsaved permission changes: save or revert first");
    else fn();
  };

  return (
    <div className="flex flex-col" data-permissions>
      <ScopeSwitch value={choice} project={project} onChange={(s) => s !== choice && guard(() => setScope(s))} />
      {scope === "project" && project && (
        <div className="px-3 pt-1.5">
          <Segmented
            label="Project file"
            value={projectFile}
            onChange={(v) => v !== projectFile && guard(() => setProjectFile(v))}
            items={[
              { id: "project", label: "settings.json", title: "Shared project settings, usually checked in" },
              { id: "local", label: "settings.local.json", title: "Your private settings for this project, kept out of git" },
            ]}
          />
        </div>
      )}
      <div className="px-3 pt-1.5">
        <Segmented
          label="Permissions view"
          value={view}
          onChange={(v) => v !== view && guard(() => setView(v))}
          items={[
            { id: "edit", label: "Edit", title: "The rules in this file" },
            { id: "effective", label: "Effective", title: "Every scope merged, in the order Claude Code checks them" },
          ]}
        />
      </div>
      {view === "edit" ? (
        <FileEditor key={`${fileScope}|${root ?? ""}|${reloadKey}`} scope={fileScope} root={fileScope === "user" ? null : root} onDirty={setDirty} />
      ) : (
        <EffectiveView key={`${root ?? ""}|${reloadKey}`} root={root} />
      )}
    </div>
  );
}

function FileEditor({ scope, root, onDirty }: { scope: FileScope; root: string | null; onDirty: (d: boolean) => void }) {
  const toast = useToast();
  const openEditor = useOpenEditor();
  const home = usePaths()?.home;
  const [filter, setFilter] = useState("");
  const [conflict, setConflict] = useState(false);
  const [saving, setSaving] = useState(false);
  const fileKey = `${scope}|${root ?? ""}`;

  // The load only returns data (a failure throws: a failed refresh keeps the
  // old data and draft); the draft seeds from the accepted result (useDraft).
  const loaded = useLoad(
    useCallback(async () => ({ key: `${scope}|${root ?? ""}`, ...(await loadFile(scope, root)) }), [scope, root]),
    [scope, root],
    { showsErrors: true },
  );
  const form = useDraft(loaded.data, fileKey, { keyOf: (d) => d.key, draftOf: (d) => structuredClone(d.draft), same: sameDraft });
  const base = form.base;
  const draft = form.draft;
  const dirty = form.dirty;
  // Only a failed first load shows the error; a failed refresh toasts and keeps the rules.
  const loadError = base ? null : loaded.error;
  useEffect(() => onDirty(dirty), [dirty, onDirty]);
  useEffect(() => () => onDirty(false), [onDirty]);
  useEffect(() => setConflict(false), [base]);
  // A change on disk while rules are edited waits until they are saved or reverted.
  useAreaReload(scope === "user" ? ["user"] : ["project"], () => void loaded.refresh(), { paused: dirty });
  const setDraft = (d: PermDraft) => form.setDraft(() => d);

  const save = async (force = false) => {
    if (!draft || !base) return;
    setSaving(true);
    try {
      const r = await saveFile(base.path, draft, base.snapshot, force);
      if (r === "conflict") {
        setConflict(true);
        return;
      }
      toast.info(`Saved permissions to ${tildify(base.path, home)}`);
      form.reseedNext();
      await loaded.reload();
      if (scope !== "user") void refreshProject();
    } catch (e) {
      toast.error(e, "Save failed");
    } finally {
      setSaving(false);
    }
  };

  const revert = form.revert;

  const openRaw = () => {
    const path = base?.path;
    if (!path) return;
    if (dirty) {
      toast.error("Save or revert the permission changes before editing the file raw");
      return;
    }
    openEditor({ path, create: "{}\n", onSaved: () => void loaded.reload() });
  };

  const dupes = useMemo(() => (draft ? crossListDuplicates(draft) : new Map()), [draft]);
  const shown = base ? tildify(base.path, home) : scope === "user" ? SCOPE_FILE.user : `<project>/${SCOPE_FILE[scope]}`;
  const modes: string[] = draft?.defaultMode && !(MODES as readonly string[]).includes(draft.defaultMode) ? [draft.defaultMode, ...MODES] : [...MODES];
  const modeIgnored = scope !== "user" && !!draft?.defaultMode && USER_ONLY_MODES.includes(draft.defaultMode);

  return (
    <div className="flex flex-col" data-permissions-file={scope}>
      {dirty && !conflict && (
        <div className="sticky top-0 z-20 mt-2 flex items-center gap-1.5 border-y border-border bg-bg-raised px-3 py-1.5">
          <span className="flex-1 text-[11px] text-warn">Unsaved changes</span>
          <Button variant="ghost" icon={Undo2} onClick={revert} disabled={saving}>
            Revert
          </Button>
          <Button variant="primary" onClick={() => void save()} disabled={saving} data-permissions-save>
            Save
          </Button>
        </div>
      )}
      {conflict && (
        <ConfirmBar
          text="The permissions in this file changed on disk since they were loaded. Overwrite them?"
          confirmLabel="Overwrite"
          busy={saving}
          onConfirm={() => {
            setConflict(false);
            void save(true);
          }}
          onCancel={() => setConflict(false)}
        />
      )}
      <div className="flex items-center gap-1 px-3 pt-2">
        <span className="min-w-0 flex-1 truncate font-mono text-[11px] text-fg-muted" title={base?.path}>
          {shown}
        </span>
        <IconButton icon={FileText} title="Open this file raw" onClick={openRaw} disabled={!base} />
      </div>
      {loadError && <div className="mx-3 my-2 rounded-ui border border-danger px-2 py-1.5 text-[11px] text-danger">{loadError}</div>}
      {!draft && !loadError && <Note>Loading...</Note>}
      {draft && (
        <>
          <div className="flex flex-col gap-1 px-3 pt-2">
            <span className="text-[11px] font-medium uppercase tracking-wide text-fg-muted">Default mode</span>
            <Select
              value={draft.defaultMode ?? ""}
              onChange={(e) => setDraft({ ...draft, defaultMode: e.target.value || null })}
              data-permissions-mode
              title={draft.defaultMode && draft.defaultMode in MODE_INFO ? MODE_INFO[draft.defaultMode as keyof typeof MODE_INFO] : undefined}
            >
              <option value="">(not set)</option>
              {modes.map((m) => (
                <option key={m} value={m}>
                  {m}
                  {scope !== "user" && USER_ONLY_MODES.includes(m) ? " (user settings only)" : ""}
                  {!(MODES as readonly string[]).includes(m) ? " (unknown)" : ""}
                </option>
              ))}
            </Select>
            <span className={cx("text-[11px]", modeIgnored ? "text-warn" : "text-fg-muted")}>
              {modeIgnored
                ? `Claude Code ignores ${draft.defaultMode} in project and local files. Set it in user settings or pass --permission-mode.`
                : draft.defaultMode && draft.defaultMode in MODE_INFO
                  ? MODE_INFO[draft.defaultMode as keyof typeof MODE_INFO]
                  : "The mode new sessions start in."}
            </span>
          </div>
          <SearchInput value={filter} onChange={setFilter} placeholder="Filter rules" />
          {LISTS.map((list) => (
            <RuleList
              key={list}
              list={list}
              scope={scope}
              rules={draft[list]}
              filter={filter}
              dupes={dupes}
              onRemove={(r) => setDraft(removeRule(draft, list, r))}
              onMove={(r, to) => setDraft(moveRule(draft, list, to, r))}
              onAdd={(text) => {
                const res = addRule(draft, list, text, scope);
                if (!res.ok) return res.error;
                setDraft(res.draft);
                if (res.warnings.length) toast.info(`Added with a warning: ${res.warnings[0]}`);
                return null;
              }}
            />
          ))}
          <Note className="pt-2">
            Claude Code checks deny, then ask, then allow; the first matching rule decides, and rules from every settings file are combined.
            {scope === "project" ? " Allow rules in the shared project file apply only after the folder is trusted." : ""} Saving rewrites only allow, ask, deny and
            defaultMode; additionalDirectories and every other key stay as they are.
          </Note>
        </>
      )}
      <div className="h-3" />
    </div>
  );
}

function RuleList({
  list,
  scope,
  rules,
  filter,
  dupes,
  onRemove,
  onMove,
  onAdd,
}: {
  list: ListName;
  scope: FileScope;
  rules: string[];
  filter: string;
  dupes: Map<string, { lists: ListName[]; winner: ListName }>;
  onRemove: (rule: string) => void;
  onMove: (rule: string, to: ListName) => void;
  onAdd: (text: string) => string | null;
}) {
  const [text, setText] = useState("");
  const [error, setError] = useState<string | null>(null);
  const q = filter.trim().toLowerCase();
  const visible = q ? rules.filter((r) => r.toLowerCase().includes(q)) : rules;
  const repeated = useMemo(() => inListDuplicates(rules), [rules]);
  const preview = text.trim() ? validateRule(text, list, scope) : null;
  const add = () => {
    const err = onAdd(text);
    setError(err);
    if (!err) setText("");
  };
  return (
    <div data-permissions-list={list}>
      <SectionHeader title={LIST_TITLE[list]} count={rules.length} />
      <div className="px-3 pb-1 text-[11px] text-fg-muted">{LIST_INFO[list]}</div>
      <div className="flex flex-col gap-0.5 px-2">
        {visible.length === 0 && <div className="px-1 text-[11px] text-fg-muted">{q ? "No rule matches the filter." : "No rules."}</div>}
        {visible.map((rule, i) => {
          const check = validateRule(rule, list, scope);
          const dup = dupes.get(rule);
          const problems = [...check.errors, ...check.warnings];
          return (
            <div key={`${rule}|${i}`} className="group flex min-w-0 items-center gap-1 rounded-ui py-0.5 pr-0.5 pl-1 hover:bg-bg-hover" data-rule={rule}>
              <span className={cx("min-w-0 flex-1 truncate font-mono text-xs", dup && dup.winner !== list ? "text-fg-muted line-through" : "text-fg")} title={rule}>
                {rule}
              </span>
              {problems.length > 0 && (
                <span title={problems.join("\n")} className={cx("shrink-0", check.errors.length ? "text-danger" : "text-warn")} aria-label={problems.join(" ")}>
                  <AlertTriangle size={12} />
                </span>
              )}
              {repeated.has(rule) && (
                <Badge tone="warn" title="This rule is in the list more than once">
                  twice
                </Badge>
              )}
              {dup && (
                <Badge
                  tone={dup.winner === list ? "accent" : "muted"}
                  title={`Also in ${dup.lists.filter((l) => l !== list).join(" and ")}. Claude Code checks deny, then ask, then allow, so ${dup.winner} wins.`}
                >
                  {dup.winner === list ? "wins" : `${dup.winner} wins`}
                </Badge>
              )}
              <select
                aria-label={`Move ${rule}`}
                title="Move to another list"
                value=""
                onChange={(e) => e.target.value && onMove(rule, e.target.value as ListName)}
                className="w-6 shrink-0 cursor-pointer appearance-none rounded-ui bg-transparent text-center text-[11px] text-fg-muted hover:bg-bg-raised hover:text-fg"
              >
                <option value="">⇄</option>
                {LISTS.filter((l) => l !== list).map((l) => (
                  <option key={l} value={l}>
                    Move to {LIST_TITLE[l]}
                  </option>
                ))}
              </select>
              <IconButton icon={Trash} title={`Remove ${rule}`} danger onClick={() => onRemove(rule)} />
            </div>
          );
        })}
      </div>
      <div className="flex flex-col gap-1 px-3 pt-1">
        <div className="flex items-center gap-1">
          <TextInput
            className="font-mono"
            value={text}
            placeholder={list === "allow" ? "Bash(npm run test *)" : list === "ask" ? "Bash(git push *)" : "Read(./.env)"}
            onChange={(e) => {
              setText(e.target.value);
              setError(null);
            }}
            onKeyDown={(e) => e.key === "Enter" && add()}
            aria-label={`New ${list} rule`}
            data-permissions-add={list}
          />
          <IconButton icon={Plus} title={`Add to ${list}`} onClick={add} disabled={!text.trim()} />
        </div>
        {(error || preview?.errors[0]) && <span className="text-[11px] text-danger">{error ?? preview?.errors[0]}</span>}
        {!error && preview && !preview.errors.length && preview.warnings[0] && <span className="text-[11px] text-warn">{preview.warnings[0]}</span>}
      </div>
    </div>
  );
}

function EffectiveView({ root }: { root: string | null }) {
  const home = usePaths()?.home;
  const [filter, setFilter] = useState("");
  const loaded = useLoad(
    useCallback(() => loadSources(root), [root]),
    [root],
    { watch: ["user", "project"] },
  );
  const data = loaded.data;
  const rules = useMemo(() => (data ? mergeEffective(data.sources) : []), [data]);
  const mode = useMemo(() => (data ? effectiveMode(data.sources) : null), [data]);
  const visible = filterEffective(rules, filter);

  return (
    <div className="flex flex-col" data-permissions-effective>
      {!data && <Note>Loading...</Note>}
      {data?.errors.map((e) => (
        <div key={e.path} className="mx-3 mt-2 rounded-ui border border-danger px-2 py-1.5 text-[11px] text-danger">
          {SCOPE_LABEL[e.scope]} ({tildify(e.path, home)}) left out: {e.error}
        </div>
      ))}
      {mode && (
        <div className="flex flex-col gap-0.5 px-3 pt-2 text-[11px] text-fg-muted" data-effective-mode={mode.mode}>
          <div>
            Default mode <span className="font-mono text-fg">{mode.mode}</span> {mode.scope ? `from ${SCOPE_LABEL[mode.scope]}` : "(nothing sets it)"}
          </div>
          {mode.ignored.map((x) => (
            <div key={x.scope} className="text-warn">
              {SCOPE_LABEL[x.scope]} sets {x.mode}, which Claude Code ignores outside user settings.
            </div>
          ))}
        </div>
      )}
      <SearchInput value={filter} onChange={setFilter} placeholder="Filter: rule text, allow, ask, deny, user..." />
      <SectionHeader title="In evaluation order" count={visible.length} />
      <div className="flex flex-col gap-0.5 px-2">
        {data && visible.length === 0 && <div className="px-1 text-[11px] text-fg-muted">{filter.trim() ? "No rule matches the filter." : "No rules in any scope."}</div>}
        {visible.map((r, i) => (
          <div
            key={`${r.list}|${r.scope}|${r.rule}|${i}`}
            className="flex min-w-0 flex-col rounded-ui px-1 py-0.5 hover:bg-bg-hover"
            data-effective-rule={r.rule}
            data-list={r.list}
            data-scope={r.scope}
          >
            <div className="flex min-w-0 items-center gap-1">
              <Badge tone={LIST_TONE[r.list]} className="w-9 justify-center">
                {r.list}
              </Badge>
              <span className={cx("min-w-0 flex-1 truncate font-mono text-xs", r.shadowedBy ? "text-fg-muted line-through" : "text-fg")} title={r.rule}>
                {r.rule}
              </span>
              <Badge title={tildify(r.path, home)}>{SCOPE_LABEL[r.scope]}</Badge>
            </div>
            {r.shadowedBy && (
              <span className="pl-10 text-[11px] text-fg-muted">
                Never decides: {r.shadowedBy.list} {r.shadowedBy.rule} ({SCOPE_LABEL[r.shadowedBy.scope]}) matches first.
              </span>
            )}
            {r.needsTrust && !r.shadowedBy && <span className="pl-10 text-[11px] text-fg-muted">Applies once the folder is trusted.</span>}
          </div>
        ))}
      </div>
      <Note className="pt-2">
        {root ? "User, project and project local files" : "User settings only (open a tab for a project's files)"}, checked deny, then ask, then allow; the first
        match decides. A crossed-out rule is always beaten by an earlier one. Managed settings, --settings and rules approved for one session are not shown.
      </Note>
      <div className="h-3" />
    </div>
  );
}
