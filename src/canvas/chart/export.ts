// What a chart card copies: CSV, the spec as JSON, and a PNG of the drawing.
// Pure, apart from svgToPngBase64 at the end.
import { alignRows, seriesName, type ChartSpec } from "./spec";

/** Attribute of the parts of the SVG that are not in the picture (the hover marker). */
export const EXPORT_SKIP = "data-chart-skip";

/** RFC 4180: quoted when it holds a comma, a quote or a line break. */
function csvField(v: string | number | null | undefined): string {
  if (v === null || v === undefined) return "";
  const s = String(v);
  return /[",\r\n]/.test(s) ? `"${s.replace(/"/g, '""')}"` : s;
}

/** One x column, one column per series; a gap is an empty field. Lines end in CRLF. */
export function chartToCsv(spec: ChartSpec): string {
  const head = [spec.x?.label?.trim() || "x", ...spec.series.map((_, i) => seriesName(spec, i))];
  const lines = [head, ...alignRows(spec).map((r) => [r.x, ...r.values])];
  return lines.map((l) => `${l.map(csvField).join(",")}\r\n`).join("");
}

export function chartToJson(spec: ChartSpec): string {
  return JSON.stringify(spec, null, 2);
}

/** Replaces every `var(--name)` or `var(--name, fallback)` by what `read` gives for the name. */
export function inlineTokens(text: string, read: (name: string) => string): string {
  return text.replace(/var\(\s*(--[\w-]+)\s*(?:,\s*([^()]*))?\)/g, (_, name: string, fallback?: string) => read(name).trim() || fallback?.trim() || "currentColor");
}

/** Without the characters XML cannot hold: a control character in a series name would make the whole picture fail. */
export function xmlSafe(text: string): string {
  return text.replace(/[\u0000-\u0008\u000b\u000c\u000e-\u001f\ufffe\uffff]|\p{Cs}/gu, "");
}

/**
 * The drawing as a base64 PNG (no data URL prefix), `scale` times its size, on
 * the theme's raised background: the muted text would be lost on a transparent
 * one. An SVG used as an image does not see the page's styles, so the tokens
 * are written into a copy first.
 */
export async function svgToPngBase64(svg: SVGSVGElement, scale = 2): Promise<string> {
  const style = getComputedStyle(svg);
  const read = (name: string) => style.getPropertyValue(name);
  const width = svg.viewBox.baseVal?.width || svg.clientWidth;
  const height = svg.viewBox.baseVal?.height || svg.clientHeight;

  const copy = svg.cloneNode(true) as SVGSVGElement;
  copy.querySelectorAll(`[${EXPORT_SKIP}]`).forEach((el) => el.remove());
  for (const el of [copy, ...copy.querySelectorAll("*")]) {
    for (const a of Array.from(el.attributes)) {
      if (a.value.includes("var(")) el.setAttribute(a.name, inlineTokens(a.value, read));
    }
  }
  copy.removeAttribute("class");
  copy.setAttribute("xmlns", "http://www.w3.org/2000/svg");
  // Drawn at the final size, so the picture is sharp and not scaled up.
  copy.setAttribute("width", String(width * scale));
  copy.setAttribute("height", String(height * scale));

  const image = new Image();
  await new Promise<void>((resolve, reject) => {
    image.onload = () => resolve();
    image.onerror = () => reject(new Error("The chart could not be drawn as an image"));
    image.src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(xmlSafe(new XMLSerializer().serializeToString(copy)))}`;
  });
  const canvas = document.createElement("canvas");
  canvas.width = Math.round(width * scale);
  canvas.height = Math.round(height * scale);
  const ctx = canvas.getContext("2d");
  if (!ctx) throw new Error("No 2d canvas to draw the chart on");
  ctx.fillStyle = read("--bg-raised").trim() || "#ffffff";
  ctx.fillRect(0, 0, canvas.width, canvas.height);
  ctx.drawImage(image, 0, 0, canvas.width, canvas.height);
  return canvas.toDataURL("image/png").split(",")[1];
}
