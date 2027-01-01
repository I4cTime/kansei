// A page card's body (CONTRACT.md "Canvas", Pages): the stored HTML in a
// sandboxed frame from the kcanvas protocol, which also sends the policy that
// keeps it off the network. A static page shows at once; any other waits for
// "Run page", and until then there is no frame, so nothing asks for its
// content.
import { useLayoutEffect, useState, type RefObject } from "react";
import { useAtomValue } from "jotai";
import { canvas } from "../../lib/ipc";
import { cardTitle, pageFrame, pageListHeight, type CanvasCard } from "../model";
import { approvedAtom } from "../state";
import { AskFirst } from "./AskFirst";
import { useBox } from "./useBox";

/** Whether the box is within one viewport of the visible part of the list around it. */
function useNear(box: RefObject<HTMLElement | null>, on: boolean): boolean {
  const [near, setNear] = useState(false);
  useLayoutEffect(() => {
    const el = box.current;
    const list = el?.closest("[data-canvas-list]");
    if (!on || !el || !list) return;
    const [a, b] = [el.getBoundingClientRect(), list.getBoundingClientRect()];
    setNear(a.bottom >= b.top - b.height && a.top <= b.bottom + b.height);
    const io = new IntersectionObserver((seen) => setNear(seen[seen.length - 1].isIntersecting), { root: list, rootMargin: "100% 0px" });
    io.observe(el);
    return () => io.disconnect();
  }, [box, on]);
  return near;
}

export type PageCardProps = {
  card: CanvasCard;
  canvasId: string;
  expanded: boolean;
  /** False in the list while a card is expanded (listBodyLive): the box keeps its height, the frame goes. */
  live: boolean;
  onFocusPane?: () => void;
};

export function PageCard({ card, canvasId, expanded, live, onFocusPane }: PageCardProps) {
  const approved = useAtomValue(approvedAtom)[card.id] ?? false;
  const frame = pageFrame(card, approved);
  const [box, size] = useBox();
  const near = useNear(box, !expanded && !!frame);

  const body = !frame ? (
    <AskFirst cardId={card.id} text="This page has scripts or other active content, which can freeze Kansei." button="Run page" onFocusPane={onFocusPane} />
  ) : (
    // `sandbox` comes before `src`, and there is no `allow`.
    (expanded || (live && near)) && (
      <iframe
        data-canvas-frame={card.id}
        sandbox={frame.sandbox}
        referrerPolicy="no-referrer"
        title={cardTitle(card)}
        src={canvas.url(canvasId, card.id)}
        className="absolute inset-0 block h-full w-full border-0 bg-white"
        // A page is black on white unless it says otherwise, in a dark theme too.
        style={{ colorScheme: "light" }}
      />
    )
  );

  return expanded ? (
    <div data-canvas-page ref={box} className={`relative min-h-0 flex-1 ${frame ? "bg-white" : "flex items-center justify-center bg-bg-sunken"}`}>
      {body}
    </div>
  ) : (
    <div data-canvas-page ref={box} className={`relative ${frame ? "bg-white" : "bg-bg-sunken"}`} style={frame ? { height: pageListHeight(size.basis) } : undefined}>
      {body}
    </div>
  );
}
