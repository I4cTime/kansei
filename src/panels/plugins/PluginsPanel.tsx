// Plugins panel (CONTRACT.md "Plugins"): installed plugins grouped by
// marketplace, what each adds to a session, an enabled switch that writes
// enabledPlugins in the chosen settings file, and the CLI commands for the
// rest. Plugin files are vendor files and open read only.
import { useCallback, useEffect, useMemo, useState, type ReactNode } from "react";
import { useAtomValue } from "jotai";
import { ChevronDown, ChevronRight, Copy, FileText, Plug } from "lucide-react";
import type { MissingPlugin, Plugin, PluginContents, PluginItem, PluginMarketplace } from "../../lib/ipc";
import { Badge, Button, IconButton, Toggle, cx } from "../ui";
import { useOpenEditor } from "../shared/EditorSheet";
import { usePaths, useToast } from "../shared/hooks";
import { EmptyState, Note, Panel, Row, SearchInput, SectionHeader } from "../shared/list";
import { tildify } from "../shared/paths";
import { relativeTime } from "../shared/format";
import { ScopeSwitch, useScope } from "../shared/ScopeSwitch";
import { refreshProject } from "../../app/project";
import { setPrefs } from "../../app/prefs";
import { store } from "../../app/store";
import { streaks } from "../../app/streaks";
import { useAreaReload } from "../../app/watch";
import {
  KIND_ORDER,
  PRECEDENCE,
  SCOPE_FILE,
  SCOPE_TITLE,
  cliCommand,
  contentSummary,
  groupByMarketplace,
  invocation,
  kindLabel,
  pluginLabel,
  searchPlugins,
  shortVersion,
  sourceLabel,
  switchState,
  type WriteScope,
} from "./model";
import { focusAtom, loadPlugins, reportAtom, setEnabled } from "./state";

const VENDOR_NOTE = "Installed by a plugin. Claude Code manages this file; Kansei only shows it.";

export function PluginsPanel() {
  const toast = useToast();
  const paths = usePaths();
  const home = paths?.home;
  const { scope, choice, setScope, project } = useScope();
  const root = project?.root ?? null;
  const [projectFile, setProjectFile] = useState<"project" | "local">("project");
  const writeScope: WriteScope = scope === "project" ? projectFile : "user";
  const report = useAtomValue(reportAtom);
  const focus = useAtomValue(focusAtom);
  const [loading, setLoading] = useState(false);
  const [q, setQ] = useState("");
  const [open, setOpen] = useState<Record<string, boolean>>({});
  const [busy, setBusy] = useState<string | null>(null);
  const [marketsOpen, setMarketsOpen] = useState(true);

  const load = useCallback(async () => {
    setLoading(true);
    try {
      await loadPlugins(root);
    } catch (e) {
      toast.error(e, "Could not read the installed plugins");
    } finally {
      setLoading(false);
    }
  }, [root, toast]);
  useEffect(() => void load(), [load]);
  // Installed plugins and the settings files that switch them, silently (CONTRACT.md "File watching").
  useAreaReload(["user", "project"], () => {
    loadPlugins(root).then(
      () => streaks.ok("plugins:watch"),
      (e) => {
        if (streaks.fail("plugins:watch")) toast.error(e, "Could not read the installed plugins");
      },
    );
  });

  // "Show in Plugins": expand the plugin, make sure the query shows it, scroll to it.
  useEffect(() => {
    if (!focus || !report) return;
    setQ("");
    setOpen((o) => ({ ...o, [focus]: true }));
    store.set(focusAtom, null);
    requestAnimationFrame(() => document.querySelector(`[data-plugin-id="${CSS.escape(focus)}"]`)?.scrollIntoView({ block: "start" }));
  }, [focus, report]);

  const list = report?.plugins ?? [];
  const groups = useMemo(() => groupByMarketplace(searchPlugins(list, q)), [list, q]);
  const shownCount = groups.reduce((n, g) => n + g.plugins.length, 0);
  const settingsPath = !report ? null : writeScope === "user" ? report.settings.user : writeScope === "project" ? report.settings.project : report.settings.local;

  const toggle = async (p: Plugin, value: boolean | null) => {
    if (!settingsPath) return;
    setBusy(p.id);
    try {
      const wrote = await setEnabled(settingsPath, p.id, value);
      await loadPlugins(root);
      if (writeScope !== "user") void refreshProject();
      const where = tildify(settingsPath, home);
      if (wrote) toast.info(value === null ? `Cleared ${p.id} in ${where}` : `${value ? "Enabled" : "Disabled"} ${pluginLabel(p)} in ${where}`);
    } catch (e) {
      toast.error(e, `Could not write ${tildify(settingsPath, home)}`);
    } finally {
      setBusy(null);
    }
  };

  return (
    <Panel title="Plugins" loading={loading} onRefresh={() => void load()}>
      <ScopeSwitch value={choice} project={project} onChange={setScope} />
      {scope === "project" && <FileSwitch value={projectFile} onChange={setProjectFile} />}
      <SearchInput value={q} onChange={setQ} placeholder="Search plugins, skills, commands" />
      <Note>
        The switch writes enabledPlugins in {writeScope === "user" ? SCOPE_FILE.user : `<project>/${SCOPE_FILE[writeScope]}`}. A running session picks the change up
        after /reload-plugins in it, or at its next start.
      </Note>
      {report?.notes.map((n) => (
        <div key={n} className="mx-3 my-1 rounded-ui border border-warn px-2 py-1 text-[11px] text-warn">
          {n}
        </div>
      ))}
      {report && list.length === 0 && (
        <EmptyState title="No plugins installed">
          {tildify(report.installedFile, home)} lists no installs. Install one from a terminal, or with /plugin in a session.
        </EmptyState>
      )}
      {q && list.length > 0 && shownCount === 0 && <Note>No plugins match "{q}".</Note>}
      {groups.map((g) => (
        <div key={g.marketplace}>
          <SectionHeader title={g.marketplace} count={g.plugins.length} />
          {g.plugins.map((p) => (
            <PluginRow
              key={p.id}
              p={p}
              scope={writeScope}
              open={!!open[p.id]}
              busy={busy === p.id}
              home={home}
              projectRoot={root}
              onOpen={() => setOpen((o) => ({ ...o, [p.id]: !o[p.id] }))}
              onSet={(v) => void toggle(p, v)}
            />
          ))}
        </div>
      ))}
      {report && report.missing.length > 0 && <MissingGroup missing={report.missing} root={root} />}
      {report && (
        <>
          <button
            type="button"
            aria-expanded={marketsOpen}
            onClick={() => setMarketsOpen((v) => !v)}
            className="sticky top-0 z-10 flex w-full cursor-pointer items-center gap-1 bg-bg px-3 pt-3 pb-1 text-left text-fg-muted hover:text-fg"
          >
            {marketsOpen ? <ChevronDown size={13} className="shrink-0" /> : <ChevronRight size={13} className="shrink-0" />}
            <span className="min-w-0 truncate text-[11px] font-semibold uppercase tracking-wide">Marketplaces</span>
            <span className="text-[11px] tabular-nums">{report.marketplaces.length}</span>
          </button>
          {marketsOpen && (
            <div data-plugin-marketplaces>
              {report.marketplaces.length === 0 && <Note>No marketplaces known.</Note>}
              {report.marketplaces.map((m) => (
                <MarketplaceRow key={m.name} m={m} home={home} />
              ))}
            </div>
          )}
        </>
      )}
      <div className="px-3 pt-3 pb-1">
        <div className="pb-1 text-[11px] text-fg-muted">Kansei never installs, updates or removes plugins. To install one, run in a terminal:</div>
        <CopyCommand cmd="claude plugin install <name>@<marketplace>" />
      </div>
      <Note>Read from {report ? tildify(report.installedFile, home) : "~/.claude/plugins/installed_plugins.json"} and each plugin's folder.</Note>
      <div className="h-3" />
    </Panel>
  );
}

/** In the Project scope: write the shared .claude/settings.json or your own settings.local.json. */
function FileSwitch({ value, onChange }: { value: "project" | "local"; onChange: (v: "project" | "local") => void }) {
  const items = [
    { id: "project" as const, label: "settings.json", title: "Shared with everyone who clones the repo (.claude/settings.json)" },
    { id: "local" as const, label: "settings.local.json", title: "Only you, in this repo (.claude/settings.local.json, gitignored); wins over settings.json" },
  ];
  return (
    <div className="flex items-center gap-1.5 px-3 pt-1.5">
      <span className="shrink-0 text-[11px] text-fg-muted">Write to</span>
      <div role="radiogroup" aria-label="Project settings file" className="flex min-w-0 flex-1 rounded-ui border border-border bg-bg-sunken p-0.5">
        {items.map((it) => (
          <button
            key={it.id}
            type="button"
            role="radio"
            aria-checked={value === it.id}
            title={it.title}
            onClick={() => onChange(it.id)}
            className={cx(
              "min-w-0 flex-1 truncate rounded-ui px-1.5 py-0.5 font-mono text-[11px] cursor-pointer",
              value === it.id ? "bg-bg-raised text-fg shadow-sm" : "text-fg-muted hover:text-fg",
            )}
          >
            {it.label}
          </button>
        ))}
      </div>
    </div>
  );
}

function PluginRow({
  p,
  scope,
  open,
  busy,
  home,
  projectRoot,
  onOpen,
  onSet,
}: {
  p: Plugin;
  scope: WriteScope;
  open: boolean;
  busy: boolean;
  home: string | undefined;
  projectRoot: string | null;
  onOpen: () => void;
  onSet: (v: boolean | null) => void;
}) {
  const st = switchState(p, scope);
  const label = pluginLabel(p);
  const version = shortVersion(p.version);
  const Chevron = open ? ChevronDown : ChevronRight;
  return (
    <div data-plugin-id={p.id} data-enabled={st.effective ? "on" : "off"}>
      <div className={cx("flex items-start gap-1 px-3 py-1.5", open && "bg-bg-hover")}>
        <button type="button" aria-expanded={open} aria-label={`${open ? "Hide" : "Show"} ${label} details`} onClick={onOpen} className="mt-0.5 shrink-0 cursor-pointer text-fg-muted hover:text-fg">
          <Chevron size={13} />
        </button>
        <div className="min-w-0 flex-1 cursor-pointer" onClick={onOpen} title={p.id}>
          <div className="flex min-w-0 items-center gap-1.5">
            <span className={cx("min-w-0 truncate text-[13px]", st.effective ? "text-fg" : "text-fg-muted")}>{label}</span>
            {version && <Badge title={p.version ?? undefined}>{version}</Badge>}
            {p.scope && p.scope !== "user" && <Badge title={p.projectPath ?? undefined}>{p.scope}</Badge>}
          </div>
          {p.description && <div className="line-clamp-2 text-[11px] leading-snug text-fg-muted break-words">{p.description}</div>}
          <div className="mt-0.5 flex min-w-0 flex-wrap gap-1">
            {contentSummary(p.contents).map((c) => (
              <Badge key={c.kind}>{c.label}</Badge>
            ))}
            {st.from !== scope && (
              <Badge title={st.from === "default" ? "No settings file sets it; the plugin's default applies" : `Inherited from ${SCOPE_FILE[st.from]}`}>
                {st.from === "default" ? "default" : `from ${SCOPE_TITLE[st.from]}`}
              </Badge>
            )}
            {st.overriddenBy && (
              <Badge tone="warn" title={`${SCOPE_FILE[st.overriddenBy]} sets it ${st.effective ? "on" : "off"}, which wins over this scope`}>
                {SCOPE_TITLE[st.overriddenBy]}: {st.effective ? "on" : "off"}
              </Badge>
            )}
            {p.notes.length > 0 && (
              <Badge tone="warn" title={p.notes.join("\n")}>
                {p.notes.length === 1 ? "1 note" : `${p.notes.length} notes`}
              </Badge>
            )}
          </div>
        </div>
        <div className="mt-0.5 shrink-0">
          <Toggle checked={st.on} disabled={busy} onChange={(v) => onSet(v)} label={`${st.on ? "Disable" : "Enable"} ${label} in ${SCOPE_FILE[scope]}`} />
        </div>
      </div>
      {open && <PluginDetail p={p} scope={scope} explicit={st.explicit} busy={busy} home={home} projectRoot={projectRoot} onClear={() => onSet(null)} />}
    </div>
  );
}

function Line({ k, children }: { k: string; children: ReactNode }) {
  return (
    <div className="flex min-w-0 gap-2 text-[11px] leading-snug">
      <span className="w-16 shrink-0 text-fg-muted">{k}</span>
      <span className="min-w-0 flex-1 break-words text-fg">{children}</span>
    </div>
  );
}

function PluginDetail({
  p,
  scope,
  explicit,
  busy,
  home,
  projectRoot,
  onClear,
}: {
  p: Plugin;
  scope: WriteScope;
  explicit: boolean;
  busy: boolean;
  home: string | undefined;
  projectRoot: string | null;
  onClear: () => void;
}) {
  const openEditor = useOpenEditor();
  const set = PRECEDENCE.filter((s) => p.states[s] !== null);
  const openFile = (path: string, title: string) => openEditor({ path, title, readOnly: true, note: VENDOR_NOTE });
  const installScope = p.scope ?? "user";
  const installProject = p.projectPath ?? projectRoot;
  return (
    <div data-plugin-detail={p.id} className="flex flex-col gap-1 border-b border-border bg-bg-sunken/40 px-3 pt-1.5 pb-2 pl-7">
      <Line k="Id">
        <span className="font-mono">{p.id}</span>
      </Line>
      {p.author && <Line k="Author">{p.author}</Line>}
      {(p.homepage || p.license) && (
        <Line k="About">
          {[p.license, p.homepage].filter(Boolean).join("  ·  ")}
        </Line>
      )}
      <Line k="Enabled">
        {p.enabled ? "on" : "off"} in sessions{projectRoot ? " here" : ""},{" "}
        {p.enabledBy ? `decided by ${SCOPE_FILE[p.enabledBy]}` : `the default (${p.defaultEnabled ? "on" : "off"}): no settings file sets it`}
        {set.length > 1 && <span className="text-fg-muted"> ({set.map((s) => `${SCOPE_TITLE[s]} ${p.states[s] ? "on" : "off"}`).join(", ")})</span>}
      </Line>
      {p.installs.length > 0 && (
        <Line k="Installed">
          {p.installs.map((i, n) => (
            <div key={n}>
              {i.scope ?? "?"} scope{i.projectPath ? ` in ${tildify(i.projectPath, home)}` : ""}
              {i.version ? `, ${shortVersion(i.version)}` : ""}
              {i.lastUpdated ? <span className="text-fg-muted">, updated {relativeTime(Date.parse(i.lastUpdated), Date.now())}</span> : null}
            </div>
          ))}
        </Line>
      )}
      {p.installPath && (
        <Line k="Folder">
          <span className="flex min-w-0 items-center gap-1">
            <span className="min-w-0 truncate font-mono" title={p.installPath}>
              {tildify(p.installPath, home)}
            </span>
            {p.manifestPath && <IconButton icon={FileText} title="Open plugin.json (read only)" className="h-5 w-5" onClick={() => openFile(p.manifestPath!, `${p.name} plugin.json`)} />}
          </span>
        </Line>
      )}
      {p.manifestSource === "marketplace" && <Line k="Manifest">from the marketplace entry (no plugin.json)</Line>}

      {KIND_ORDER.filter((k) => p.contents[k].length > 0).map((kind) => (
        <ContentGroup key={kind} p={p} kind={kind} onOpen={openFile} />
      ))}

      {p.notes.map((n) => (
        <div key={n} className="text-[11px] leading-snug text-warn">
          {n}
        </div>
      ))}

      <div className="mt-1 flex flex-col gap-1">
        <span className="text-[11px] text-fg-muted">Update or uninstall from a terminal:</span>
        <CopyCommand cmd={cliCommand("update", p.id, installScope, installProject)} />
        <CopyCommand cmd={cliCommand("uninstall", p.id, installScope, installProject)} />
      </div>
      {explicit && (
        <div>
          <Button variant="ghost" disabled={busy} onClick={onClear} title={`Remove ${p.id} from enabledPlugins in ${SCOPE_FILE[scope]}`}>
            Clear the {SCOPE_TITLE[scope]} setting
          </Button>
        </div>
      )}
    </div>
  );
}

/** Items shown per kind before "Show all". */
const FOLD_AT = 8;

function ContentGroup({ p, kind, onOpen }: { p: Plugin; kind: keyof PluginContents; onOpen: (path: string, title: string) => void }) {
  const [all, setAll] = useState(false);
  const values = p.contents[kind];
  const folded = values.length > FOLD_AT + 2 && !all;
  return (
    <div data-plugin-kind={kind} className="pt-1">
      <div className="flex items-center gap-1 text-[11px] font-medium text-fg-muted">
        <span>{kindLabel(kind, values.length)}</span>
        {kind === "mcpServers" && (
          <button
            type="button"
            className="ml-auto inline-flex cursor-pointer items-center gap-1 text-[11px] text-accent hover:underline"
            onClick={() => setPrefs({ sidebarSection: "mcps", sidebarCollapsed: false })}
          >
            <Plug size={11} /> Show in MCPs
          </button>
        )}
      </div>
      {typeof values[0] === "string" ? (
        <div className="flex flex-wrap gap-1 pt-0.5">
          {(values as string[]).map((n) => (
            <Badge key={n} className="font-mono">
              {n}
            </Badge>
          ))}
        </div>
      ) : (
        (values as PluginItem[]).slice(0, folded ? FOLD_AT : undefined).map((it) => {
          const inv = invocation(p.namespace, kind, it.name);
          const path = it.path;
          return (
            <div
              key={`${it.name}|${path}`}
              role={path ? "button" : undefined}
              tabIndex={path ? 0 : undefined}
              title={path ?? "Defined inline in the manifest"}
              onClick={path ? () => onOpen(path, `${p.name}: ${it.name}`) : undefined}
              onKeyDown={(e) => {
                if (path && (e.key === "Enter" || e.key === " ")) {
                  e.preventDefault();
                  onOpen(path, `${p.name}: ${it.name}`);
                }
              }}
              className={cx("-mx-1 rounded-ui px-1 py-0.5", path && "cursor-pointer hover:bg-bg-hover")}
            >
              <div className="flex min-w-0 items-baseline gap-1.5">
                <span className="max-w-[65%] shrink-0 truncate text-xs text-fg">{it.name}</span>
                {inv && <span className="min-w-0 truncate font-mono text-[10px] text-fg-muted">{inv}</span>}
              </div>
              {it.description && <div className="line-clamp-1 text-[11px] leading-snug text-fg-muted">{it.description}</div>}
            </div>
          );
        })
      )}
      {folded && (
        <button type="button" className="cursor-pointer pt-0.5 text-[11px] text-accent hover:underline" onClick={() => setAll(true)}>
          Show all {values.length}
        </button>
      )}
    </div>
  );
}

function MissingGroup({ missing, root }: { missing: MissingPlugin[]; root: string | null }) {
  return (
    <div data-plugin-missing>
      <SectionHeader title="Enabled, not installed" count={missing.length} />
      {missing.map((m) => {
        const where = PRECEDENCE.filter((s) => m.states[s] === true);
        // A project's settings are shared: install it for that project; user settings install at user scope.
        const scope = where.includes("user") ? "user" : where.includes("local") ? "local" : "project";
        return (
          <div key={m.id} className="px-3 py-1.5">
            <div className="truncate font-mono text-xs text-fg">{m.id}</div>
            <div className="pb-1 text-[11px] text-fg-muted">Enabled in {where.map((s) => SCOPE_FILE[s]).join(", ")}, but not installed here.</div>
            <CopyCommand cmd={cliCommand("install", m.id, scope, root)} />
          </div>
        );
      })}
    </div>
  );
}

function MarketplaceRow({ m, home }: { m: PluginMarketplace; home: string | undefined }) {
  const updated = m.lastUpdated ? Date.parse(m.lastUpdated) : NaN;
  return (
    <Row
      title={m.name}
      subtitle={<span className="font-mono">{sourceLabel(m, home)}</span>}
      tooltip={[m.installLocation && `Location: ${m.installLocation}`, !Number.isNaN(updated) && `Fetched ${new Date(updated).toLocaleString()}`].filter(Boolean).join("\n") || undefined}
      extra={
        <>
          <Badge>{m.installed} installed</Badge>
          {m.autoUpdate === true && <Badge tone="ok">auto-update</Badge>}
          {!m.known && <Badge tone="warn" title="Declared in settings, not fetched yet; Claude Code clones it at the next session start">not fetched</Badge>}
          {m.declaredIn.map((s) => (
            <Badge key={s} title={`extraKnownMarketplaces in ${SCOPE_FILE[s]}`}>
              {SCOPE_TITLE[s]}
            </Badge>
          ))}
          {!Number.isNaN(updated) && <Badge title={new Date(updated).toLocaleString()}>{relativeTime(updated, Date.now())}</Badge>}
        </>
      }
    />
  );
}

function CopyCommand({ cmd }: { cmd: string }) {
  const toast = useToast();
  const copy = () => {
    if (!navigator.clipboard) {
      toast.error("Clipboard is not available");
      return;
    }
    navigator.clipboard.writeText(cmd).then(
      () => toast.info("Copied"),
      (e) => toast.error(e, "Could not copy"),
    );
  };
  return (
    <div data-copy-command className="flex min-w-0 items-center gap-1 rounded-ui border border-border bg-bg-sunken py-0.5 pr-0.5 pl-1.5">
      <code className="min-w-0 flex-1 font-mono text-[11px] wrap-anywhere text-fg">
        {cmd}
      </code>
      <IconButton icon={Copy} title="Copy command" className="h-5 w-5" onClick={copy} />
    </div>
  );
}
