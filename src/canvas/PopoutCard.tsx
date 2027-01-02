// A card in a window of its own (CONTRACT.md "Canvas", Pop-out): a slim header
// and the body as in the expanded view. The whole content of that window, which
// may call only a few commands: nothing imported here may reach the tabs, the
// prefs or the terminals, so never state.ts.
import { useEffect, useState } from "react";
import { ToastHost } from "../app/ToastHost";
import { canvas } from "../lib/ipc";
import { CardIcon, CopyButton } from "./cardParts";
import { ChartCard } from "./cards/ChartCard";
import { DocumentCard } from "./cards/DocumentCard";
import { ImageCard } from "./cards/ImageCard";
import { MediaCard } from "./cards/MediaCard";
import { cardTitle, type CanvasCard } from "./model";
import type { PopoutTarget } from "./popout";

/** canvas_card's error for a card that is gone. */
const DELETED = "This card was deleted";

type Loaded = CanvasCard | { failed: string } | null;

/** What to show after another read: a card on show stays for anything but its deletion. */
export function nextLoaded(had: Loaded, got: NonNullable<Loaded>): Loaded {
  return had && "id" in had && !("failed" in got && got.failed === DELETED) ? had : got;
}

export function PopoutCard({ target }: { target: PopoutTarget | "invalid" }) {
  const [card, setCard] = useState<Loaded>(target === "invalid" ? { failed: "This window has no card to show" } : null);
  const canvasId = target === "invalid" ? null : target.canvasId;
  const cardId = target === "invalid" ? null : target.cardId;

  useEffect(() => {
    if (!canvasId || !cardId) return;
    let gone = false;
    const load = () =>
      canvas.card(canvasId, cardId).then(
        (c) => gone || setCard((had) => nextLoaded(had, c)),
        (e) => gone || setCard((had) => nextLoaded(had, { failed: e instanceof Error ? e.message : String(e) })),
      );
    // Listen first, so a deletion in between is not missed.
    const stop = canvas.onChanged((id) => id === canvasId && void load());
    stop.catch((e) => console.warn("no canvas changes", e)).then(load);
    return () => {
      gone = true;
      stop.then((off) => off(), () => {});
    };
  }, [canvasId, cardId]);

  return (
    <>
      <PopoutView card={card} canvasId={canvasId ?? ""} />
      <ToastHost />
    </>
  );
}

/** The window's content for what was loaded. */
export function PopoutView({ card, canvasId }: { card: Loaded; canvasId: string }) {
  if (!card || "failed" in card) {
    return (
      <div data-canvas-popout={card ? "failed" : "loading"} className="flex h-full items-center justify-center bg-bg-sunken px-6 text-center text-xs text-fg-muted">
        {card ? card.failed : "Loading..."}
      </div>
    );
  }
  const title = cardTitle(card);
  return (
    <article data-canvas-popout="card" data-canvas-expanded={card.id} data-card-kind={card.kind} aria-label={title} className="flex h-full w-full flex-col bg-bg-raised text-fg">
      <div className="flex h-8 shrink-0 items-center gap-1.5 border-b border-border pr-1 pl-2">
        <CardIcon kind={card.kind} />
        <span data-card-title className="min-w-0 flex-1 truncate text-xs font-medium text-fg" title={card.origin ? `${title}\n${card.origin}` : title}>
          {title}
        </span>
        <CopyButton card={card} canvasId={canvasId} />
      </div>
      {card.kind === "image" ? (
        <ImageCard card={card} canvasId={canvasId} expanded listHeight={0} />
      ) : card.kind === "chart" ? (
        <ChartCard card={card} canvasId={canvasId} expanded />
      ) : card.kind === "document" ? (
        <DocumentCard card={card} canvasId={canvasId} expanded />
      ) : card.kind === "media" ? (
        <MediaCard card={card} canvasId={canvasId} expanded listHeight={0} />
      ) : (
        <div data-card-unsupported className="flex flex-1 items-center justify-center bg-bg-sunken px-6 text-center text-xs text-fg-muted">
          This card cannot be shown in a window of its own
        </div>
      )}
    </article>
  );
}
