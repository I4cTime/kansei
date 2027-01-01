// One canvas card (CONTRACT.md "Canvas", Pane): a header with the kind's icon,
// the title, the age and the actions (Copy, Expand, Pop out, Delete) over the
// kind's body. The same component draws the card in the list and alone in the
// pane (expanded: Back instead of Expand, no frame, the body fills the pane).
import { useEffect, useRef, useState } from "react";
import { AppWindow, ArrowLeft, ChartColumn, Clapperboard, Copy, FileQuestionMark, FileText, Image, Maximize2, PictureInPicture2, Trash2, type LucideIcon } from "lucide-react";
import { IconButton } from "../app/ui";
import { absoluteTime } from "../panels/shared/format";
import { ChartCard } from "./cards/ChartCard";
import { DocumentCard } from "./cards/DocumentCard";
import { ImageCard } from "./cards/ImageCard";
import { PageCard } from "./cards/PageCard";
import { cardAge, cardTitle, copyActions, kindLabel, listBodyLive, type CanvasCard, type CardKind, type CopyAction } from "./model";
import { copyCard, expandCard, removeCard } from "./state";

const KIND_ICON: Record<CardKind, LucideIcon> = { image: Image, chart: ChartColumn, document: FileText, page: AppWindow, media: Clapperboard };

export type CardProps = {
  card: CanvasCard;
  canvasId: string;
  /** Epoch ms the ages are measured against. */
  now: number;
  expanded?: boolean;
  /** In the list: the card shown alone over it, if any (listBodyLive). */
  expandedId?: string | null;
  /** The visible height of the list in px (0 = not measured yet). */
  listHeight?: number;
  /** A clicked button goes away (Expand, Back, Delete, a copy menu item): the pane takes its focus, so Esc still works. */
  onFocusPane?: () => void;
};

export function Card({ card, canvasId, now, expanded = false, expandedId = null, listHeight = 0, onFocusPane }: CardProps) {
  // A kind from a newer Kansei still gets a header.
  const Icon = (KIND_ICON as Record<string, LucideIcon | undefined>)[card.kind] ?? FileQuestionMark;
  const title = cardTitle(card);
  return (
    <article
      data-canvas-card={expanded ? undefined : card.id}
      data-canvas-expanded={expanded ? card.id : undefined}
      // No z-index when expanded: a stacking context would put the copy menu under the "New card" pill.
      data-card-kind={card.kind}
      aria-label={title}
      className={`flex flex-col bg-bg-raised ${expanded ? "absolute inset-0" : "overflow-hidden rounded-ui border border-border"}`}
    >
      <div className={`flex h-8 shrink-0 items-center gap-1.5 border-b border-border pr-1 ${expanded ? "pl-1" : "pl-2"}`}>
        {expanded && (
          <IconButton
            icon={ArrowLeft}
            label="Back to all cards (Esc)"
            size="sm"
            data-canvas-back
            onClick={() => {
              expandCard(null, canvasId);
              onFocusPane?.();
            }}
          />
        )}
        <Icon size={13} strokeWidth={1.75} className="shrink-0 text-fg-muted" aria-label={kindLabel(card.kind)} />
        <span data-card-title className="min-w-0 truncate text-xs font-medium text-fg" title={card.origin ? `${title}\n${card.origin}` : title}>
          {title}
        </span>
        <span className="shrink-0 text-[11px] text-fg-muted" title={absoluteTime(card.createdMs)}>
          {cardAge(card.createdMs, now)}
        </span>
        <div className="flex-1" />
        <div className="flex shrink-0 items-center">
          <CopyButton card={card} canvasId={canvasId} onFocusPane={onFocusPane} />
          {!expanded && (
            <IconButton
              icon={Maximize2}
              label="Expand"
              size="sm"
              data-card-action="expand"
              onClick={() => {
                expandCard(card.id, canvasId);
                onFocusPane?.();
              }}
            />
          )}
          {/* A disabled button takes no pointer events, so the tooltip sits on the span. */}
          <span className="flex" title="Pop-out arrives in a later build">
            <IconButton icon={PictureInPicture2} label="Pop-out arrives in a later build" size="sm" disabled data-card-action="popout" />
          </span>
          <IconButton
            icon={Trash2}
            label="Delete"
            size="sm"
            variant="danger"
            data-card-action="delete"
            onClick={() => {
              void removeCard(card.id, canvasId);
              onFocusPane?.();
            }}
          />
        </div>
      </div>
      {card.kind === "image" ? (
        <ImageCard card={card} canvasId={canvasId} expanded={expanded} listHeight={listHeight} onFocusPane={onFocusPane} />
      ) : card.kind === "chart" ? (
        <ChartCard card={card} canvasId={canvasId} expanded={expanded} />
      ) : card.kind === "document" ? (
        <DocumentCard card={card} canvasId={canvasId} expanded={expanded} onFocusPane={onFocusPane} />
      ) : card.kind === "page" ? (
        <PageCard card={card} canvasId={canvasId} expanded={expanded} live={listBodyLive(expandedId, card.kind)} onFocusPane={onFocusPane} />
      ) : (
        <div data-card-unsupported className={`flex items-center justify-center bg-bg-sunken px-3 py-8 text-center text-xs text-fg-muted ${expanded ? "flex-1" : ""}`}>
          This card type arrives in a later build
        </div>
      )}
    </article>
  );
}

const MENU_WIDTH = 152;

/** Copy: runs the only action, or opens a menu of several. Nothing for a card with no copy action. */
function CopyButton({ card, canvasId, onFocusPane }: Pick<CardProps, "card" | "canvasId" | "onFocusPane">) {
  const wrap = useRef<HTMLDivElement>(null);
  /** The open menu's place in the viewport (fixed, so the card and the list do not clip it). */
  const [menu, setMenu] = useState<{ left: number; top: number } | null>(null);
  const actions = copyActions(card);

  useEffect(() => {
    if (!menu) return;
    const close = () => setMenu(null);
    const onDown = (e: MouseEvent) => {
      if (!wrap.current?.contains(e.target as Node | null)) close();
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.preventDefault();
      e.stopPropagation();
      close();
    };
    window.addEventListener("mousedown", onDown, true);
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("scroll", close, true);
    window.addEventListener("resize", close);
    window.addEventListener("blur", close);
    return () => {
      window.removeEventListener("mousedown", onDown, true);
      window.removeEventListener("keydown", onKey, true);
      window.removeEventListener("scroll", close, true);
      window.removeEventListener("resize", close);
      window.removeEventListener("blur", close);
    };
  }, [menu]);

  if (actions.length === 0) return null;
  const run = (a: CopyAction) => {
    setMenu(null);
    void copyCard(card, canvasId, a.id);
  };
  const toggle = () => {
    if (actions.length === 1) return run(actions[0]);
    const r = wrap.current?.getBoundingClientRect();
    if (!r) return;
    const height = actions.length * 24 + 10;
    const below = r.bottom + 4;
    setMenu(menu ? null : { left: Math.max(4, r.right - MENU_WIDTH), top: below + height > window.innerHeight ? r.top - height - 4 : below });
  };

  return (
    <div ref={wrap} className="flex">
      <IconButton
        icon={Copy}
        label={actions.length === 1 ? actions[0].label : "Copy"}
        size="sm"
        data-card-action="copy"
        aria-haspopup={actions.length > 1 ? "menu" : undefined}
        aria-expanded={actions.length > 1 ? !!menu : undefined}
        onClick={toggle}
      />
      {menu && (
        <div
          role="menu"
          data-card-copy-menu
          className="fixed z-50 flex flex-col rounded-ui border border-border bg-bg-raised py-1 shadow-lg shadow-black/30"
          style={{ ...menu, width: MENU_WIDTH }}
        >
          {actions.map((a) => (
            <button
              key={a.id}
              type="button"
              role="menuitem"
              data-card-copy={a.id}
              onClick={() => {
                run(a);
                onFocusPane?.();
              }}
              className="cursor-pointer px-3 py-1 text-left text-xs whitespace-nowrap text-fg hover:bg-bg-hover"
            >
              {a.label}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
