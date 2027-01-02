// Editor sheet rendered through the overlay host. Ctrl+S saves, Esc (handled by
// the shell via overlay.onEscape) closes, asking first when there are unsaved changes.
import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { useAtomValue, useSetAtom, useStore } from "jotai";
import { Save, X } from "lucide-react";
import { files } from "../../lib/ipc";
import { overlayAtom, pushToastAtom } from "../../lib/overlay";
import { Badge, Button, IconButton } from "../ui";
import { EditorView } from "@codemirror/view";
import { CodeEditor, langForPath, type Lang } from "./CodeEditor";
import { errText, getPaths } from "./hooks";
import { basename, printable, tildify } from "./paths";
import { checkSave, conflictText, type DiskText } from "./saveConflict";

export type OpenEditorOptions = {
  path: string;
  title?: string;
  /** Initial content when the file does not exist yet. Without it a missing file is an error. */
  create?: string;
  /** Override the language picked from the extension. */
  lang?: Lang;
  /** Called after a successful save with the saved content. */
  onSaved?: (content: string) => void;
  /** Short muted note shown under the header (reminders, warnings). */
  note?: ReactNode;
  /** View only: no Save button, Ctrl+S does nothing, the text cannot change. */
  readOnly?: boolean;
  /** Wrap long lines or not; by default only markdown is wrapped. */
  wrap?: boolean;
  /** 1-based line to put the cursor on and scroll to (clamped to the document). */
  line?: number;
  /**
   * Read the text with this instead of fs_read_text (a file outside the allowlist,
   * e.g. a session context file through context_read). Use with readOnly.
   */
  load?: () => Promise<string>;
  /** Called once the sheet has closed (after the overlay is cleared), e.g. to reopen the sheet it came from. */
  onClosed?: () => void;
};

type Store = ReturnType<typeof useStore>;

type Ctl = { escape: () => boolean; dirty: () => boolean };
let active: Ctl | null = null;
let seq = 0;

/**
 * Open the editor sheet in `store` (outside React too: terminal file links).
 * Refuses with a toast while the open editor has unsaved changes; returns
 * whether the sheet opened.
 */
export function openEditorIn(store: Store, o: OpenEditorOptions): boolean {
  if (active?.dirty()) {
    store.set(pushToastAtom, { kind: "error", text: "Save or discard the open editor first" });
    return false;
  }
  const ctl: Ctl = { escape: () => true, dirty: () => false };
  // After the overlay host has cleared this sheet (Esc clears it after onEscape returns).
  const closed = () => {
    if (o.onClosed) setTimeout(o.onClosed, 0);
  };
  const close = () => {
    if (active === ctl) active = null;
    if (store.get(overlayAtom)?.node === node) {
      store.set(overlayAtom, null);
      closed();
    }
  };
  const node = <EditorSheet key={`ed-${++seq}`} opts={o} ctl={ctl} close={close} />;
  active = ctl;
  store.set(overlayAtom, {
    node,
    onEscape: () => {
      const ok = ctl.escape();
      if (ok && active === ctl) active = null;
      if (ok) closed();
      return ok;
    },
  });
  return true;
}

/** Returns `openEditor(opts)`. A hook so it uses whichever jotai store the shell provides. */
export function useOpenEditor(): (o: OpenEditorOptions) => void {
  const store = useStore();
  return useCallback((o: OpenEditorOptions) => void openEditorIn(store, o), [store]);
}

/**
 * Like useOpenEditor, but also returns the path of the file this panel opened
 * while its sheet is still showing, so the panel can highlight that row.
 */
export function useOpenEditorTracked(): { openEditor: (o: OpenEditorOptions) => void; openPath: string | null } {
  const store = useStore();
  const openEditor = useOpenEditor();
  const overlay = useAtomValue(overlayAtom);
  const [opened, setOpened] = useState<{ path: string; overlay: unknown } | null>(null);
  const tracked = useCallback(
    (o: OpenEditorOptions) => {
      const before = store.get(overlayAtom);
      openEditor(o);
      const after = store.get(overlayAtom);
      // openEditor refuses while another sheet has unsaved changes; only track a real open.
      if (after && after !== before) setOpened({ path: o.path, overlay: after });
    },
    [store, openEditor],
  );
  const openPath = opened && overlay === opened.overlay ? opened.path : null;
  return { openEditor: tracked, openPath };
}

function EditorSheet({ opts, ctl, close }: { opts: OpenEditorOptions; ctl: Ctl; close: () => void }) {
  const push = useSetAtom(pushToastAtom);
  const [home, setHome] = useState<string>();
  const [initial, setInitial] = useState<string | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [isNew, setIsNew] = useState(false);
  // The text last read from or written to disk; with isNew the file was absent.
  const [baseline, setBaseline] = useState("");
  const [text, setText] = useState("");
  const [confirmDiscard, setConfirmDiscard] = useState(false);
  const [jsonError, setJsonError] = useState<string | null>(null);
  // Set when a save found the file changed or deleted on disk; nothing was written.
  const [conflict, setConflict] = useState<{ kind: "changed" | "gone"; skipJsonCheck: boolean } | null>(null);
  const [saving, setSaving] = useState(false);
  // Bumped by "Reload from disk" to remount the editor on the new text.
  const [editorKey, setEditorKey] = useState(0);

  const lang = opts.lang ?? langForPath(opts.path);
  const dirty = !opts.readOnly && initial !== null && (isNew || text !== baseline);
  /** The disk baseline: what the sheet last read or wrote, null for a file that was absent. */
  const disk: DiskText = isNew ? null : baseline;

  useEffect(() => {
    getPaths().then((p) => setHome(p.home), () => {});
  }, []);

  useEffect(() => {
    let live = true;
    (async () => {
      try {
        const exists = opts.load ? true : await files.exists(opts.path);
        let content: string;
        if (opts.load) content = await opts.load();
        else if (exists) content = await files.readText(opts.path);
        else if (opts.create !== undefined) content = opts.create;
        else throw new Error("File does not exist");
        if (!live) return;
        setIsNew(!exists);
        setInitial(content);
        setBaseline(exists ? content : "");
        setText(content);
      } catch (e) {
        if (live) setLoadError(errText(e));
      }
    })();
    return () => {
      live = false;
    };
  }, [opts.path, opts.create, opts.load]);

  /**
   * `skipJsonCheck` ("Save anyway") skips only the JSON validity check.
   * `overwrite` (the conflict bar's Overwrite) skips only the disk conflict check.
   * While the conflict bar is open a plain save (Ctrl+S, Save) does nothing.
   */
  const doSave = useCallback(
    async ({ skipJsonCheck = false, overwrite = false }: { skipJsonCheck?: boolean; overwrite?: boolean } = {}) => {
      if (saving || opts.readOnly) return;
      if (conflict && !overwrite) return;
      if (lang === "json" && !skipJsonCheck) {
        try {
          JSON.parse(text);
        } catch (e) {
          setJsonError(errText(e));
          return;
        }
      }
      setJsonError(null);
      setSaving(true);
      try {
        if (!overwrite) {
          // Something can still write the file between this read and the write
          // below. That race is accepted: no lock and no compare-and-write IPC.
          const current: DiskText = (await files.exists(opts.path)) ? await files.readText(opts.path) : null;
          const check = checkSave(disk, current, text);
          if (check === "changed" || check === "gone") {
            setConflict({ kind: check, skipJsonCheck });
            return;
          }
          if (check === "write") await files.writeText(opts.path, text);
        } else {
          await files.writeText(opts.path, text);
        }
        setBaseline(text);
        setIsNew(false);
        setConflict(null);
        setConfirmDiscard(false);
        push({ kind: "info", text: `Saved ${basename(opts.path)}` });
        opts.onSaved?.(text);
      } catch (e) {
        push({ kind: "error", text: `Save failed: ${errText(e)}` });
      } finally {
        setSaving(false);
      }
    },
    [saving, conflict, lang, text, disk, opts, push],
  );

  /** Conflict bar: drop my edits and take the file as it is on disk now. */
  const reloadFromDisk = useCallback(async () => {
    try {
      if (!(await files.exists(opts.path))) {
        setConflict((c) => (c ? { ...c, kind: "gone" } : c));
        return;
      }
      const content = await files.readText(opts.path);
      setBaseline(content);
      setIsNew(false);
      setText(content);
      setInitial(content);
      setEditorKey((k) => k + 1);
      setConflict(null);
      setConfirmDiscard(false);
      setJsonError(null);
    } catch (e) {
      push({ kind: "error", text: `Reload failed: ${errText(e)}` });
    }
  }, [opts.path, push]);

  /** Conflict bar, deleted case: keep my text and treat the file as new (absent on disk). */
  const keepEditingAsNew = () => {
    setBaseline("");
    setIsNew(true);
    setConflict(null);
  };

  // Keep the controller in sync with the latest state for the shell's Esc handling.
  const dirtyRef = useRef(dirty);
  dirtyRef.current = dirty;
  const confirmRef = useRef(confirmDiscard);
  confirmRef.current = confirmDiscard;
  const conflictRef = useRef(conflict);
  conflictRef.current = conflict;
  ctl.dirty = () => dirtyRef.current;
  ctl.escape = () => {
    // The conflict bar closes first (like its Cancel), before the discard logic.
    if (conflictRef.current) {
      setConflict(null);
      return false;
    }
    if (confirmRef.current) {
      setConfirmDiscard(false);
      return false;
    }
    if (dirtyRef.current) {
      setConfirmDiscard(true);
      return false;
    }
    return true;
  };

  const requestClose = () => {
    if (dirty) setConfirmDiscard(true);
    else close();
  };

  // Ctrl+S at window level (capture) so the terminal underneath cannot swallow it.
  // While the conflict bar is open doSave returns without writing.
  const saveRef = useRef(doSave);
  saveRef.current = doSave;
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "s") {
        e.preventDefault();
        e.stopPropagation();
        void saveRef.current();
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, []);

  const shown = printable(tildify(opts.path, home));

  return (
    <div className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden rounded-ui border border-border bg-bg shadow-2xl">
      <div className="flex items-center gap-2 border-b border-border bg-bg-raised px-3 py-2">
        <div className="min-w-0 flex-1">
          <div className="flex min-w-0 items-center gap-2">
            <span className="truncate text-sm font-medium text-fg">{opts.title ?? printable(basename(opts.path))}</span>
            {isNew && <Badge tone="accent">new file</Badge>}
            {opts.readOnly && <Badge>read only</Badge>}
            {dirty && !isNew && <Badge tone="warn">unsaved</Badge>}
          </div>
          <div className="truncate font-mono text-[11px] text-fg-muted" title={printable(opts.path)}>
            {shown}
          </div>
        </div>
        {!opts.readOnly && (
          <Button variant="primary" icon={Save} onClick={() => void doSave()} disabled={!dirty || saving || initial === null || conflict !== null} title="Save (Ctrl+S)">
            Save
          </Button>
        )}
        <IconButton icon={X} title="Close (Esc)" onClick={requestClose} />
      </div>

      {opts.note && <div className="border-b border-border bg-bg-raised px-3 py-1.5 text-[11px] text-fg-muted">{opts.note}</div>}

      {confirmDiscard && (
        <div className="flex flex-wrap items-center gap-2 border-b border-danger bg-bg-raised px-3 py-1.5">
          <span className="flex-1 text-xs text-fg">Discard changes?</span>
          <Button variant="ghost" onClick={() => setConfirmDiscard(false)}>
            Keep editing
          </Button>
          <Button variant="danger" onClick={close}>
            Discard
          </Button>
        </div>
      )}

      {jsonError && (
        <div className="flex flex-wrap items-center gap-2 border-b border-danger bg-bg-raised px-3 py-1.5">
          <span className="min-w-0 flex-1 truncate text-xs text-danger" title={jsonError}>
            Invalid JSON: {jsonError}
          </span>
          <Button variant="ghost" onClick={() => setJsonError(null)}>
            Fix it
          </Button>
          <Button variant="danger" onClick={() => void doSave({ skipJsonCheck: true })}>
            Save anyway
          </Button>
        </div>
      )}

      {conflict && (
        <div className="flex flex-wrap items-center gap-2 border-b border-danger bg-bg-raised px-3 py-1.5" data-save-conflict={conflict.kind}>
          <span className="min-w-0 flex-1 text-xs text-fg">{conflictText(conflict.kind)}</span>
          <Button variant="ghost" onClick={() => setConflict(null)} data-conflict-action="cancel">
            Cancel
          </Button>
          {conflict.kind === "gone" ? (
            <Button variant="ghost" onClick={keepEditingAsNew} data-conflict-action="keep">
              Keep editing
            </Button>
          ) : (
            <Button variant="ghost" onClick={() => void reloadFromDisk()} disabled={saving} data-conflict-action="reload">
              Reload from disk
            </Button>
          )}
          <Button
            variant="danger"
            onClick={() => void doSave({ skipJsonCheck: conflict.skipJsonCheck, overwrite: true })}
            disabled={saving}
            data-conflict-action="overwrite"
          >
            Overwrite
          </Button>
        </div>
      )}

      <div className="min-h-0 flex-1">
        {loadError ? (
          <div className="p-4 text-xs text-danger">Could not open {shown}: {loadError}</div>
        ) : initial === null ? (
          <div className="p-4 text-xs text-fg-muted">Loading...</div>
        ) : (
          <CodeEditor
            key={editorKey}
            value={initial}
            lang={lang}
            wrap={opts.wrap ?? lang === "markdown"}
            onChange={setText}
            readOnly={opts.readOnly}
            autoFocus
            onView={opts.line && editorKey === 0 ? (view) => view && goToLine(view, opts.line!) : undefined}
          />
        )}
      </div>
    </div>
  );
}

/** Cursor to the start of `line` (clamped), scrolled to the middle of the view. */
function goToLine(view: EditorView, line: number) {
  const doc = view.state.doc;
  const at = doc.line(Math.min(Math.max(1, Math.floor(line)), doc.lines)).from;
  view.dispatch({ selection: { anchor: at }, effects: EditorView.scrollIntoView(at, { y: "center" }) });
}
