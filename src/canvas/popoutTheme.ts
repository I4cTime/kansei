// A pop-out window's theme. It reads no prefs: the main window tells it the
// theme it has applied (theme/apply.ts), on request and after every change.
import { theme } from "../lib/ipc";
import { paintTheme } from "../app/theme/dom";

/** The main window did not answer: show the card in the built-in theme. */
const WAIT_MS = 500;

/** Follow the main window's theme. Resolves once the first one is painted, so the card does not flash in another. */
export function followTheme(): Promise<void> {
  return new Promise((resolve) => {
    setTimeout(resolve, WAIT_MS);
    theme
      .onApplied((t) => {
        paintTheme(t);
        resolve();
      })
      .then(theme.askApplied)
      .catch((e) => console.warn("no theme from the main window", e));
  });
}
