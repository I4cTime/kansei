// A page card's body (CONTRACT.md "Canvas", Page cards in a window of their
// own): what it is, and the button that opens or closes its window. The page
// itself is never drawn, parsed or requested here; it runs in a process of its
// own that Rust starts. The list and the expanded view show the same.
import { useAtomValue } from "jotai";
import { AppWindow } from "lucide-react";
import { Button } from "../../app/ui";
import { pageLabel, type CanvasCard } from "../model";
import { closePage, openPage, pagesAtom } from "../state";

export function PageCard({ card, canvasId, expanded, onFocusPane }: { card: CanvasCard; canvasId: string; expanded: boolean; /** The clicked button goes away: the pane takes its focus. */ onFocusPane?: () => void }) {
  const page = useAtomValue(pagesAtom)[card.id];
  const open = page?.status === "open";
  const opening = page?.status === "opening";
  return (
    <div data-canvas-page={page?.status ?? "closed"} className={`flex flex-col items-center justify-center gap-2 bg-bg-sunken px-3 py-5 text-center text-xs text-fg-muted ${expanded ? "flex-1" : ""}`}>
      <div className="flex items-center gap-1.5">
        <AppWindow size={14} strokeWidth={1.75} className="shrink-0" />
        {pageLabel(card)}
      </div>
      {open ? (
        <>
          <div>Open in its own window</div>
          <Button size="sm" className="border border-border" onClick={() => (void closePage(card.id, canvasId), onFocusPane?.())} data-canvas-page-close>
            Close page
          </Button>
        </>
      ) : (
        <Button size="sm" className="border border-border text-fg" disabled={opening} onClick={() => (void openPage(card.id, canvasId), onFocusPane?.())} data-canvas-open>
          {opening ? "Opening..." : "Open page"}
        </Button>
      )}
      {page?.reason && (
        <div data-canvas-page-reason className="max-w-[420px] break-words">
          {page.reason}
        </div>
      )}
    </div>
  );
}
