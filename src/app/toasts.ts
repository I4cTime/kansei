// The store and the toasts, without the rest of store.ts: a pop-out window
// (canvas/PopoutCard.tsx) loads this, and must not load lib/ipc.ts.
import { getDefaultStore } from "jotai";
import { pushToastAtom } from "../lib/overlay";

export const store = getDefaultStore();

export function toastError(e: unknown, prefix?: string) {
  const msg = e instanceof Error ? e.message : String(e);
  store.set(pushToastAtom, { kind: "error", text: prefix ? `${prefix}: ${msg}` : msg });
}

export function toastInfo(text: string) {
  store.set(pushToastAtom, { kind: "info", text });
}
