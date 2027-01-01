// A document card's body (CONTRACT.md "Canvas", Documents): the stored
// markdown, formatted in a worker and drawn by MarkdownView. In the list at
// most DOC_LIST_MAX px with a fade and "Show all"; expanded it scrolls.
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { Button } from "../../app/ui";
import { formatMarkdown } from "../document/format";
import { cutText, type Formatted } from "../document/markdown";
import { MarkdownView } from "../document/MarkdownView";
import { DOC_LIST_MAX, type CanvasCard } from "../model";
import { expandCard, loadText } from "../state";

type Shown = { error: string } | { text: string; cut: boolean; formatted: Formatted };

export function DocumentCard({ card, canvasId, expanded, onFocusPane }: { card: CanvasCard; canvasId: string; expanded: boolean; onFocusPane?: () => void }) {
  const content = useRef<HTMLDivElement>(null);
  const [shown, setShown] = useState<Shown | null>(null);
  const [tall, setTall] = useState(false);

  useEffect(() => {
    const gone = new AbortController();
    setShown(null);
    void (async () => {
      const r = await loadText(canvasId, card.id);
      if (gone.signal.aborted) return;
      if ("error" in r) return setShown(r);
      const part = expanded ? { text: r.text, cut: false } : cutText(r.text);
      const formatted = await formatMarkdown(part.text, gone.signal);
      if (!gone.signal.aborted) setShown({ ...part, formatted });
    })();
    return () => gone.abort();
  }, [canvasId, card.id, expanded]);

  useLayoutEffect(() => {
    const el = content.current;
    if (!el || expanded) return;
    const measure = () => setTall(el.offsetHeight > DOC_LIST_MAX);
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, [expanded]);

  const body = !shown ? (
    <div data-canvas-doc-loading className="py-4 text-center text-xs text-fg-muted">
      Loading...
    </div>
  ) : "error" in shown ? (
    <div data-canvas-doc-error className="py-4 text-center text-xs break-words text-fg-muted">
      This document could not be read: {shown.error}
    </div>
  ) : !shown.text.trim() ? (
    <div data-canvas-doc-empty className="py-4 text-center text-xs text-fg-muted">
      This document is empty
    </div>
  ) : "tree" in shown.formatted ? (
    <div data-canvas-doc className="cursor-auto text-[13px] leading-relaxed [overflow-wrap:anywhere] text-fg select-text">
      <MarkdownView tree={shown.formatted.tree} />
    </div>
  ) : (
    <div data-canvas-doc data-canvas-doc-plain className="cursor-auto text-fg select-text">
      <p className="m-0 mb-2 text-xs text-fg-muted">Shown as plain text: {shown.formatted.plain}.</p>
      <pre className="m-0 font-mono text-[11.5px] leading-[1.5] [overflow-wrap:anywhere] whitespace-pre-wrap">{shown.text}</pre>
    </div>
  );

  if (expanded) {
    return (
      <div className="relative min-h-0 flex-1">
        <div data-canvas-doc-scroll className="absolute inset-0 overflow-x-hidden overflow-y-auto px-4 py-3">
          {body}
        </div>
      </div>
    );
  }
  const cut = !!shown && "cut" in shown && shown.cut;
  return (
    // `clip`, not `hidden`: a selection dragged past the edge must not scroll the text under the fade.
    <div className="relative overflow-clip" style={{ maxHeight: DOC_LIST_MAX }}>
      <div ref={content} className={`px-3 pt-2.5 ${cut ? "pb-12" : "pb-2.5"}`}>
        {body}
      </div>
      {(tall || cut) && (
        <div className="pointer-events-none absolute inset-x-0 bottom-0 flex h-20 items-end justify-center bg-linear-to-t from-bg-raised from-30% to-transparent pb-2">
          <Button
            size="sm"
            className="pointer-events-auto border border-border bg-bg-raised text-fg"
            data-canvas-show-all
            onClick={() => {
              expandCard(card.id, canvasId);
              onFocusPane?.();
            }}
          >
            Show all
          </Button>
        </div>
      )}
    </div>
  );
}
