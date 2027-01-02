// What a pop-out window hears from Rust while it is open, over one channel
// (cardIpc.popoutFeed): the theme the main window applied, and that its canvas
// changed. It has no events and reads no prefs.
import { paintTheme, readTheme } from "../app/theme/dom";
import { cardIpc } from "../lib/popoutIpc";

/** No theme came: show the card in the built-in one. */
const WAIT_MS = 500;

let changed: (() => void) | null = null;

/** Call `cb` when the window's canvas changed, until the returned function is called. One listener. */
export function onCardChanged(cb: () => void): () => void {
  changed = cb;
  return () => {
    if (changed === cb) changed = null;
  };
}

/** Start the feed, once per window. Resolves when the first theme is painted, so the card does not flash in another. */
export function startFeed(): Promise<void> {
  return new Promise((resolve) => {
    setTimeout(resolve, WAIT_MS);
    cardIpc
      .popoutFeed((m) => {
        if (m.kind === "changed") changed?.();
        else if (m.kind === "theme") {
          const theme = readTheme(m.theme);
          if (!theme) return;
          paintTheme(theme);
          resolve();
        }
      })
      // A card read before the feed began may have changed in between.
      .then(() => changed?.())
      .catch((e) => console.warn("no feed from Kansei", e));
  });
}
