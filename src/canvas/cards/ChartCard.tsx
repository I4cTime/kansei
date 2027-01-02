// A chart card's body (CONTRACT.md "Canvas", Card bodies): the stored spec,
// parsed again here, drawn by ChartView at the measured width of the card, or
// as wide as the pane, at the top of it, when expanded. The colours are CSS variables, so a theme
// change shows without a redraw.
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { ChartColumn } from "lucide-react";
import { ChartView } from "../chart/ChartView";
import { pieHeight } from "../chart/layout";
import type { ParseResult } from "../chart/spec";
import { chartExpandedHeight, chartListHeight, chartWidthBasis, type CanvasCard } from "../model";
import { loadChart } from "../cardState";

type Loaded = ParseResult | { failed: string };

export function ChartCard({ card, canvasId, expanded }: { card: CanvasCard; canvasId: string; expanded: boolean }) {
  const box = useRef<HTMLDivElement>(null);
  /** `basis`: the width the list height is taken from. */
  const [size, setSize] = useState({ w: 0, h: 0, basis: 0 });
  const [loaded, setLoaded] = useState<Loaded | null>(null);

  useEffect(() => {
    let live = true;
    setLoaded(null);
    loadChart(canvasId, card.id).then(
      (r) => live && setLoaded(r),
      (e) => live && setLoaded({ failed: e instanceof Error ? e.message : String(e) }),
    );
    return () => {
      live = false;
    };
  }, [canvasId, card.id]);

  useLayoutEffect(() => {
    const el = box.current;
    if (!el) return;
    const measure = () => {
      const [w, h] = [el.clientWidth, el.clientHeight];
      setSize((s) => (s.w === w && s.h === h ? s : { w, h, basis: chartWidthBasis(s.basis, w) }));
    };
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const spec = loaded && "ok" in loaded && loaded.ok ? loaded.spec : null;
  const width = expanded ? size.w : size.basis;
  const need = useMemo(() => (spec?.type === "pie" && width > 0 ? pieHeight(spec, width) : 0), [spec, width]);
  const height = !expanded ? chartListHeight(spec?.type ?? null, width, need) : spec ? chartExpandedHeight(spec.type, width, size.h, need) : size.h;

  const body = spec ? (
    size.w > 0 && height > 0 && <ChartView spec={spec} width={size.w} height={height} />
  ) : (
    <div className="flex items-center justify-center text-center text-xs text-fg-muted" style={{ height }}>
      {!loaded ? (
        <span data-canvas-chart-loading>Loading...</span>
      ) : "failed" in loaded ? (
        <span data-canvas-chart-failed className="flex items-center gap-2" title={loaded.failed}>
          <ChartColumn size={14} strokeWidth={1.75} className="shrink-0" />
          The chart could not be shown
        </span>
      ) : (
        !loaded.ok && (
          <span data-canvas-chart-error className="min-w-0 break-words">
            This chart could not be read: {loaded.error}
          </span>
        )
      )}
    </div>
  );

  // The measured box takes its width from the card, never from the drawing in it.
  return expanded ? (
    <div data-canvas-chart className="relative min-h-0 flex-1">
      <div ref={box} className="absolute inset-3">
        {body}
      </div>
    </div>
  ) : (
    <div data-canvas-chart className="p-2">
      <div ref={box} className="min-w-0">
        {body}
      </div>
    </div>
  );
}
