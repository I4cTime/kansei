// Save conflict check for the editor sheet: before writing, compare what is on
// disk now with what the sheet last read from or wrote to disk.

/** A file's text on disk, or null when the file is absent. */
export type DiskText = string | null;

/**
 * - "write": disk still matches the baseline, write the text.
 * - "saved": disk already holds exactly the text about to be written, nothing to write.
 * - "changed": the file changed on disk (or appeared where the sheet saw none).
 * - "gone": the file the sheet read was deleted on disk.
 */
export type SaveCheck = "write" | "saved" | "changed" | "gone";

/**
 * `baseline` is the disk state the sheet last read or wrote, `current` the
 * disk state right now, `mine` the text about to be written. Strings are
 * compared exactly (no line ending normalisation).
 */
export function checkSave(baseline: DiskText, current: DiskText, mine: string): SaveCheck {
  if (current === mine) return "saved";
  if (current === baseline) return "write";
  return current === null ? "gone" : "changed";
}

/** The conflict bar's message for a "changed" or "gone" check. */
export function conflictText(kind: "changed" | "gone"): string {
  return kind === "gone" ? "This file was deleted on disk since you opened it." : "This file changed on disk since you opened it.";
}
