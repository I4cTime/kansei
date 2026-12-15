// Memory graph state (CONTRACT.md "Memory graph"): the last memory_graph result
// and its reload. The layout is cached by the graph's content hash in graph.ts.
import { atom } from "jotai";
import { memory, type MemoryGraph } from "../../lib/ipc";
import { store, toastError } from "../../app/store";
import { streaks } from "../../app/streaks";

/** The last graph read; null until the graph view first loads it. */
export const graphAtom = atom<MemoryGraph | null>(null);
/** True while memory_graph runs. */
export const graphLoadingAtom = atom(false);

let inflight: Promise<MemoryGraph | null> | null = null;

/**
 * Read every memory dir again (memory_graph) and update graphAtom. Read only.
 * `silent` (a file change, CONTRACT.md "File watching"): no spinner, the old
 * graph stays on a failure, one toast per failure streak.
 */
export function reload(silent = false): Promise<MemoryGraph | null> {
  if (inflight) return inflight;
  if (!silent) store.set(graphLoadingAtom, true);
  inflight = memory
    .graph()
    .then((g) => {
      store.set(graphAtom, g);
      streaks.ok("memory:graph");
      return g;
    })
    .catch((e) => {
      if (!silent || streaks.fail("memory:graph")) toastError(e, "Could not read the memory graph");
      return null;
    })
    .finally(() => {
      inflight = null;
      store.set(graphLoadingAtom, false);
    });
  return inflight;
}
