// An image card's body (CONTRACT.md "Canvas", Card bodies): the stored image in
// an <img> (an SVG too: there it runs no script and loads nothing), contained
// on the sunken background, and a footer with the pixel size ("SVG" for an SVG) and
// the byte size. An SVG that may be heavy to draw (cardRender "ask") gets no
// <img>, so nothing fetches it, until the user clicks "Render it".
import { useState } from "react";
import { useAtomValue } from "jotai";
import { ImageOff } from "lucide-react";
import { Button } from "../../app/ui";
import { cardIpc } from "../../lib/popoutIpc";
import { IMAGE_MAX_SHARE, cardBytes, cardRender, cardTitle, imageLabel, isSvg, type CanvasCard } from "../model";
import { approveCard, approvedAtom } from "../cardState";

type ImageCardProps = {
  card: CanvasCard;
  canvasId: string;
  expanded: boolean;
  /** The visible height of the list, for the in-list cap (0 = not measured yet). */
  listHeight: number;
  /** The clicked "Render it" goes away: the pane takes its focus. */
  onFocusPane?: () => void;
};

export function ImageCard({ card, canvasId, expanded, listHeight, onFocusPane }: ImageCardProps) {
  const approved = useAtomValue(approvedAtom)[card.id] ?? false;
  const [size, setSize] = useState<{ w: number; h: number } | null>(null);
  const [failed, setFailed] = useState(false);
  const label = imageLabel(card, size);

  const picture = cardRender(card) === "ask" && !approved ? (
    <div data-canvas-render-ask className="flex flex-col items-center gap-2 px-3 py-6 text-center text-xs text-fg-muted">
      This SVG uses features that can be slow or heavy to draw.
      <Button size="sm" className="border border-border text-fg" onClick={() => (approveCard(card.id), onFocusPane?.())} data-canvas-render>
        Render it
      </Button>
    </div>
  ) : failed ? (
    <div data-canvas-image-error className="flex items-center gap-2 py-6 text-xs text-fg-muted">
      <ImageOff size={14} strokeWidth={1.75} className="shrink-0" />
      The image could not be shown
    </div>
  ) : (
    <img
      src={cardIpc.url(canvasId, card.id)}
      alt={cardTitle(card)}
      draggable={false}
      loading={expanded ? undefined : "lazy"}
      decoding={expanded ? undefined : "async"}
      onLoad={(e) => setSize({ w: e.currentTarget.naturalWidth, h: e.currentTarget.naturalHeight })}
      onError={() => setFailed(true)}
      // An expanded SVG fills the pane (it scales without loss); pixels are never blown up.
      className={`block min-w-0 object-contain ${expanded ? (isSvg(card) ? "h-full w-full" : "max-h-full max-w-full") : "max-w-full"}`}
      style={expanded ? undefined : { maxHeight: listHeight > 0 ? Math.round(listHeight * IMAGE_MAX_SHARE) : "60vh" }}
    />
  );

  return (
    <>
      {expanded ? (
        <div className="relative min-h-0 flex-1 bg-bg-sunken">
          <div className="absolute inset-2 flex items-center justify-center">{picture}</div>
        </div>
      ) : (
        <div className={`flex items-center justify-center bg-bg-sunken ${size || failed ? "" : "min-h-24"}`}>{picture}</div>
      )}
      <div data-canvas-image-footer className="flex shrink-0 items-center gap-3 border-t border-border px-2 py-1 text-[11px] text-fg-muted tabular-nums">
        {label && <span>{label}</span>}
        <span>{cardBytes(card.bytes)}</span>
      </div>
    </>
  );
}
