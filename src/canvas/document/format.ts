// Runs markdown.worker.ts: one document at a time, each in a worker of its own
// that is ended when it takes too long. A text that cannot be formatted is
// shown as plain text, so there is always something to read.
import { decodeNames, type MarkdownJob } from "./entities";
import type { Formatted } from "./markdown";

/** A document that takes longer than this to parse is shown as plain text. */
export const FORMAT_TIMEOUT_MS = 5000;

export type FormatWorker = {
  postMessage: (job: MarkdownJob) => void;
  terminate: () => void;
  onmessage: ((e: MessageEvent) => void) | null;
  onerror: ((e: ErrorEvent) => void) | null;
};

const newWorker = () => new Worker(new URL("./markdown.worker.ts", import.meta.url), { type: "module" }) as FormatWorker;

function run(text: string, signal: AbortSignal, make: () => FormatWorker): Promise<Formatted> {
  return new Promise((resolve) => {
    let worker: FormatWorker | null = null;
    const end = (result: Formatted) => {
      clearTimeout(timer);
      signal.removeEventListener("abort", stop);
      worker?.terminate();
      resolve(result);
    };
    const stop = () => end({ plain: "it is no longer needed" });
    const timer = setTimeout(() => end({ plain: "it takes too long to format" }), FORMAT_TIMEOUT_MS);
    if (signal.aborted) return stop();
    signal.addEventListener("abort", stop);
    try {
      worker = make();
      worker.onmessage = (e) => end(e.data as Formatted);
      worker.onerror = () => end({ plain: "the formatter could not start" });
      worker.postMessage({ text, names: decodeNames(text) });
    } catch {
      end({ plain: "the formatter could not start" });
    }
  });
}

let queue: Promise<unknown> = Promise.resolve();

/** The tree of a markdown text, or why it stays plain text. Never rejects. */
export function formatMarkdown(text: string, signal: AbortSignal, make: () => FormatWorker = newWorker): Promise<Formatted> {
  const result = queue.then(() => run(text, signal, make));
  queue = result;
  return result;
}
