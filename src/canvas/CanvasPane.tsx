// The canvas pane (CONTRACT.md "Canvas", Pane): right of the terminal area, the
// active tab's cards newest first, or one of them alone. Not rendered while
// closed, so the terminal area is then exactly where it was. It never focuses
// itself when it opens; only clicking in it moves the focus, and then Esc
// returns from an expanded card.
import { useEffect, useLayoutEffect, useRef, useState, type RefObject } from "react";
import { useAtomValue } from "jotai";
import { ArrowUp, PanelRight, X } from "lucide-react";
import { accentVar } from "../app/accents";
import { activeAccentAtom } from "../app/accentState";
import { prefsAtom, setPrefs } from "../app/prefs";
import { store } from "../app/store";
import { Button, IconButton } from "../app/ui";
import { Card } from "./Card";
import { CANVAS_DEFAULT, arrivedIds, clampCanvasWidth, clearQuestion, type CanvasCard } from "./model";
import { canvasIdAtom, canvasOpenAtom, cardsAtom, clearCanvas, clearConfirmAtom, closeCanvas, errorsAtom, escapeCanvas, expandCard, expandedAtom, freshAtom, loadCards, requestClear } from "./state";

/** Width handle in px (the hit area; a 1 px line is drawn in it), part of the pane's width. */
const HANDLE = 6;
/** How often the ages are redrawn. */
const AGE_TICK_MS = 30_000;

export function CanvasPane() {
  const open = useAtomValue(canvasOpenAtom);
  const id = useAtomValue(canvasIdAtom);
  return open && id ? <Pane canvasId={id} /> : null;
}

function Pane({ canvasId }: { canvasId: string }) {
  const box = useRef<HTMLElement>(null);
  const wanted = useAtomValue(prefsAtom).canvasWidth;
  const accent = useAtomValue(activeAccentAtom);
  const cards = useAtomValue(cardsAtom)[canvasId];
  const expandedId = useAtomValue(expandedAtom)[canvasId];
  const confirm = useAtomValue(clearConfirmAtom) === canvasId;
  const error = useAtomValue(errorsAtom)[canvasId];
  const [row, setRow] = useState(0);
  const [now, setNow] = useState(() => Date.now());

  // The width of the row shared with the terminal area, for the 60 % cap.
  useLayoutEffect(() => {
    const el = box.current?.parentElement;
    if (!el) return;
    setRow(el.clientWidth);
    const ro = new ResizeObserver(() => setRow(el.clientWidth));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  useEffect(() => {
    setNow(Date.now());
    const t = setInterval(() => setNow(Date.now()), AGE_TICK_MS);
    return () => clearInterval(t);
  }, [cards]);

  const focusPane = () => box.current?.focus({ preventScroll: true });
  const count = cards?.length ?? 0;
  const expanded = expandedId ? cards?.find((c) => c.id === expandedId) : undefined;

  return (
    <aside
      ref={box}
      data-canvas-pane
      aria-label="Canvas"
      tabIndex={-1}
      className="relative flex shrink-0 bg-bg outline-none"
      // The top edge continues the terminal area's (the rail's bottom edge, in the active tab's accent).
      style={{ width: clampCanvasWidth(wanted, row), borderTop: `2px solid ${accent ? accentVar(accent.accent) : "var(--border)"}` }}
      onKeyDown={(e) => {
        if (e.key !== "Escape" || e.ctrlKey || e.altKey || e.metaKey || !escapeCanvas()) return;
        e.preventDefault();
        e.stopPropagation();
        focusPane();
      }}
    >
      <WidthHandle box={box} />
      <div className="flex min-w-0 flex-1 flex-col">
        <div className="flex h-8 shrink-0 items-center gap-1 border-b border-border bg-bg-raised pr-1 pl-2">
          <PanelRight size={13} strokeWidth={1.75} className="shrink-0 text-fg-muted" />
          <span className="shrink-0 text-xs font-medium text-fg">Canvas</span>
          {count > 0 && (
            <span data-canvas-count className="text-xs text-fg-muted tabular-nums">
              {count}
            </span>
          )}
          <div className="flex-1" />
          {confirm && count > 0 ? (
            <div data-canvas-confirm className="flex min-w-0 items-center gap-1">
              <span className="truncate text-xs text-fg">{clearQuestion(count)}</span>
              <Button size="sm" onClick={() => (store.set(clearConfirmAtom, null), focusPane())} data-canvas-keep>
                Keep
              </Button>
              <Button size="sm" variant="danger" onClick={() => (void clearCanvas(canvasId), focusPane())} data-canvas-clear-confirm>
                Clear
              </Button>
            </div>
          ) : (
            <Button
              size="sm"
              title="Delete every card"
              disabled={count === 0}
              onClick={() => {
                requestClear();
                focusPane();
              }}
              data-canvas-clear
            >
              Clear
            </Button>
          )}
          <IconButton icon={X} label="Close the canvas (Ctrl+Shift+G)" size="sm" onClick={closeCanvas} data-canvas-close />
        </div>
        {error !== undefined && (
          <div data-canvas-error role="alert" className="flex shrink-0 items-center gap-2 border-b border-danger bg-bg-raised py-1 pr-1 pl-2">
            <span className="min-w-0 flex-1 truncate text-xs text-fg" title={error}>
              {error}
            </span>
            <Button size="sm" onClick={() => (void loadCards(canvasId), focusPane())} data-canvas-retry>
              Retry
            </Button>
          </div>
        )}
        <div className="relative min-h-0 flex-1">
          {/* The list stays mounted (hidden) under an expanded card, so Back returns to the same place.
              Page bodies in it go meanwhile (listBodyLive), so a page never runs twice. */}
          {cards && count > 0 && (
            <CardList key={canvasId} cards={cards} canvasId={canvasId} now={now} expandedId={expanded?.id ?? null} onFocusPane={focusPane} />
          )}
          {cards && count === 0 && <Empty />}
          {expanded && <Card key={expanded.id} card={expanded} canvasId={canvasId} now={now} expanded onFocusPane={focusPane} />}
        </div>
      </div>
    </aside>
  );
}

function Empty() {
  return (
    <div data-canvas-empty className="flex h-full flex-col items-center justify-center gap-3 px-6 text-center text-xs text-fg-muted">
      <PanelRight size={28} strokeWidth={1.5} />
      <p className="m-0 max-w-[300px] leading-relaxed">
        Nothing here yet. Claude can show charts, images, pages and documents in this pane. From a shell tab:{" "}
        <code className="font-mono text-fg">kansei show &lt;file&gt;</code>
      </p>
    </div>
  );
}

/** A card's top edge in the list's content, as last seen; keeps the view still when content above it changes. */
type Anchor = { id: string; top: number };

function cardEls(scroller: HTMLElement): HTMLElement[] {
  return Array.from(scroller.querySelectorAll<HTMLElement>("[data-canvas-card]"));
}

/**
 * The cards in one scrolling column. At the top, a new card simply appears
 * there. Scrolled down, the cards in view stay where they are (WebKitGTK has no
 * scroll anchoring, so the first visible card's shift is added to scrollTop)
 * and the "New card" pill offers the way up. Under an expanded card (`expandedId`)
 * the pill shows over that card for any arrival (freshAtom) and leads back here.
 */
function CardList({ cards, canvasId, now, expandedId, onFocusPane }: { cards: CanvasCard[]; canvasId: string; now: number; expandedId: string | null; onFocusPane: () => void }) {
  const hidden = expandedId !== null;
  const scroller = useRef<HTMLDivElement>(null);
  const content = useRef<HTMLDivElement>(null);
  const anchor = useRef<Anchor | null>(null);
  const shown = useRef(cards);
  const fresh = useAtomValue(freshAtom)[canvasId] ?? false;
  /** A card arrived while the list was scrolled down. */
  const [pill, setPill] = useState(false);
  const [height, setHeight] = useState(0);

  const note = () => {
    const el = scroller.current;
    if (!el) return;
    if (el.scrollTop <= 0) {
      anchor.current = null;
      setPill(false);
      return;
    }
    const first = cardEls(el).find((c) => c.offsetTop + c.offsetHeight > el.scrollTop);
    anchor.current = first?.dataset.canvasCard ? { id: first.dataset.canvasCard, top: first.offsetTop } : null;
  };

  /** Scroll by what the anchored card moved since it was noted. */
  const hold = () => {
    const el = scroller.current;
    const a = anchor.current;
    if (!el || !a) return;
    const card = cardEls(el).find((c) => c.dataset.canvasCard === a.id);
    if (!card) return note();
    if (card.offsetTop === a.top) return;
    el.scrollTop += card.offsetTop - a.top;
    a.top = card.offsetTop;
  };

  useLayoutEffect(() => {
    const arrived = arrivedIds(shown.current, cards, 0).length > 0;
    shown.current = cards;
    hold();
    if (arrived && (scroller.current?.scrollTop ?? 0) > 0) setPill(true);
  }, [cards]);

  // The list's height (the image cap), and content that grew (images loading, the pane's width).
  useLayoutEffect(() => {
    const el = scroller.current;
    if (!el || !content.current) return;
    setHeight(el.clientHeight);
    const ro = new ResizeObserver(() => {
      setHeight(el.clientHeight);
      hold();
    });
    ro.observe(el);
    ro.observe(content.current);
    return () => ro.disconnect();
  }, []);

  return (
    <div className={`absolute inset-0 ${hidden ? "invisible" : ""}`}>
      <div ref={scroller} data-canvas-list className="absolute inset-0 overflow-x-hidden overflow-y-auto" style={{ overflowAnchor: "none" }} onScroll={note}>
        <div ref={content} className="flex flex-col gap-2 p-2">
          {cards.map((c) => (
            <Card key={c.id} card={c} canvasId={canvasId} now={now} expandedId={expandedId} listHeight={height} onFocusPane={onFocusPane} />
          ))}
        </div>
      </div>
      {(hidden ? fresh : pill) && (
        <button
          type="button"
          data-canvas-new
          onClick={() => {
            if (scroller.current) scroller.current.scrollTop = 0;
            anchor.current = null;
            setPill(false);
            expandCard(null, canvasId);
            onFocusPane();
          }}
          // `visible`: shown although the list around it is not. Under an expanded card's header.
          className={`${hidden ? "visible top-10" : "top-2"} absolute left-1/2 z-10 flex h-6 -translate-x-1/2 cursor-pointer items-center gap-1 rounded-full bg-accent px-2.5 text-xs font-medium text-accent-fg shadow-lg shadow-black/30 hover:brightness-110`}
        >
          <ArrowUp size={12} strokeWidth={2} />
          New card
        </button>
      )}
    </div>
  );
}

/** The pane's left edge: drag to resize (window pointer listeners, as the split divider), double click resets. */
function WidthHandle({ box }: { box: RefObject<HTMLElement | null> }) {
  return (
    <div
      role="separator"
      aria-orientation="vertical"
      aria-label="Resize the canvas"
      title="Drag to resize, double click to reset"
      data-canvas-handle
      className="group flex shrink-0 cursor-col-resize justify-center bg-bg"
      style={{ width: HANDLE }}
      onPointerDown={(e) => {
        const row = box.current?.parentElement?.getBoundingClientRect();
        if (e.button !== 0 || !row) return;
        e.preventDefault(); // no text selection while dragging
        const el = e.currentTarget;
        const id = e.pointerId;
        try {
          el.setPointerCapture(id);
        } catch {
          // The window listeners below follow the pointer anyway.
        }
        const move = (ev: PointerEvent) => {
          if (ev.pointerId === id) setPrefs({ canvasWidth: clampCanvasWidth(row.right - ev.clientX, row.width) });
        };
        const up = (ev: PointerEvent) => {
          if (ev.pointerId !== id) return;
          window.removeEventListener("pointermove", move, true);
          window.removeEventListener("pointerup", up, true);
          window.removeEventListener("pointercancel", up, true);
          if (el.hasPointerCapture(id)) el.releasePointerCapture(id);
        };
        window.addEventListener("pointermove", move, true);
        window.addEventListener("pointerup", up, true);
        window.addEventListener("pointercancel", up, true);
      }}
      onDoubleClick={() => setPrefs({ canvasWidth: CANVAS_DEFAULT })}
    >
      <div className="h-full w-px bg-border group-hover:bg-accent" />
    </div>
  );
}
