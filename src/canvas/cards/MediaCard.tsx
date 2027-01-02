// A media card's body (CONTRACT.md "Canvas", Media cards): what the file is and
// a Play button. Before Play there is no media element and nothing of the file
// is requested, because the decoders run in the app's own process. The element
// then stays until the card goes, the pane closes or shows another tab.
import { useEffect, useRef, useState, type SyntheticEvent } from "react";
import { FileMusic, FileVideo } from "lucide-react";
import { basename } from "../../panels/shared/paths";
import { Button } from "../../app/ui";
import { cardIpc, type MediaInfo } from "../../lib/popoutIpc";
import { IMAGE_MAX_SHARE, cardBytes, cardTitle, isAudio, type CanvasCard } from "../model";

/** Where each card was last, in seconds, so Play goes on there after the element was gone (expanding, another tab). */
const positions = new Map<string, number>();

type MediaCardProps = {
  card: CanvasCard;
  canvasId: string;
  expanded: boolean;
  /** In the list: another card is shown alone over it. */
  covered?: boolean;
  /** The visible height of the list in px (0 = not measured yet). */
  listHeight: number;
};

export function MediaCard({ card, canvasId, expanded, covered = false, listHeight }: MediaCardProps) {
  /** Null until Rust has answered. */
  const [info, setInfo] = useState<MediaInfo | { failed: string } | null>(null);
  /** The player's address; null while there is none. */
  const [src, setSrc] = useState<string | null>(null);
  const [asking, setAsking] = useState(false);
  const [error, setError] = useState<MediaError | null>(null);
  /** Grows to ask Rust about the file again. */
  const [asks, setAsks] = useState(0);
  const body = useRef<HTMLDivElement>(null);

  // Asked again after an error, as the file may be gone since, and when the list shows again after an expanded card.
  useEffect(() => {
    let gone = false;
    cardIpc.mediaInfo(canvasId, card.id).then(
      (i) => gone || setInfo(i),
      (e) => gone || setInfo({ failed: e instanceof Error ? e.message : String(e) }),
    );
    return () => {
      gone = true;
    };
  }, [canvasId, card.id, error, covered, asks]);

  const check = () => {
    setError(null);
    setAsks((n) => n + 1);
  };

  // Someone who comes back to the window may have put the file back.
  const missing = isMissing(info);
  useEffect(() => {
    if (!missing) return;
    window.addEventListener("focus", check);
    return () => window.removeEventListener("focus", check);
  }, [missing]);

  const play = async () => {
    setError(null);
    setAsking(true);
    try {
      setSrc(await cardIpc.mediaUrl(canvasId, card.id));
    } catch (e) {
      const text = e instanceof Error ? e.message : String(e);
      setError({ text, detail: text });
    }
    setAsking(false);
  };

  // With `src`: the address can come after the card was covered.
  useEffect(() => {
    if (covered) body.current?.querySelector<HTMLMediaElement>("audio, video")?.pause();
  }, [covered, src]);

  // A removed element could keep its decoder until it is collected.
  useEffect(() => {
    const el = src ? body.current?.querySelector<HTMLMediaElement>("audio, video") : null;
    if (!el) return;
    return () => {
      el.pause();
      el.removeAttribute("src");
      el.load();
    };
  }, [src]);

  return (
    <div ref={body} className={expanded ? "relative min-h-0 flex-1 bg-bg-sunken" : "bg-bg-sunken"}>
      <MediaBody
        card={card}
        expanded={expanded}
        listHeight={listHeight}
        info={info}
        src={src}
        asking={asking}
        error={error}
        onPlay={() => void play()}
        onCheck={check}
        onError={(detail) => {
          positions.delete(card.id);
          setSrc(null);
          setError({ text: "This file could not be played", detail });
        }}
      />
    </div>
  );
}

/** Why there is no player; `detail` is for the tooltip and the driver. */
type MediaError = { text: string; detail: string };

type MediaBodyProps = Omit<MediaCardProps, "covered" | "canvasId"> & {
  info: MediaInfo | { failed: string } | null;
  src: string | null;
  /** Play was pressed and Rust has not given the address yet. */
  asking: boolean;
  error: MediaError | null;
  onPlay: () => void;
  /** Look for a missing file again. */
  onCheck: () => void;
  onError: (detail: string) => void;
};

const isMissing = (info: MediaBodyProps["info"]) => !!info && "exists" in info && !info.exists;

/** What a media card shows for its state. */
export function MediaBody({ card, expanded, listHeight, info, src, asking, error, onPlay, onCheck, onError }: MediaBodyProps) {
  const audio = isAudio(card);
  if (src) {
    const media = {
      src,
      controls: true,
      autoPlay: true,
      "aria-label": cardTitle(card),
      onLoadedMetadata: (e: SyntheticEvent<HTMLMediaElement>) => {
        const at = positions.get(card.id);
        if (at) e.currentTarget.currentTime = at;
      },
      onTimeUpdate: (e: SyntheticEvent<HTMLMediaElement>) => void positions.set(card.id, e.currentTarget.ended ? 0 : e.currentTarget.currentTime),
      onError: (e: SyntheticEvent<HTMLMediaElement>) => {
        const err = e.currentTarget.error;
        onError(err ? `${err.message || "no message"} (code ${err.code})` : "unknown error");
      },
    };
    if (audio) {
      return (
        <div data-canvas-media="player" className={expanded ? "absolute inset-0 flex items-center justify-center p-3" : "flex justify-center p-3"}>
          <audio {...media} className="w-full max-w-[560px]" />
        </div>
      );
    }
    return (
      <div data-canvas-media="player" className={expanded ? "absolute inset-0" : "flex justify-center"}>
        <video
          {...media}
          playsInline
          className={`block object-contain ${expanded ? "h-full w-full" : "max-w-full"}`}
          style={expanded ? undefined : { maxHeight: listHeight > 0 ? Math.round(listHeight * IMAGE_MAX_SHARE) : "60vh" }}
        />
      </div>
    );
  }

  const Icon = audio ? FileMusic : FileVideo;
  const missing = isMissing(info);
  const bytes = info && "exists" in info && info.exists ? info.bytes : card.bytes;
  const state = missing ? "missing" : error !== null ? "error" : "idle";
  return (
    <div data-canvas-media={state} className={`flex flex-col items-center justify-center gap-2 px-3 py-5 text-center text-xs text-fg-muted ${expanded ? "absolute inset-0" : ""}`}>
      <div className="flex items-center gap-1.5">
        <Icon size={14} strokeWidth={1.75} className="shrink-0" />
        {audio ? "Audio" : "Video"}, {cardBytes(bytes)}
      </div>
      {missing ? (
        <>
          <div className="max-w-[420px] [overflow-wrap:anywhere]">File not found: {card.origin}</div>
          <Button size="sm" className="border border-border text-fg" onClick={onCheck} data-canvas-media-check>
            Check again
          </Button>
        </>
      ) : (
        <>
          <div className="max-w-full truncate text-fg" title={card.origin ?? undefined}>
            {card.origin ? basename(card.origin) : cardTitle(card)}
          </div>
          {error !== null && (
            <div data-canvas-media-error={error.detail} title={error.detail} className="max-w-[420px] break-words">
              {error.text}
            </div>
          )}
          {info && "failed" in info && <div className="max-w-[420px] break-words">{info.failed}</div>}
          <Button size="sm" className="border border-border text-fg" disabled={!info || asking} onClick={onPlay} data-canvas-play>
            {error !== null ? "Try again" : "Play"}
          </Button>
        </>
      )}
    </div>
  );
}
