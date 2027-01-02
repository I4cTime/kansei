// What a theme puts on <html>. Apart from apply.ts, which follows the prefs and
// writes Claude Code's files: a pop-out window only paints (canvas/popoutTheme.ts).
import { paletteToTokens, TOKEN_NAMES, type Palette } from "./palette";
import type { Effects } from "./presets";

export type ThemeSource = "system" | "dark" | "light" | "omarchy" | "preset";
export type ActiveTheme = { source: ThemeSource; name: string; palette: Palette | null; effects: Effects };

const FX = ["glow", "scanlines", "square"] as const;

function setEffects(root: HTMLElement, fx: Effects) {
  for (const k of FX) {
    if (fx[k]) root.setAttribute(`data-fx-${k}`, "");
    else root.removeAttribute(`data-fx-${k}`);
  }
}

/** Put a theme on <html>: its palette, else the built-in tokens ("omarchy" without a palette is dark). */
export function paintTheme({ source, palette, effects }: ActiveTheme) {
  const root = document.documentElement;
  if (palette) {
    for (const [name, value] of Object.entries(paletteToTokens(palette))) root.style.setProperty(name, value);
    root.style.setProperty("color-scheme", palette.mode);
    root.setAttribute("data-theme", palette.mode);
    setEffects(root, effects);
    return;
  }
  for (const name of TOKEN_NAMES) root.style.removeProperty(name);
  root.style.removeProperty("color-scheme");
  setEffects(root, {});
  if (source === "system") root.removeAttribute("data-theme");
  else root.setAttribute("data-theme", source === "light" ? "light" : "dark");
}
