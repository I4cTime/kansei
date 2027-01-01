// Parses one document's markdown off the main thread: some short texts take
// minutes, and this can be stopped (format.ts).
import "./workerDocument";
import { setNames, type MarkdownJob } from "./entities";
import { parseMarkdown } from "./parse";

const scope = self as unknown as { onmessage: (e: MessageEvent<MarkdownJob>) => void; postMessage: (v: unknown) => void };
scope.onmessage = (e) => {
  setNames(e.data.names);
  scope.postMessage(parseMarkdown(e.data.text, e.data.elements));
};
