// Shell shortcut matching (pure). Installed at window level in keyboard.ts and
// also excluded from xterm via attachCustomKeyEventHandler in terminals.ts.
export type ShortcutAction =
  | { type: "newTab" }
  | { type: "newTabWithOptions" }
  | { type: "closeTab" }
  | { type: "prevTab" }
  | { type: "nextTab" }
  | { type: "toggleSidebar" }
  | { type: "panel"; id: string }
  | { type: "palette" }
  | { type: "toggleSplit" }
  | { type: "toggleScratch" }
  | { type: "toggleCanvas" }
  | { type: "find" };

/**
 * Ctrl+Shift+1..9,0 open these ten panels. Bound to ids, not nav positions, so
 * a panel added to the nav (Plugins, after Skills) does not renumber them.
 */
export const DIGIT_PANELS = ["projects", "board", "calendar", "sessions", "memory", "rules", "mcps", "agents", "skills", "workflows"] as const;

/**
 * Panels past those ten with their own letter: Hooks is Ctrl+Shift+H, Settings
 * Ctrl+Shift+,. Plugins has none (P is the palette).
 */
export const PANEL_KEYS: Record<string, { code: string; label: string }> = {
  hooks: { code: "KeyH", label: "Ctrl+Shift+H" },
  settings: { code: "Comma", label: "Ctrl+Shift+," },
};

/** The shortcut shown for panel `id`, or null. */
export function panelShortcut(id: string): string | null {
  if (PANEL_KEYS[id]) return PANEL_KEYS[id].label;
  const i = (DIGIT_PANELS as readonly string[]).indexOf(id);
  if (i < 0) return null;
  return `Ctrl+Shift+${i === 9 ? 0 : i + 1}`;
}

export function matchShortcut(e: KeyboardEvent): ShortcutAction | null {
  if (!e.ctrlKey || e.altKey || e.metaKey) return null;
  if (!e.shiftKey) {
    if (e.key === "PageUp") return { type: "prevTab" };
    if (e.key === "PageDown") return { type: "nextTab" };
    return null;
  }
  switch (e.code) {
    case "KeyT":
      return { type: "newTab" };
    case "KeyN":
      return { type: "newTabWithOptions" };
    case "KeyW":
      return { type: "closeTab" };
    case "KeyB":
      return { type: "toggleSidebar" };
    case "KeyP":
      return { type: "palette" };
    case "Backslash":
      return { type: "toggleSplit" };
    case "Space":
      return { type: "toggleScratch" };
    case "KeyG":
      return { type: "toggleCanvas" };
    case "KeyF":
      return { type: "find" };
  }
  for (const [id, k] of Object.entries(PANEL_KEYS)) if (e.code === k.code) return { type: "panel", id };
  // Digit1..9 are the first nine of DIGIT_PANELS, Digit0 the tenth.
  const m = /^Digit([0-9])$/.exec(e.code);
  if (m) return { type: "panel", id: DIGIT_PANELS[m[1] === "0" ? 9 : Number(m[1]) - 1] };
  return null;
}
