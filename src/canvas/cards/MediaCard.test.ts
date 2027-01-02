import { createElement, isValidElement, type ComponentProps, type ReactNode } from "react";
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
    createElement(MediaBody, { card: video, expanded: false, listHeight: 500, info: { exists: true, bytes: 1024 }, src: null, asking: false, error: null, onPlay: () => {}, onCheck: () => {}, onError: () => {}, ...more }),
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

  it("names a file that is gone and offers to look again, but no Play", () => {
    for (const error of [null, { text: "the file of this card is gone", detail: "x" }]) {
      const out = draw({ info: { exists: false, bytes: 0 }, error });
      expect(out).toContain('data-canvas-media="missing"');
      expect(words(out)).toContain("File not found: /v/a clip.mp4");
      expect(out).not.toContain("data-canvas-play");
      expect(out.match(/<button/g)).toHaveLength(1);
      expect(out).toMatch(/data-canvas-media-check="true"[^>]*>Check again</);
      noPlayer(out);
    }
  });

  it("goes back to Play when Check again finds the file", () => {
    let info = { exists: false, bytes: 0 };
    const props = () => ({ card: video, expanded: false, listHeight: 500, info, src: null, asking: false, error: null, onPlay: () => {}, onCheck: () => void (info = { exists: true, bytes: 1024 }), onError: () => {} });
    /** The click handler of the element with a data attribute. */
    const click = (node: ReactNode, name: string): (() => void) | undefined => {
      if (Array.isArray(node)) return node.map((n) => click(n, name)).find(Boolean);
      if (!isValidElement<Record<string, unknown>>(node)) return undefined;
      return name in node.props ? (node.props.onClick as () => void) : click(node.props.children as ReactNode, name);
    };
    click(MediaBody(props()), "data-canvas-media-check")!();
    expect(words(draw(props()))).toBe("Video, 1.0 KB a clip.mp4 Play");
    expect(click(MediaBody(props()), "data-canvas-media-check")).toBeUndefined();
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
