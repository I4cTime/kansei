// The pop-out window's address, index.html?popout=<canvasId>/<cardId>.
// main.tsx reads it before anything else of the app is loaded.

/** A canvas id (model.ts) and a card id (CanvasCard.id). */
const TARGET_RE = /^([A-Za-z0-9_-]{1,128})\/(\d{13}-[0-9a-f]{8})$/;

export type PopoutTarget = { canvasId: string; cardId: string };

/** Null for the app's own window; "invalid" for a pop-out without a usable card, which must not start the app either. */
export function parsePopout(search: string): PopoutTarget | "invalid" | null {
  const v = new URLSearchParams(search).get("popout");
  if (v === null) return null;
  const m = TARGET_RE.exec(v);
  return m ? { canvasId: m[1], cardId: m[2] } : "invalid";
}
