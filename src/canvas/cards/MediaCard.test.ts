import { createElement, type ComponentProps } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import type { CanvasCard } from "../model";

const asked = vi.hoisted(() => [] as string[]);
vi.mock("../../lib/popoutIpc", () => ({ cardIpc: { url: () => void asked.push("url"), mediaUrl: async () => void asked.push("mediaUrl"), mediaInfo: async () => void asked.push("mediaInfo") } }));
const { MediaBody, MediaCard } = await import("./MediaCard");

const video = { id: "1", kind: "media", title: "", mime: "video/mp4", media: "video", bytes: 2048, origin: "/v/a clip.mp4" } as CanvasCard;
const audio = { ...video, mime: "audio/mpeg", media: "audio", origin: "/v/song.mp3" } as CanvasCard;
const draw = (more: Partial<ComponentProps<typeof MediaBody>> = {}) => {
  asked.length = 0;
  return renderToStaticMarkup(
    createElement(MediaBody, { card: video, expanded: false, listHeight: 500, info: { exists: true, bytes: 1024 }, src: null, asking: false, error: null, onPlay: () => {}, onError: () => {}, ...more }),
  );
};
const words = (out: string) => out.replace(/<[^>]*>/g, " ").replace(/\s+/g, " ").trim();
const SRC = "http://127.0.0.1:40123/m/ticket";
const noPlayer = (out: string) => {
  expect(out).not.toMatch(/<video|<audio|<source|kcanvas:|127\.0\.0\.1/);
  expect(asked).toEqual([]);
};

describe("MediaBody", () => {
  it("says what the file is before Play, and asks for nothing of it", () => {
    const out = draw();
    expect(words(out)).toBe("Video, 1.0 KB a clip.mp4 Play");
    expect(words(draw({ card: audio }))).toBe("Audio, 1.0 KB song.mp3 Play");
    expect(out).toContain('data-canvas-media="idle"');
    noPlayer(out);
    noPlayer(renderToStaticMarkup(createElement(MediaCard, { card: video, canvasId: "c", expanded: false, listHeight: 500 })));
  });

  it("waits for Rust before Play can be pressed", () => {
    const out = draw({ info: null });
    expect(out).toMatch(/<button[^>]* disabled=""[^>]*data-canvas-play/);
    expect(words(out)).toContain("2.0 KB");
    noPlayer(out);
    const asking = draw({ asking: true });
    expect(asking).toMatch(/<button[^>]* disabled=""[^>]*data-canvas-play/);
    noPlayer(asking);
    expect(words(draw({ info: { failed: "no root" } }))).toContain("no root Play");
  });

  it("names a file that is gone and offers no Play", () => {
    for (const error of [null, { text: "the file of this card is gone", detail: "x" }]) {
      const out = draw({ info: { exists: false, bytes: 0 }, error });
      expect(out).toContain('data-canvas-media="missing"');
      expect(words(out)).toContain("File not found: /v/a clip.mp4");
      expect(out).not.toContain("<button");
      noPlayer(out);
    }
  });

  it("plays from the address Rust gave, as video or audio", () => {
    for (const expanded of [false, true]) {
      const v = draw({ src: SRC, expanded });
      expect(v).toContain('data-canvas-media="player"');
      expect(v).toMatch(/<video(?=[^>]* src="http:\/\/127\.0\.0\.1:40123\/m\/ticket")(?=[^>]* controls="")(?=[^>]* autoPlay="")(?=[^>]* playsInline="")/i);
      expect(v.includes("max-height:300px")).toBe(!expanded);
      const a = draw({ src: SRC, expanded, card: audio });
      expect(a).toMatch(/<audio(?=[^>]* src="http:\/\/127\.0\.0\.1:40123\/m\/ticket")(?=[^>]* controls="")(?=[^>]* autoPlay="")/i);
      expect(a).not.toContain("<video");
    }
    // A file that vanishes does not take the player away.
    expect(draw({ src: SRC, info: { exists: false, bytes: 0 } })).toContain("<video");
  });

  it("offers another try after an error", () => {
    const out = draw({ error: { text: "This file could not be played", detail: "no decoder (code 4)" } });
    expect(out).toContain('data-canvas-media="error"');
    expect(out).toContain('data-canvas-media-error="no decoder (code 4)"');
    expect(words(out)).toContain("This file could not be played Try again");
    noPlayer(out);
    const refused = draw({ error: { text: "could not listen", detail: "could not listen" } });
    expect(words(refused)).toBe("Video, 1.0 KB a clip.mp4 could not listen Try again");
    noPlayer(refused);
  });
});
