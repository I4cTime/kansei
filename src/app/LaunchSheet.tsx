// "New tab with options" (CONTRACT.md "Launch options"): a small keyboard-first
// sheet that starts a Claude tab with a model, permission mode, effort, worktree
// and extra arguments. The rules live in launch.ts; this file is the sheet and
// its opener. Opened from the caret next to + in the tab rail, the palette,
// Ctrl+Shift+N and the Projects row's "Open with options".
import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { Sheet, openSheet } from "../panels/shared/Sheet";
import { tildify } from "../panels/shared/paths";
import { Button, Select, TextInput, cx } from "../panels/ui";
import {
  DEFAULT_FORM,
  EFFORT_LEVELS,
  MODEL_ALIASES,
  OTHER,
  PERMISSION_MODES,
  argsFromForm,
  generatedWorktreeName,
  joinArgs,
  recallLaunch,
  rememberLaunch,
  type LaunchForm,
} from "./launch";
import { CLAUDE, prefsAtom, setPrefs } from "./prefs";
import { getPaths, store, toastError } from "./store";
import { activeKeyAtom, activeTabAtom } from "./tabState";
import { focusTerminal } from "./terminals";
import { overlayAtom } from "../lib/overlay";
import { openTab } from "./tabs";

/** Labels for the permission modes; the preview line shows the raw value. */
const MODE_LABEL: Record<string, string> = {
  plan: "Plan",
  acceptEdits: "Accept edits",
  auto: "Auto",
  dontAsk: "Don't ask",
  bypassPermissions: "Bypass",
  manual: "Manual",
};

/** What the dev driver can do with the open sheet (t.launch). */
export type LaunchSheetHandle = {
  state: () => { folder: string; form: LaunchForm; fallbackName: string; args: string[] | null; error: string | null };
  set: (patch: Partial<LaunchForm>) => void;
  setFolder: (folder: string) => void;
  reset: () => void;
  start: () => string | null;
};

let live: LaunchSheetHandle | null = null;
/** The open sheet's handle, or null (dev driver only). */
export function launchSheetHandle(): LaunchSheetHandle | null {
  return live;
}

/**
 * Open the sheet for `cwd` (default: the active tab's folder, else home). A
 * Projects row passes its folder and label; the label becomes the tab title.
 * Returns false when another overlay is open.
 */
export async function openLaunchSheet(a: { cwd?: string; title?: string } = {}): Promise<boolean> {
  let home: string | undefined;
  try {
    home = (await getPaths()).home;
  } catch {
    home = undefined;
  }
  const folder = a.cwd ?? store.get(activeTabAtom)?.cwd ?? home;
  if (!folder) {
    toastError("No folder to start in");
    return false;
  }
  return openSheet((close) => <LaunchSheet initialFolder={folder} title={a.title} home={home} close={close} />);
}

function LaunchSheet({ initialFolder, title, home, close }: { initialFolder: string; title?: string; home?: string; close: () => void }) {
  const [folder, setFolderState] = useState(initialFolder);
  const [form, setForm] = useState<LaunchForm>(() => recallLaunch(store.get(prefsAtom).launchMemory, initialFolder));
  // Whether the user changed a field: an untouched form follows the folder's memory.
  const [touched, setTouched] = useState(false);
  const [fallbackName] = useState(() => generatedWorktreeName());
  const [picking, setPicking] = useState(false);
  const body = useRef<HTMLDivElement>(null);
  useEffect(() => {
    body.current?.querySelector<HTMLSelectElement>("[data-launch-model]")?.focus();
    return () => {
      // Closed without moving focus anywhere (Esc, Cancel): back to the terminal, as the palette does.
      requestAnimationFrame(() => {
        const key = store.get(activeKeyAtom);
        const idle = !document.activeElement || document.activeElement === document.body;
        if (key && idle && !store.get(overlayAtom)) focusTerminal(key);
      });
    };
  }, []);

  const built = argsFromForm(form, fallbackName);
  const args = "args" in built ? built.args : null;
  const error = "error" in built ? built.error : null;
  const errField = "error" in built ? built.field : null;

  const patch = (p: Partial<LaunchForm>) => {
    setForm((f) => ({ ...f, ...p }));
    setTouched(true);
  };
  const setFolder = (next: string) => {
    setFolderState(next);
    if (!touched) setForm(recallLaunch(store.get(prefsAtom).launchMemory, next));
  };
  const reset = () => {
    setForm({ ...DEFAULT_FORM });
    setTouched(true);
  };
  const start = (): string | null => {
    if (!args) return null;
    setPrefs({ launchMemory: rememberLaunch(store.get(prefsAtom).launchMemory, folder, form) });
    const key = openTab({ cwd: folder, command: CLAUDE, args, title: folder === initialFolder ? title : undefined });
    close();
    return key;
  };

  // The latest closures for the driver.
  const handle = useRef<LaunchSheetHandle | null>(null);
  handle.current = {
    state: () => ({ folder, form, fallbackName, args, error }),
    set: patch,
    setFolder,
    reset,
    start,
  };
  useEffect(() => {
    const h: LaunchSheetHandle = {
      state: () => handle.current!.state(),
      set: (p) => handle.current!.set(p),
      setFolder: (f) => handle.current!.setFolder(f),
      reset: () => handle.current!.reset(),
      start: () => handle.current!.start(),
    };
    live = h;
    return () => {
      if (live === h) live = null;
    };
  }, []);

  const pickFolder = async () => {
    if (picking) return;
    setPicking(true);
    try {
      const picked = await open({ directory: true, multiple: false, defaultPath: folder, title: "Start the new tab in" });
      if (picked && !Array.isArray(picked)) setFolder(picked);
    } catch (e) {
      toastError(e, "Could not open the folder picker");
    } finally {
      setPicking(false);
    }
  };

  // Enter starts the tab from any field but a button (Esc is the overlay host's).
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.key !== "Enter" || e.ctrlKey || e.altKey || e.metaKey || e.shiftKey || e.nativeEvent.isComposing) return;
    if ((e.target as HTMLElement).tagName === "BUTTON") return;
    e.preventDefault();
    start();
  };

  const label = "text-[11px] font-medium uppercase tracking-wide text-fg-muted";
  const bad = (f: keyof LaunchForm) => (errField === f ? "border-danger focus:border-danger" : undefined);

  return (
    <Sheet
      title="New tab with options"
      subtitle={tildify(folder, home)}
      onClose={close}
      footer={
        <>
          <button type="button" data-launch-reset onClick={reset} className="mr-auto cursor-pointer text-[11px] text-fg-muted underline-offset-2 hover:text-fg hover:underline">
            Reset to defaults
          </button>
          <Button variant="ghost" onClick={close}>
            Cancel
          </Button>
          <Button variant="primary" data-launch-start onClick={() => start()} disabled={!args}>
            Start
          </Button>
        </>
      }
    >
      <div ref={body} className="flex flex-col gap-2.5 p-3" data-launch-sheet="" onKeyDown={onKeyDown}>
        <div className="flex flex-col gap-1">
          <span className={label}>Folder</span>
          <div className="flex min-w-0 items-center gap-1.5">
            <span className="min-w-0 flex-1 truncate font-mono text-xs text-fg" title={folder} data-launch-folder={folder}>
              {tildify(folder, home)}
            </span>
            <Button onClick={() => void pickFolder()} disabled={picking}>
              Change...
            </Button>
          </div>
        </div>
        <div className="grid grid-cols-3 gap-2">
          <label className="flex min-w-0 flex-col gap-1">
            <span className={label}>Model</span>
            <Select data-launch-model value={form.model} onChange={(e) => patch({ model: e.target.value })}>
              <option value="">Default</option>
              {MODEL_ALIASES.map((m) => (
                <option key={m} value={m}>
                  {m}
                </option>
              ))}
              <option value={OTHER}>Other...</option>
            </Select>
          </label>
          <label className="flex min-w-0 flex-col gap-1">
            <span className={label}>Permission mode</span>
            <Select data-launch-mode value={form.permissionMode} onChange={(e) => patch({ permissionMode: e.target.value })}>
              <option value="">Default</option>
              {PERMISSION_MODES.map((m) => (
                <option key={m} value={m}>
                  {MODE_LABEL[m] ?? m}
                </option>
              ))}
            </Select>
          </label>
          <label className="flex min-w-0 flex-col gap-1">
            <span className={label}>Effort</span>
            <Select data-launch-effort value={form.effort} onChange={(e) => patch({ effort: e.target.value })}>
              <option value="">Default</option>
              {EFFORT_LEVELS.map((m) => (
                <option key={m} value={m}>
                  {m}
                </option>
              ))}
            </Select>
          </label>
        </div>
        {form.model === OTHER && (
          <label className="flex flex-col gap-1">
            <span className={label}>Model id</span>
            <TextInput
              autoFocus
              data-launch-model-id
              className={cx("font-mono", bad("modelId"))}
              value={form.modelId}
              placeholder="claude-sonnet-5"
              onChange={(e) => patch({ modelId: e.target.value })}
            />
          </label>
        )}
        <div className="flex flex-col gap-1">
          <span className={label}>Worktree</span>
          <div className="flex min-w-0 items-center gap-2">
            <label className="flex shrink-0 cursor-pointer items-center gap-1.5 text-xs text-fg">
              <input type="checkbox" data-launch-worktree className="accent-accent" checked={form.worktree} onChange={(e) => patch({ worktree: e.target.checked })} />
              Start in a git worktree
            </label>
            <TextInput
              data-launch-worktree-name
              className={cx("min-w-0 flex-1 font-mono", bad("worktreeName"))}
              value={form.worktreeName}
              placeholder={fallbackName}
              disabled={!form.worktree}
              aria-label="Worktree name"
              onChange={(e) => patch({ worktreeName: e.target.value })}
            />
          </div>
          <span className="text-[11px] text-fg-muted">claude --worktree: .claude/worktrees/&lt;name&gt; at the repository root, on branch worktree-&lt;name&gt;. The name is kept with the tab, so a restart reopens the same worktree.</span>
        </div>
        <label className="flex flex-col gap-1">
          <span className={label}>Extra arguments</span>
          <TextInput
            data-launch-extra
            className={cx("font-mono", bad("extra"))}
            value={form.extra}
            placeholder={`--add-dir ../lib --append-system-prompt "Be brief"`}
            onChange={(e) => patch({ extra: e.target.value })}
          />
          <span className="text-[11px] text-fg-muted">Split like a shell, quotes respected. Kansei adds --resume and --settings itself.</span>
        </label>
        <div className="min-w-0 rounded-ui border border-border bg-bg-sunken px-2 py-1 font-mono text-[11px] break-all" data-launch-preview="">
          {error ? <span className="text-danger" data-launch-error="">{error}</span> : <span className="text-fg-muted">{args && args.length > 0 ? `claude ${joinArgs(args)}` : "claude"}</span>}
        </div>
        <p className="text-[11px] text-fg-muted">Enter starts, Esc closes. The choice is remembered for this folder.</p>
      </div>
    </Sheet>
  );
}
