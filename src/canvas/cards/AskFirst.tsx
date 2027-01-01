// What a card shows while cardRender says "ask": why, and the button that
// draws it (approvedAtom). Nothing of the card's content is requested before.
import { Button } from "../../app/ui";
import { approveCard } from "../state";

export function AskFirst({ cardId, text, button, onFocusPane }: { cardId: string; text: string; button: string; /** The clicked button goes away: the pane takes its focus. */ onFocusPane?: () => void }) {
  return (
    <div data-canvas-render-ask className="flex flex-col items-center gap-2 px-3 py-6 text-center text-xs text-fg-muted">
      {text}
      <Button size="sm" className="border border-border text-fg" onClick={() => (approveCard(cardId), onFocusPane?.())} data-canvas-render>
        {button}
      </Button>
    </div>
  );
}
