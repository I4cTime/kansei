// A chart card's drawing (CONTRACT.md "Chart spec"): layout.ts turned into SVG.
// Colours are CSS custom properties, so a theme change needs no redraw. Nothing
// animates and nothing waits for a frame.
import { memo, useId, useMemo, useState, type PointerEvent, type Ref } from "react";
import { EXPORT_SKIP } from "./export";
import { FONT_PX, KEY_PX, layoutChart, nearestPoint, placeReadout, readoutOf, readoutSize, seriesStyle, TIP_TITLE_LINES, type ChartLayout, type Hit } from "./layout";
import type { ChartSpec } from "./spec";

type Point = { x: number; y: number };

export function ChartView({ spec, width, height, svgRef }: { spec: ChartSpec; width: number; height: number; /** The SVG, for svgToPngBase64. */ svgRef?: Ref<SVGSVGElement> }) {
  const layout = useMemo(() => layoutChart(spec, width, height), [spec, width, height]);
  // The layout is kept with the hit: after a resize or a new spec the old point is stale.
  const [hover, setHover] = useState<{ layout: ChartLayout; hit: Hit; at: Point } | null>(null);
  const live = hover && hover.layout === layout ? hover : null;

  const onMove = (e: PointerEvent<SVGSVGElement>) => {
    const box = e.currentTarget.getBoundingClientRect();
    if (!box.width || !box.height) return;
    const at = { x: ((e.clientX - box.left) * layout.width) / box.width, y: ((e.clientY - box.top) * layout.height) / box.height };
    const hit = nearestPoint(layout, at.x, at.y);
    setHover(hit && { layout, hit, at });
  };

  const count = spec.series.length;
  return (
    <div className="relative" style={{ width: layout.width, height: layout.height }}>
      <svg
        ref={svgRef}
        data-chart={spec.type}
        width={layout.width}
        height={layout.height}
        viewBox={`0 0 ${layout.width} ${layout.height}`}
        fontFamily="var(--font-ui)"
        fontSize={FONT_PX}
        className="block select-none"
        role="img"
        aria-label={`${spec.type} chart, ${count} series: ${layout.info.names.join(", ")}`}
        onPointerMove={onMove}
        onPointerDown={onMove}
        onPointerLeave={() => setHover(null)}
        onPointerCancel={() => setHover(null)}
      >
        {/* Catches the pointer between the marks. */}
        <rect width={layout.width} height={layout.height} fill="transparent" />
        <Drawing layout={layout} />
        {live && <Marker layout={layout} hit={live.hit} />}
      </svg>
      {live && <Tip layout={layout} hit={live.hit} at={live.at} />}
    </div>
  );
}

/** Everything but the hover. Memoised: the pointer never redraws it. */
const Drawing = memo(function Drawing({ layout }: { layout: ChartLayout }) {
  const clip = `chart-${useId().replace(/[^\w-]/g, "")}`;
  const { plot } = layout;
  if (layout.empty) {
    return (
      <text x={layout.width / 2} y={layout.height / 2} textAnchor="middle" fill="var(--fg-muted)">
        No data
      </text>
    );
  }
  const stacked = layout.type === "area" && layout.areas.length > 0;
  return (
    <>
      <clipPath id={clip}>
        <rect x={plot.x - 1} y={plot.y - 1} width={plot.w + 2} height={plot.h + 2} />
      </clipPath>
      <g stroke="var(--border)" strokeWidth={1} shapeRendering="crispEdges">
        {layout.grid.map((l, i) => (
          <line key={i} {...l} strokeOpacity={0.6} />
        ))}
      </g>
      <g clipPath={`url(#${clip})`}>
        {layout.areas.map((a) => (
          <path key={a.series} d={a.d} fill={seriesStyle(a.series).color} fillOpacity={seriesStyle(a.series).second ? 0.12 : 0.24} />
        ))}
        {layout.barPaths.map((b) => (
          <path key={b.series} d={b.d} fill={seriesStyle(b.series).color} fillOpacity={seriesStyle(b.series).second ? 0.5 : 1} />
        ))}
        {layout.lines.map((l) => (
          <path
            key={l.series}
            d={l.d}
            fill="none"
            stroke={seriesStyle(l.series).color}
            strokeWidth={stacked ? 1.5 : 2}
            strokeDasharray={seriesStyle(l.series).second ? "6 4" : undefined}
            strokeLinejoin="round"
            strokeLinecap={seriesStyle(l.series).second ? "butt" : "round"}
          />
        ))}
      </g>
      {layout.dots.map((p) => (
        <path
          key={p.series}
          d={p.d}
          fill="none"
          stroke={seriesStyle(p.series).color}
          strokeWidth={layout.type === "scatter" ? 7 : 6}
          strokeLinecap="round"
          strokeOpacity={seriesStyle(p.series).second ? 0.5 : layout.type === "scatter" ? 0.85 : 1}
        />
      ))}
      <g stroke="var(--border)" strokeWidth={1} shapeRendering="crispEdges">
        {layout.axes.map((l, i) => (
          <line key={i} {...l} />
        ))}
      </g>
      {layout.slices.map((s) => (
        <g key={s.index}>
          <path d={s.d} fill={s.style.color} fillOpacity={s.style.second ? 0.5 : 1} stroke="var(--bg-raised)" strokeWidth={layout.slices.length > 1 ? 1.5 : 0} strokeLinejoin="round" />
          {s.leader && <path d={s.leader} fill="none" stroke="var(--fg-muted)" strokeOpacity={0.6} strokeWidth={1} />}
        </g>
      ))}
      {layout.keys.map((k, i) => (
        <rect key={i} x={k.x} y={k.y - KEY_PX / 2} width={KEY_PX} height={KEY_PX} rx={2} fill={k.style.color} fillOpacity={k.style.second ? 0.5 : 1} />
      ))}
      <g fill="var(--fg-muted)">
        {layout.labels.map((l, i) => (
          <text key={i} x={l.x} y={l.y} textAnchor={l.anchor} transform={l.rotate ? `rotate(${l.rotate} ${l.x} ${l.y})` : undefined}>
            {l.text}
          </text>
        ))}
        {layout.legend.map((item) => (
          <g key={item.series}>
            <Swatch layout={layout} x={item.x} y={item.y} series={item.series} />
            <text x={item.x + 16} y={item.y + FONT_PX * 0.35}>
              {item.name}
            </text>
          </g>
        ))}
      </g>
    </>
  );
});

/** A legend key that looks like the mark: a line, a dot or a block. */
function Swatch({ layout, x, y, series }: { layout: ChartLayout; x: number; y: number; series: number }) {
  const s = seriesStyle(series);
  if (layout.type === "line") return <line x1={x} x2={x + 12} y1={y} y2={y} stroke={s.color} strokeWidth={2} strokeDasharray={s.second ? "5 2" : undefined} />;
  if (layout.type === "scatter") return <circle cx={x + 6} cy={y} r={3.5} fill={s.color} fillOpacity={s.second ? 0.5 : 0.85} />;
  return <rect x={x + 1} y={y - 5} width={10} height={10} rx={2} fill={s.color} fillOpacity={s.second ? 0.5 : 1} />;
}

/** The hovered point: a guide line for lines and areas, and a ring. */
function Marker({ layout, hit }: { layout: ChartLayout; hit: Hit }) {
  const { plot, type } = layout;
  const skip = { [EXPORT_SKIP]: "" };
  if (layout.pie) return <path {...skip} d={layout.slices[hit.row].d} fill="none" stroke="var(--fg)" strokeWidth={1.5} strokeLinejoin="round" pointerEvents="none" />;
  if (type === "bar") {
    const b = layout.bars.find((r) => r.series === hit.series && r.row === hit.row);
    return b ? <rect {...skip} x={b.x} y={b.y} width={b.w} height={b.h} fill="none" stroke="var(--fg)" strokeWidth={1} pointerEvents="none" /> : null;
  }
  return (
    <g {...skip} pointerEvents="none">
      {type !== "scatter" && <line x1={hit.x} x2={hit.x} y1={plot.y} y2={plot.y + plot.h} stroke="var(--fg-muted)" strokeWidth={1} strokeOpacity={0.6} shapeRendering="crispEdges" />}
      <circle cx={hit.x} cy={hit.y} r={4.5} fill={seriesStyle(hit.series).color} stroke="var(--fg)" strokeWidth={1.5} />
    </g>
  );
}

/** The readout, where placeReadout puts it (no measuring). */
function Tip({ layout, hit, at }: { layout: ChartLayout; hit: Hit; at: Point }) {
  const r = readoutOf(layout, hit);
  const size = readoutSize(r, layout.width);
  const { x, y } = placeReadout(layout, hit, at, size);
  return (
    <div
      data-chart-readout=""
      role="tooltip"
      className="pointer-events-none absolute z-10 rounded-ui border border-border bg-bg-raised px-2 py-1.5 text-[11px] leading-4 shadow-lg shadow-black/30"
      style={{ left: x, top: y, width: size.w }}
    >
      <div className="overflow-hidden break-words font-medium text-fg" style={{ display: "-webkit-box", WebkitBoxOrient: "vertical", WebkitLineClamp: TIP_TITLE_LINES }}>
        {r.title}
      </div>
      {r.rows.map((row) => (
        <div key={row.series} className={`flex items-center gap-2 ${row.active ? "text-fg" : "text-fg-muted"}`}>
          <span className="h-2 w-2 shrink-0 rounded-sm" style={{ background: row.style.color, opacity: row.style.second ? 0.5 : 1 }} />
          <span className="min-w-0 flex-1 truncate">{row.name}</span>
          <span className="shrink-0 tabular-nums">{row.value}</span>
        </div>
      ))}
    </div>
  );
}
