// Imported first by markdown.worker.ts: the parser asks for an element while it loads.
import { standInDocument } from "./entities";

const scope = globalThis as unknown as { document?: unknown };
scope.document ??= standInDocument;
