// A document card's body (CONTRACT.md "Canvas", Documents): the stored
// markdown, formatted in a worker (loadDocument keeps the result) and drawn by
// MarkdownView. In the list at most DOC_LIST_MAX px with a fade and "Show all",
// and only near the visible part: elsewhere an empty box of the same height.
// Expanded it scrolls.
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { Button } from "../../app/ui";
import type { Doc, DocView } from "../document/cache";
import { MarkdownView } from "../document/MarkdownView";
import { DOC_LIST_MAX, type CanvasCard } from "../model";
import { expandCard, loadDocument, peekDocument } from "../state";
import { useNear } from "./useNear";

export function DocumentCard({ card, canvasId, expanded, onFocusPane }: { card: CanvasCard; canvasId: string; expanded: boolean; onFocusPane?: () => void }) {
  const view: DocView = expanded ? "whole" : "list";
  const box = useRef<HTMLDivElement>(null);
  const content = useRef<HTMLDivElement>(null);
  /** The box's height when its text was last drawn. */
  const height = useRef(DOC_LIST_MAX);
  const [shown, setShown] = useState<Doc | { error: string } | null>(() => peekDocument(card.id, view));
  const [tall, setTall] = useState(false);
  const near = useNear(box);
  const drawn = expanded || near;

  useEffect(() => {
    if (!drawn || (shown && !("error" in shown))) return;
    const gone = new AbortController();
    void loadDocument(canvasId, card.id, view, gone.signal).then((r) => {
      if (r && !gone.signal.aborted) setShown(r);
    });
    return () => gone.abort();
    // `shown` is left out: a failed read is tried again when the card comes back into view, not at once.
  }, [canvasId, card.id, view, drawn]);

  useLayoutEffect(() => {
    const el = content.current;
    if (!el || expanded || !shown) return;
    const measure = () => {
      setTall(el.offsetHeight > DOC_LIST_MAX);
      height.current = Math.min(DOC_LIST_MAX, el.offsetHeight);
    };
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, [expanded, drawn, shown]);

  const over = !!shown && "formatted" in shown && "plain" in shown.formatted && !!shown.formatted.over;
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
      <p className="m-0 mb-2 text-xs text-fg-muted">
        Shown as plain text: {shown.formatted.plain}
        {over && !expanded ? " for the list" : ""}.
      </p>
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
  if (!drawn) return <div ref={box} data-canvas-doc-far style={{ height: height.current }} />;
  // There is more to see expanded, whatever the height.
  const more = over || (!!shown && "cut" in shown && shown.cut);
  return (
    // `clip`, not `hidden`: a selection dragged past the edge must not scroll the text under the fade.
    // Until the text is there the box keeps its height, or the cards below would all come near and be formatted too.
    <div ref={box} className="relative overflow-clip" style={{ maxHeight: DOC_LIST_MAX, minHeight: shown ? undefined : height.current }}>
      <div ref={content} className={`px-3 pt-2.5 ${more ? "pb-12" : "pb-2.5"}`}>
        {body}
      </div>
      {(tall || more) && (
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
