// Everything a pop-out window asks of Rust (CONTRACT.md "Canvas", Pop-out), and
// the card calls the pane shares with it (ipc.ts spreads them into `canvas`).
// A pop-out has no Tauri permissions: no events, no window or plugin commands,
// and of the app's commands only POPOUT_COMMANDS. So this is the only module of
// its import graph that touches Tauri, and ipc.ts is not in it (popout.test.ts).
import { Channel, convertFileSrc, invoke } from "@tauri-apps/api/core";
import { cardUrl, type CanvasCard } from "../canvas/model";

/** The invoke guard in Rust has the same list for `canvas-*` windows. */
export const POPOUT_COMMANDS = [
  "canvas_card",
  "canvas_text",
  "canvas_copy_image",
  "canvas_copy_png",
  "canvas_path",
  "canvas_media_info",
  "canvas_media_url",
  "canvas_open_link",
  "canvas_popout_feed",
] as const;

const call = <T>(command: (typeof POPOUT_COMMANDS)[number], args: Record<string, unknown>) => invoke<T>(command, args);

/** A media card's file now. */
export type MediaInfo = { exists: boolean; bytes: number };

/** `theme` is what the main window handed to canvas_popout_theme; readTheme checks it. */
export type FeedMessage = { kind: "theme"; theme: unknown } | { kind: "changed" };

/** From a pop-out, the calls that name a card work for that window's own card only. */
export const cardIpc = {
  /** One card; rejects with "This card was deleted" when it is gone. */
  card: (canvasId: string, cardId: string) => call<CanvasCard>("canvas_card", { canvasId, cardId }),
  /** The stored text of a card (an SVG image's source, a page's HTML). */
  text: (canvasId: string, cardId: string) => call<string>("canvas_text", { canvasId, cardId }),
  /** The file a card came from while it still exists, else the stored copy. */
  path: (canvasId: string, cardId: string) => call<string>("canvas_path", { canvasId, cardId }),
  /** Put the stored image on the clipboard under its own MIME type. */
  copyImage: (canvasId: string, cardId: string) => call<null>("canvas_copy_image", { canvasId, cardId }),
  /** Put a chart card's drawing (base64 PNG, no data URL prefix) on the clipboard. */
  copyPng: (canvasId: string, cardId: string, pngBase64: string) => call<null>("canvas_copy_png", { canvasId, cardId, pngBase64 }),
  /** The card's content URL on the kcanvas protocol. */
  url: (canvasId: string, cardId: string) => cardUrl(convertFileSrc("", "kcanvas"), canvasId, cardId),
  mediaInfo: (canvasId: string, cardId: string) => call<MediaInfo>("canvas_media_info", { canvasId, cardId }),
  /** Where a media card's file plays from: Rust's listener on 127.0.0.1, as WebKitGTK plays no custom scheme. Rejects when the file is gone. */
  mediaUrl: (canvasId: string, cardId: string) => call<string>("canvas_media_url", { canvasId, cardId }),
  /** Open a document's http or https link in the browser. */
  openLink: (url: string) => call<null>("canvas_open_link", { url }),
  /** Pop-out only: the theme now and after every change, and that the window's canvas changed. A second feed replaces the first. */
  popoutFeed: (onEvent: (m: FeedMessage) => void) => {
    const channel = new Channel<FeedMessage>();
    channel.onmessage = onEvent;
    return call<null>("canvas_popout_feed", { onEvent: channel });
  },
};
