// Dev-only UI driver hook. src-tauri/src/driver.rs evals
// window.__kanseiDriverRun(id, code) for each line sent to the KANSEI_DRIVER
// socket; the code runs as an async function body with `t` bound to the
// helpers below and the JSON result is handed back through driver_result.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { activity as activityIpc, hookEvents as hookEventsIpc, pty, files, memory, mcp, plugins as pluginsIpc, projects as projectsIpc, sessions as sessionsIpc, project as projectIpc, workspace as workspaceIpc, board as boardIpc, schedule as scheduleIpc } from "../lib/ipc";
import { projectAtom, refreshProject } from "./project";
import * as terminals from "./terminals";
import * as tabs from "./tabs";
import { getPaths, store } from "./store";
import { activityAtom, tabActivity } from "./activity";
import { claudeCommandAtom, prefsAtom, refreshClaudeCommand, savePrefs, setPrefs, spawnCommand } from "./prefs";
import { overlayAtom, toastsAtom } from "../lib/overlay";
import { dismissOverlay } from "./keyboard";
import { activeThemeAtom, applyNow, omarchyAtom } from "./theme/apply";
import * as projectActions from "../panels/projects/actions";
import { sessionsProjectFilterAtom } from "../panels/sessions/model";
import * as workspaces from "../panels/projects/workspaceStore";
import * as workspaceModel from "../panels/projects/workspace";
import * as boardModel from "../panels/board/model";
import * as boardActions from "../panels/board/actions";
import * as calendarModel from "../panels/calendar/model";
import * as calendarActions from "../panels/calendar/actions";
import { closePalette, commandsNow, openPalette } from "./palette";
import { focusedPaneAtom, rightKey, setRatio, splitAtom, splitWith, toggleSplit, unsplit } from "./split";
import { rank, score } from "./palette/fuzzy";
import { search as searchIpc } from "../lib/ipc";
import { indexStatusAtom, indexingAtom, refreshIndex } from "../panels/sessions/search";
import { formatTokens, loadUsage, usageDaysAtom, usageStatusAtom } from "../panels/calendar/usage";
import { breakdownLoadingAtom, breakdownsAtom, loadBreakdown } from "../panels/sessions/breakdown";
import { modelRows, outputSplit, sessionSplit, shortModel, sumModels } from "../panels/shared/models";
import { ACCENT_NAMES, accentFor, accentVar, tabAccent, tabProject } from "./accents";
import { accentOfAtom, activeAccentAtom } from "./accentState";
import { checkAll as mcpCheckAll, checkServers as mcpCheckServers, checkingAtom as mcpCheckingAtom, failedCountAtom as mcpFailedCountAtom, healthAtom as mcpHealthAtom } from "../panels/mcps/health";
import { mcpHealth as mcpHealthIpc } from "../lib/ipc";
import { graphAtom as memoryGraphAtom, graphLoadingAtom as memoryGraphLoadingAtom, reload as memoryGraphReload } from "../panels/memory/graphState";
import { activeProject as scratchActiveProject, clearDraft as scratchClearDraft, closeScratch, flushDraft as scratchFlush, insertRefs as scratchInsertRefs, openScratch, pickDraft as scratchPickDraft, requestClear as scratchRequestClear, scratchKeyAtom, scratchOpenAtom, scratchTextAtom, sendDraft as scratchSendDraft, setText as scratchSetText, toggleScratch } from "./scratchState";
import { clampScratchHeight, draftPath as scratchDraftPath, encodeKey as scratchEncodeKey, frameDraft as scratchFrameDraft, refFor as scratchRefFor } from "./scratch";
import { scratch as scratchIpc } from "../lib/ipc";
import { clearLinkHover, hoverLink, linkHoverAtom, openLink } from "./terminalLinks";
import { describeLink, fileTarget, stripLine } from "./links";
import { activeKeyAtom, tabsAtom } from "./tabState";
import { parseTabEntry, sessionUpdates, spawnArgs, tabEntry, withResume } from "./resume";
import { hasMcpFlag, hasSettingsFlag, isConfined, sessionArgs, sessionFiles } from "./hooks";
import { argsFromForm, formFromArgs, launchChips, recallLaunch, splitArgs, worktreeOf, type LaunchForm } from "./launch";
import { launchSheetHandle, openLaunchSheet } from "./LaunchSheet";
import * as permissionsModel from "../panels/settings/permissions";
import { fileFor as permissionsFileFor, loadFile as permissionsLoadFile, loadSources as permissionsLoadSources, saveFile as permissionsSaveFile } from "../panels/settings/permissionsFiles";
import { context as contextIpc } from "../lib/ipc";
import { openContextSheet } from "../panels/context/ContextSheet";
import * as contextModel from "../panels/context/model";
import { closeFind, findAtom, findSnapshot, findStep, findTargetKey, openFind, setFindFlag, setFindQuery } from "./findState";
import { counterText as findCounterText, matchColors as findMatchColors, queryError as findQueryError } from "./find";
import * as pluginsModel from "../panels/plugins/model";
import { areaVersionsAtom, lastAreaChange, nextAreaChange, reconfigure as watchReconfigure, refreshWatchStatus, reloadsRun, watchStatusAtom } from "./watch";
import { watch as watchIpc, type WatchArea } from "../lib/ipc";
import { focusAtom as pluginsFocusAtom, loadPlugins, reportAtom as pluginsReportAtom, setEnabled as pluginsSetEnabled, showPlugin } from "../panels/plugins/state";
import * as canvasState from "../canvas/state";
import * as canvasModel from "../canvas/model";
import { canvas as canvasIpc } from "../lib/ipc";
import { graphHash as memoryGraphHash, layout as memoryGraphLayout, layoutCached as memoryGraphLayoutCached } from "../panels/memory/graph";

declare global {
  interface Window {
    __kansei?: Record<string, unknown>;
    __kanseiDriverRun?: (id: number, code: string) => Promise<void>;
  }
}

export function installDriver() {
  if (!import.meta.env.DEV) return;
  /** A media card's body (the expanded one when there is one) and its player, in the active tab's pane. */
  const mediaCard = (cardId: string) => {
    const id = CSS.escape(cardId);
    const body = document.querySelector<HTMLElement>(`[data-canvas-expanded="${id}"] [data-canvas-media]`) ?? document.querySelector<HTMLElement>(`[data-canvas-card="${id}"] [data-canvas-media]`);
    if (!body) throw new Error(`no media card ${cardId} in the pane`);
    return { body, el: body.querySelector<HTMLMediaElement>("audio, video") };
  };
  const mediaState = (cardId: string) => {
    const { body, el } = mediaCard(cardId);
    const error = body.querySelector<HTMLElement>("[data-canvas-media-error]")?.dataset.canvasMediaError;
    return {
      state: el ? (el.ended ? "ended" : el.paused ? "paused" : "playing") : (body.dataset.canvasMedia as "idle" | "error" | "missing"),
      currentTime: el?.currentTime ?? 0,
      duration: el && Number.isFinite(el.duration) ? el.duration : null,
      ...(error === undefined ? {} : { error }),
    };
  };
  const helpers = {
    tabs,
    store,
    prefsAtom,
    savePrefs,
    setPrefs,
    /** Resolved Claude command (atom), its refresh, and the tab command -> executable mapping used at spawn. */
    claude: { claudeCommandAtom, refreshClaudeCommand, spawnCommand },
    overlayAtom,
    toastsAtom,
    dismissOverlay,
    invoke,
    listen,
    ipc: { activity: activityIpc, hookEvents: hookEventsIpc, pty, files, memory, mcp, mcpHealth: mcpHealthIpc, plugins: pluginsIpc, projects: projectsIpc, sessions: sessionsIpc, project: projectIpc, workspace: workspaceIpc, board: boardIpc, schedule: scheduleIpc, canvas: canvasIpc },
    /**
     * Board atoms and pure helpers (boardConfigAtom, snapshotAtom, ghStatusAtom, laneGroups, areaProject...) and its
     * actions (configureBoard, disconnectBoard, refreshBoard, setItemField: writes to GitHub).
     */
    board: { ...boardModel, ...boardActions },
    /** Calendar atoms and helpers (scheduleAtom, todayAtom, weekGrid, monthGrid, dayPlan...) and loadSchedule / saveSchedule. */
    calendar: { ...calendarModel, ...calendarActions },
    project: { projectAtom, refreshProject },
    /** Theme: what is applied (source, name, palette, effects), the live Omarchy theme, and a forced re-apply. */
    theme: { activeThemeAtom, applyNow, omarchyAtom },
    /** Projects panel pin / hide helpers (addProjectWithPicker opens a native dialog). */
    projects: projectActions,
    sessionsProjectFilterAtom,
    /** Workspace trees and registry (treeAtom, registryAtom, scanWorkspaces, saveEntry, saveRelated) and the pure helpers. */
    workspaces,
    workspaceModel,
    terminals,
    /**
     * Command palette: open / close it, every command right now (buildCommands(), live store; run() not
     * serializable), the fuzzy score and the ranking (rank(commands, query, recent)).
     */
    palette: { openPalette, closePalette, buildCommands: commandsNow, score, rank },
    /**
     * Session search: query({ query, limit }) -> SearchHit[]; refresh() runs search_index_refresh through the
     * panel's shared state (IndexStatus); the status and indexing atoms.
     */
    search: { query: searchIpc.query, refresh: refreshIndex, indexStatusAtom, indexingAtom },
    /**
     * Usage: loadUsage(from, to) runs usage_refresh then usage_days and resolves to { status, days }
     * (debounced 250 ms); usageDaysAtom (Map by date), usageStatusAtom, formatTokens.
     */
    usage: { usageDaysAtom, usageStatusAtom, loadUsage, formatTokens },
    /**
     * Model breakdown: load(sessionId, transcriptBytes, force?) -> SessionBreakdown (session_breakdown, cached by id),
     * breakdownsAtom (id -> { bytes, at, data }), loadingAtom (ids being read), and the pure helpers shortModel(id),
     * modelRows(models, subagentModels), sumModels(days), outputSplit(total, subagents), sessionSplit(breakdown).
     */
    breakdown: { load: loadBreakdown, breakdownsAtom, loadingAtom: breakdownLoadingAtom, shortModel, modelRows, sumModels, outputSplit, sessionSplit },
    /**
     * Split terminal: splitAtom ({ right: tab key | null, ratio }), splitWith(key), unsplit(), toggleSplit(),
     * setRatio(r) (clamped 0.3..0.7), rightKey() (the valid right tab or null), focusedPaneAtom.
     */
    split: { splitAtom, splitWith, unsplit, toggleSplit, setRatio, rightKey, focusedPaneAtom },
    /**
     * Project accents: accentFor(path, registry), tabProject(cwd, tree), ACCENT_NAMES, plus accentVar(name),
     * tabAccent(cwd, tree, registry), accentOfAtom (cwd -> accent from the live tree and registry) and
     * activeAccentAtom (the active tab's, null with the pref off).
     */
    accents: { accentFor, tabProject, ACCENT_NAMES, accentVar, tabAccent, accentOfAtom, activeAccentAtom },
    /** Tab status and context: activityAtom (per pty pid, after the idle-after-busy rule) and tabActivity(tab). */
    activity: { activityAtom, tabActivity },
    /**
     * MCP health: healthAtom (key -> McpHealth), checkAll() (user, plugin, connector and the active project's servers),
     * checkServers(targets), checkingAtom (keys in flight), failedCountAtom (fresh failed and timeout results).
     */
    mcpHealth: { healthAtom: mcpHealthAtom, checkAll: mcpCheckAll, checkServers: mcpCheckServers, checkingAtom: mcpCheckingAtom, failedCountAtom: mcpFailedCountAtom },
    /**
     * Memory graph: graphAtom (the last memory_graph result, null until loaded), layout(graph, seed, iterations?)
     * (pure, 0..1 positions per node id), reload() (memory_graph again), plus layoutCached(graph) ({ hash, positions,
     * ms }: what the panel draws, cached by graphHash) and loadingAtom.
     */
    memoryGraph: { graphAtom: memoryGraphAtom, layout: memoryGraphLayout, reload: memoryGraphReload, layoutCached: memoryGraphLayoutCached, graphHash: memoryGraphHash, loadingAtom: memoryGraphLoadingAtom },
    /**
     * Prompt scratchpad: openAtom (prefs.scratchOpen), textAtom, keyAtom ({ key, project, explicit } | null),
     * sendDraft("submit" | "paste") (false with a toast when the tab cannot receive), setText(text) (saved after
     * 400 ms), toggle(); also open(), close(), flush() (write the pending draft now), clear(), requestClear(),
     * insertRefs(paths, pos?), pickDraft(key, project), activeProject(), list() (scratch_list), and the pure
     * encodeKey, draftPath, refFor, frameDraft, clampHeight(h, column).
     */
    scratch: {
      openAtom: scratchOpenAtom,
      textAtom: scratchTextAtom,
      keyAtom: scratchKeyAtom,
      sendDraft: scratchSendDraft,
      setText: scratchSetText,
      toggle: toggleScratch,
      open: openScratch,
      close: closeScratch,
      flush: scratchFlush,
      clear: scratchClearDraft,
      requestClear: scratchRequestClear,
      insertRefs: scratchInsertRefs,
      pickDraft: scratchPickDraft,
      activeProject: scratchActiveProject,
      list: scratchIpc.list,
      encodeKey: scratchEncodeKey,
      draftPath: scratchDraftPath,
      refFor: scratchRefFor,
      frameDraft: scratchFrameDraft,
      clampHeight: clampScratchHeight,
    },
    /**
     * Terminal links: strip(pane?) is the link strip's text in a pane ("left" default, "right", or a tab key; null
     * while hidden); hover(uri, visible?, pane?) shows the strip as a pointer over that link would; leave();
     * print(uri, text, pane?) writes an OSC 8 link into the pane's xterm display (not its pty); open(uri, { ctrl, pane })
     * runs the click path and resolves to "browser" | "editor" | "manager" | "missing" | "refused" | "busy" |
     * "error" (http, https and mailto really open the browser, a file link the editor sheet does not show really
     * opens the file manager); check(path, cwd?) is fs_link_check; describe / fileTarget are the pure helpers; hoverAtom.
     */
    links: {
      hoverAtom: linkHoverAtom,
      paneKey(pane?: string): string | null {
        if (!pane || pane === "left") return store.get(activeKeyAtom);
        if (pane === "right") return rightKey();
        return pane;
      },
      strip(pane?: string): string | null {
        const key = this.paneKey(pane);
        const h = store.get(linkHoverAtom);
        if (!key || !h || h.key !== key) return null;
        const el = document.querySelector(`[data-link-strip][data-tab="${CSS.escape(key)}"]`);
        return el ? stripLine(h.strip) : null;
      },
      async hover(uri: string, visible: string | null = null, pane?: string) {
        const key = this.paneKey(pane);
        if (!key) throw new Error("no tab in that pane");
        hoverLink(key, terminals.getEntry(key)?.term ?? null, uri, visible);
        // The check waits 150 ms for the pointer to rest, then reads the file.
        await new Promise((r) => setTimeout(r, 400));
        return this.strip(pane);
      },
      leave: clearLinkHover,
      print(uri: string, text: string, pane?: string) {
        const key = this.paneKey(pane);
        const term = key ? terminals.getEntry(key)?.term : null;
        if (!term) throw new Error("no terminal in that pane");
        term.write(`\r\n\x1b]8;;${uri}\x07${text}\x1b]8;;\x07\r\n`);
        return true;
      },
      open(uri: string, mods?: { ctrl?: boolean; pane?: string }) {
        return openLink(this.paneKey(mods?.pane), uri, { ctrlKey: !!mods?.ctrl });
      },
      check: files.linkCheck,
      describe: describeLink,
      fileTarget,
    },
    /**
     * Resume on restart: tabSessions() ({ key, title, command, args, sessionId, resumeSession, pid } per tab),
     * resumable({ sessionId, cwd }) (session_resumable), the pure withResume(args, id), spawnArgs(args, id, ok),
     * parseTabEntry, tabEntry, sessionUpdates(tabs, list), and spawnedArgs(key) (the args the tab's last pty spawn
     * used, so a restored tab shows whether it got --resume; undefined before its first spawn).
     */
    resume: {
      tabSessions: () =>
        store.get(tabsAtom).map((x) => ({ key: x.key, title: x.title, command: x.command, args: x.args, sessionId: x.sessionId, resumeSession: x.resumeSession, pid: x.pid })),
      resumable: sessionsIpc.resumable,
      spawnedArgs: terminals.spawnedArgs,
      withResume,
      spawnArgs,
      parseTabEntry,
      tabEntry,
      sessionUpdates,
    },
    /**
     * Launch options (New tab with options): open({ cwd?, title?, ...form fields }) opens the sheet (refuses while
     * another overlay is open), applies the fields and returns state(); state() is the open sheet's
     * { folder, form, fallbackName, args, error } or null; set(patch), setFolder(path), reset() and start() (returns
     * the new tab key, or null when the form has an error) act on it. tabs() lists each tab's { key, title, cwd,
     * args, chips, railChips (the rail's data-tab-chips), spawnedArgs }; chips(key) is launchChips of its args.
     * memory() is prefs.launchMemory; argsFromForm, formFromArgs, launchChips, splitArgs, recallLaunch and
     * worktreeOf are the pure rules.
     */
    launch: {
      open: async (a: { cwd?: string; title?: string } & Partial<LaunchForm> = {}) => {
        const { cwd, title, ...form } = a;
        const ok = await openLaunchSheet({ cwd, title });
        if (!ok) return null;
        for (let i = 0; i < 50 && !launchSheetHandle(); i++) await new Promise((r) => setTimeout(r, 20));
        const h = launchSheetHandle();
        if (!h) return null;
        if (Object.keys(form).length) {
          h.set(form);
          await new Promise((r) => setTimeout(r, 50));
        }
        return h.state();
      },
      state: () => launchSheetHandle()?.state() ?? null,
      set: async (patch: Partial<LaunchForm>) => {
        launchSheetHandle()?.set(patch);
        await new Promise((r) => setTimeout(r, 50));
        return launchSheetHandle()?.state() ?? null;
      },
      setFolder: async (folder: string) => {
        launchSheetHandle()?.setFolder(folder);
        await new Promise((r) => setTimeout(r, 50));
        return launchSheetHandle()?.state() ?? null;
      },
      reset: async () => {
        launchSheetHandle()?.reset();
        await new Promise((r) => setTimeout(r, 50));
        return launchSheetHandle()?.state() ?? null;
      },
      start: () => launchSheetHandle()?.start() ?? null,
      tabs: () =>
        store.get(tabsAtom).map((x) => ({
          key: x.key,
          title: x.title,
          cwd: x.cwd,
          args: x.args,
          chips: x.command === "claude" ? launchChips(x.args) : [],
          railChips: document.querySelector(`[data-tab-key="${x.key}"] [data-tab-chips]`)?.getAttribute("data-tab-chips")?.split(",") ?? [],
          spawnedArgs: terminals.spawnedArgs(x.key),
        })),
      chips: (key: string) => {
        const x = store.get(tabsAtom).find((t) => t.key === key);
        return x ? launchChips(x.args) : null;
      },
      memory: () => store.get(prefsAtom).launchMemory,
      argsFromForm,
      formFromArgs,
      launchChips,
      splitArgs,
      recallLaunch,
      worktreeOf,
    },
    /**
     * Hook events: sources() lists each tab ({ key, title, pid, source: "hooks" | "poll" | null, events, lastEvent,
     * lastEventAt, status, waitingFor, hooked }) joined with hook_events_status by pid (source null for a tab without a
     * live pty; hooked = the last spawn's args carry a settings file with Kansei's hook events, tools = they carry the
     * canvas tools); status() and info() are the raw commands (hook_events_status, hook_events_info). preview(args = [],
     * command = "claude") resolves { args, hookEvents }: what a tab with these args would be started with now (prefs and
     * files as they are; no --resume), without starting one. sessionArgs, sessionFiles(dataDir), hasSettingsFlag,
     * hasMcpFlag and isConfined are the pure rules.
     */
    /**
     * File watching (CONTRACT.md "File watching"): status() runs watch_status (and updates statusAtom); counts() is the
     * events per area since start; next(area, timeoutMs = 5000) resolves { area, at } with the next event for the area,
     * or null after the timeout; last(area) the epoch ms of its last event; reconfigure() sends watch_configure again;
     * reloads() the reloads actually run (not events received) by area and by panel ("sessions:sessions",
     * "projects:sessions", "calendar:sessions"), counted where the gate ran the reload.
     */
    watch: {
      status: async () => (await refreshWatchStatus()) ?? watchIpc.status(),
      statusAtom: watchStatusAtom,
      versionsAtom: areaVersionsAtom,
      counts: () => ({ ...store.get(areaVersionsAtom) }),
      next: (area: WatchArea, timeoutMs = 5000) => nextAreaChange(area, timeoutMs),
      last: (area: WatchArea) => lastAreaChange(area),
      reconfigure: () => watchReconfigure(true).then(() => store.get(watchStatusAtom)),
      reloads: () => reloadsRun(),
    },
    hooks: {
      sources: async () => {
        const live = await hookEventsIpc.status();
        const f = sessionFiles((await getPaths()).appData);
        return store.get(tabsAtom).map((x) => {
          const s = live.find((l) => l.pid === x.pid);
          const spawned = terminals.spawnedArgs(x.key) ?? [];
          return {
            key: x.key,
            title: x.title,
            pid: x.pid,
            source: s?.source ?? null,
            events: s?.events ?? 0,
            lastEvent: s?.lastEvent ?? null,
            lastEventAt: s?.lastEventAt ?? 0,
            status: s?.status ?? null,
            waitingFor: s?.waitingFor ?? null,
            hooked: spawned.includes(f.hooks) || spawned.includes(f.canvasHooks),
            tools: spawned.includes(f.mcp),
          };
        });
      },
      status: hookEventsIpc.status,
      info: hookEventsIpc.info,
      preview: (args: string[] = [], command = "claude") => terminals.wiredArgs(command, args),
      sessionArgs,
      sessionFiles,
      hasSettingsFlag,
      hasMcpFlag,
      isConfined,
    },
    /**
     * Permissions editor: the pure model (parseRule, validateRule(rule, list, scope), readPermissions, applyPermissions,
     * addRule, removeRule, moveRule, crossListDuplicates, mergeEffective(sources), effectiveMode(sources),
     * filterEffective, covers, MODES...) plus the file side: fileFor(scope, root), loadFile(scope, root) ->
     * { path, draft, snapshot }, loadSources(root) -> { sources, errors }, saveFile(path, draft, snapshot, force?).
     */
    permissions: {
      ...permissionsModel,
      fileFor: permissionsFileFor,
      loadFile: permissionsLoadFile,
      loadSources: permissionsLoadSources,
      saveFile: permissionsSaveFile,
      effective: async (root: string | null) => {
        const { sources, errors } = await permissionsLoadSources(root);
        return { rules: permissionsModel.mergeEffective(sources), mode: permissionsModel.effectiveMode(sources), errors };
      },
    },
    /**
     * Session context: stack(cwd) (context_stack: ContextItem[] in load order), read(cwd, path) (context_read),
     * open(cwd) (the sheet; false while another overlay is open), and the pure sortItems, totals, estimateTokens,
     * aboutTokens, barPercent, maxLoaded, kindLabel, sectionOf.
     */
    context: { stack: contextIpc.stack, read: contextIpc.read, open: openContextSheet, ...contextModel },
    /**
     * Find in terminal: open(key?) (the bar on the focused pane's tab by default; false with a toast without a tab),
     * close(key?), query(q, key?) (type into the bar: sets the query and searches as typing does), flag("caseSensitive" |
     * "regex", on, key?), next(key?), prev(key?), state(key?) ({ key, open, query, caseSensitive, regex, results,
     * counter, tone }: the model, with the counter text the bar renders), counter(key?) (the counter as rendered in the
     * DOM, null without a bar), run(q, flags?, key?) (open, set the flags and query, wait for the 200 ms addon refresh,
     * return state()), targetKey(), findAtom, and the pure counterText, queryError, matchColors.
     */
    find: {
      findAtom,
      targetKey: findTargetKey,
      open: (key?: string) => openFind(key ?? findTargetKey()),
      close: (key?: string) => closeFind(key ?? findTargetKey()),
      query: (q: string, key?: string) => {
        const k = key ?? findTargetKey();
        if (k) setFindQuery(k, q);
        return findSnapshot(k);
      },
      flag: (name: "caseSensitive" | "regex", on: boolean, key?: string) => {
        const k = key ?? findTargetKey();
        if (k) setFindFlag(k, name, on);
        return findSnapshot(k);
      },
      next: (key?: string) => {
        const k = key ?? findTargetKey();
        if (k) findStep(k, 1);
        return findSnapshot(k);
      },
      prev: (key?: string) => {
        const k = key ?? findTargetKey();
        if (k) findStep(k, -1);
        return findSnapshot(k);
      },
      state: (key?: string) => findSnapshot(key ?? findTargetKey()),
      counter: (key?: string) => {
        const k = key ?? findTargetKey();
        if (!k) return null;
        return document.querySelector(`[data-find-bar="${CSS.escape(k)}"] [data-find-counter]`)?.textContent ?? null;
      },
      run: async (q: string, flags: { caseSensitive?: boolean; regex?: boolean } = {}, key?: string) => {
        const k = key ?? findTargetKey();
        if (!k || !openFind(k)) return null;
        if (flags.caseSensitive !== undefined) setFindFlag(k, "caseSensitive", flags.caseSensitive);
        if (flags.regex !== undefined) setFindFlag(k, "regex", flags.regex);
        setFindQuery(k, q);
        await new Promise((r) => setTimeout(r, 250));
        return findSnapshot(k);
      },
      counterText: findCounterText,
      queryError: findQueryError,
      matchColors: findMatchColors,
    },
    /**
     * Plugins: load(project?) runs plugins_list and stores it in reportAtom; show(id) opens the panel on a plugin
     * (focusAtom); setEnabled(path, id, true | false | null) writes enabledPlugins in that settings file (null
     * removes the entry), so point it at a throwaway project's settings in live checks; model is the pure helpers
     * (groupByMarketplace, searchPlugins, switchState, applyEnabled, cliCommand, contentSummary, sourceLabel).
     */
    plugins: { load: loadPlugins, show: showPlugin, setEnabled: pluginsSetEnabled, reportAtom: pluginsReportAtom, focusAtom: pluginsFocusAtom, model: pluginsModel },
    /**
     * Canvas: cardsAtom (canvas id -> cards, newest first), openAtom (the active tab's pane), unseenAtom (canvas id ->
     * count), expandedAtom (canvas id -> card id), freshAtom (canvas id -> true while a card that arrived under an
     * expanded one has not been looked at), errorsAtom (canvas id -> why its last read failed); toggle(), open(), close(); canvasId() of the active tab; list(id?)
     * (canvas_list); expand(cardId | null); remove(cardId); clear() (no question), requestClear() (the header's question);
     * copy(cardId, "image" | "source" | "path", for a chart "png" | "csv" | "json", for a document "text", for a page "source") (the card's first action by default; false when it failed or the card does
     * not offer it); render(cardId) draws a card that asks first ("Render it"), approvedAtom (card id -> true) the ones
     * drawn that way; path(cardId) (canvas_path); url(cardId) the kcanvas URL; reload() reads the cards again (as Retry); model is the pure rules.
     * chart(cardId) the chart's parsed spec, or { error }; text(cardId) the stored text, or { error }.
     * openPage(cardId) and closePage(cardId) a page card's own window (false when refused); pages() card id -> { status: "opening" | "open" | "closed", reason? },
     * without the closed ones that have no reason. popout(cardId) opens or focuses the card's own window (false when refused).
     * Media: play(cardId, { muted }) presses Play, or goes on with a paused player (muted: no sound from the start); seek(cardId, seconds);
     * media(cardId) -> { state: "idle" | "playing" | "paused" | "ended" | "error" | "missing", currentTime, duration, error? } of the card in the pane. All act on the active tab's canvas.
     */
    canvas: {
      cardsAtom: canvasState.cardsAtom,
      openAtom: canvasState.canvasOpenAtom,
      unseenAtom: canvasState.unseenAtom,
      expandedAtom: canvasState.expandedAtom,
      freshAtom: canvasState.freshAtom,
      errorsAtom: canvasState.errorsAtom,
      approvedAtom: canvasState.approvedAtom,
      render: canvasState.approveCard,
      toggle: canvasState.toggleCanvas,
      open: canvasState.openCanvas,
      close: canvasState.closeCanvas,
      canvasId: () => store.get(canvasState.canvasIdAtom),
      list: async (id: string | null = store.get(canvasState.canvasIdAtom)) => (id ? canvasIpc.list(id) : []),
      expand: (cardId: string | null) => canvasState.expandCard(cardId),
      remove: (cardId: string) => canvasState.removeCard(cardId),
      clear: () => canvasState.clearCanvas(),
      requestClear: canvasState.requestClear,
      copy: async (cardId: string, action?: canvasModel.CopyAction["id"]) => {
        const id = store.get(canvasState.canvasIdAtom);
        const card = id ? store.get(canvasState.cardsAtom)[id]?.find((c) => c.id === cardId) : undefined;
        if (!id || !card) throw new Error(`no card ${cardId} in the active tab's canvas`);
        return canvasState.copyCard(card, id, action);
      },
      chart: async (cardId: string) => {
        const id = store.get(canvasState.canvasIdAtom);
        if (!id) return { error: "no tab open" };
        const r = await canvasState.loadChart(id, cardId);
        return r.ok ? r.spec : { error: r.error };
      },
      text: async (cardId: string) => {
        const id = store.get(canvasState.canvasIdAtom);
        if (!id) return { error: "no tab open" };
        const r = await canvasState.loadText(id, cardId);
        return "text" in r ? r.text : r;
      },
      openPage: async (cardId: string) => {
        const id = store.get(canvasState.canvasIdAtom);
        return id ? canvasState.openPage(cardId, id) : false;
      },
      closePage: async (cardId: string) => {
        const id = store.get(canvasState.canvasIdAtom);
        return id ? canvasState.closePage(cardId, id) : false;
      },
      pages: () => store.get(canvasState.pagesAtom),
      popout: async (cardId: string) => {
        const id = store.get(canvasState.canvasIdAtom);
        return id ? canvasState.popoutCard(cardId, id) : false;
      },
      play: async (cardId: string, { muted = false }: { muted?: boolean } = {}) => {
        const there = mediaCard(cardId);
        if (there.el) {
          there.el.muted = muted;
          await there.el.play();
          return mediaState(cardId);
        }
        const button = there.body.querySelector<HTMLButtonElement>("[data-canvas-play]");
        if (!button || button.disabled) throw new Error(`card ${cardId} has no Play button to press (${there.body.dataset.canvasMedia})`);
        // The player comes once Rust has given the address. An observer runs right after it is added, before it loads anything.
        await new Promise<void>((resolve) => {
          const done = () => {
            observer.disconnect();
            clearTimeout(timer);
            resolve();
          };
          const observer = new MutationObserver(() => {
            const { body, el } = mediaCard(cardId);
            if (el) el.muted = muted;
            if (el || body.dataset.canvasMedia !== "idle") done();
          });
          const timer = setTimeout(done, 5000);
          observer.observe(there.body.closest("article")!, { childList: true, subtree: true, attributes: true, attributeFilter: ["data-canvas-media"] });
          button.click();
        });
        return mediaState(cardId);
      },
      seek: (cardId: string, seconds: number) => {
        const { el } = mediaCard(cardId);
        if (!el) throw new Error(`card ${cardId} is not playing`);
        el.currentTime = seconds;
        return mediaState(cardId);
      },
      media: mediaState,
      path: async (cardId: string) => {
        const id = store.get(canvasState.canvasIdAtom);
        return id ? canvasIpc.path(id, cardId) : null;
      },
      url: (cardId: string) => {
        const id = store.get(canvasState.canvasIdAtom);
        return id ? canvasIpc.url(id, cardId) : null;
      },
      reload: async () => {
        const id = store.get(canvasState.canvasIdAtom);
        if (id) await canvasState.loadCards(id);
      },
      model: canvasModel,
    },
    /** querySelector that throws a readable error when nothing matches. */
    q(sel: string): HTMLElement {
      const el = document.querySelector<HTMLElement>(sel);
      if (!el) throw new Error(`no element for ${sel}`);
      return el;
    },
    /** First element whose trimmed text equals or contains `text`. */
    byText(text: string, sel = "button, a, [role=button], [role=tab], label, span, div"): HTMLElement {
      const els = Array.from(document.querySelectorAll<HTMLElement>(sel));
      const exact = els.find((e) => e.textContent?.trim() === text);
      const found = exact ?? els.find((e) => e.textContent?.includes(text) && e.children.length === 0);
      if (!found) throw new Error(`no element with text ${JSON.stringify(text)}`);
      return found;
    },
    sleep: (ms: number) => new Promise((r) => setTimeout(r, ms)),
    text: (sel = "#root") => document.querySelector(sel)?.textContent ?? null,
    toasts: () => store.get(toastsAtom).map((t) => `${t.kind}: ${t.text}`),
  };
  window.__kansei = helpers;
  window.__kanseiDriverRun = async (id, code) => {
    let result: unknown;
    try {
      const fn = new Function("t", `return (async () => { ${code} })();`) as (t: typeof helpers) => Promise<unknown>;
      result = await fn(helpers);
    } catch (e) {
      result = { __error: e instanceof Error ? `${e.name}: ${e.message}` : String(e) };
    }
    let json: string;
    try {
      json = JSON.stringify(result ?? null) ?? "null";
    } catch {
      json = JSON.stringify(String(result));
    }
    await invoke("driver_result", { id, result: json });
  };
}
