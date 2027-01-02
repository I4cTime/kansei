// One canvas card (CONTRACT.md "Canvas", Pane): a header with the kind's icon,
// the title, the age and the actions (Copy, Expand, Pop out, Delete) over the
// kind's body. The same component draws the card in the list and alone in the
// pane (expanded: Back instead of Expand, no frame, the body fills the pane).
import { ArrowLeft, Maximize2, PictureInPicture2, Trash2 } from "lucide-react";
import { IconButton } from "../app/ui";
import { absoluteTime } from "../panels/shared/format";
import { CardIcon, CopyButton } from "./cardParts";
import { ChartCard } from "./cards/ChartCard";
import { DocumentCard } from "./cards/DocumentCard";
import { ImageCard } from "./cards/ImageCard";
import { MediaCard } from "./cards/MediaCard";
import { PageCard } from "./cards/PageCard";
import { cardAge, cardTitle, kindLabel, type CanvasCard } from "./model";
import { expandCard, openPage, popoutCard, removeCard } from "./state";

export type CardProps = {
  card: CanvasCard;
  canvasId: string;
  /** Epoch ms the ages are measured against. */
  now: number;
  expanded?: boolean;
  /** In the list: another card is shown alone over it. */
  covered?: boolean;
  /** The visible height of the list in px (0 = not measured yet). */
  listHeight?: number;
  /** A clicked button goes away (Expand, Back, Delete, a copy menu item): the pane takes its focus, so Esc still works. */
  onFocusPane?: () => void;
};

export function Card({ card, canvasId, now, expanded = false, covered = false, listHeight = 0, onFocusPane }: CardProps) {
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
        <CardIcon kind={card.kind} />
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
          {/* Not for a kind from a newer Kansei. */}
          {kindLabel(card.kind) !== "Card" && (
            <IconButton
              icon={PictureInPicture2}
              label={card.kind === "page" ? "Open page" : "Pop out"}
              size="sm"
              data-card-action="popout"
              onClick={() => void (card.kind === "page" ? openPage : popoutCard)(card.id, canvasId)}
            />
          )}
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
        <DocumentCard
          card={card}
          canvasId={canvasId}
          expanded={expanded}
          onShowAll={() => {
            expandCard(card.id, canvasId);
            onFocusPane?.();
          }}
        />
      ) : card.kind === "media" ? (
        <MediaCard card={card} canvasId={canvasId} expanded={expanded} covered={covered} listHeight={listHeight} />
      ) : card.kind === "page" ? (
        <PageCard card={card} canvasId={canvasId} expanded={expanded} onFocusPane={onFocusPane} />
      ) : (
        <div data-card-unsupported className={`flex items-center justify-center bg-bg-sunken px-3 py-8 text-center text-xs text-fg-muted ${expanded ? "flex-1" : ""}`}>
          This card type arrives in a later build
        </div>
      )}
    </article>
  );
}
