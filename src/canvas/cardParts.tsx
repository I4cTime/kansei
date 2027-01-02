// The parts of a card's header that the pane and a pop-out window share.
import { useEffect, useRef, useState } from "react";
import { AppWindow, ChartColumn, Clapperboard, Copy, FileQuestionMark, FileText, Image, type LucideIcon } from "lucide-react";
import { IconButton } from "../app/ui";
import { copyCard } from "./cardState";
import { copyActions, kindLabel, type CanvasCard, type CardKind, type CopyAction } from "./model";

const KIND_ICON: Record<CardKind, LucideIcon> = { image: Image, chart: ChartColumn, document: FileText, page: AppWindow, media: Clapperboard };

/** The kind's icon; a kind from a newer Kansei gets one too. */
export function CardIcon({ kind }: { kind: string }) {
  const Icon = (KIND_ICON as Record<string, LucideIcon | undefined>)[kind] ?? FileQuestionMark;
  return <Icon size={13} strokeWidth={1.75} className="shrink-0 text-fg-muted" aria-label={kindLabel(kind)} />;
}

const MENU_WIDTH = 152;

/** Copy: runs the only action, or opens a menu of several. Nothing for a card with no copy action. */
export function CopyButton({ card, canvasId, onFocusPane }: { card: CanvasCard; canvasId: string; /** The clicked menu item goes away: the pane takes its focus. */ onFocusPane?: () => void }) {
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
