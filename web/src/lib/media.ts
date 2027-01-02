/** The lock screen and the keys of a keyboard or headset, where the browser has them. */
import type { Song } from "./queue.ts";

const SKIP = 10;

export type Controls = {
  play: () => void;
  pause: () => void;
  /** Not there for a single preview. */
  previous?: () => void;
  next?: () => void;
  seek: (to: number) => void;
  now: () => number;
};

export const describe = (song: Song | undefined, title = "") =>
  song
    ? {
        title: song.title,
        artist: song.artist,
        album: song.album,
        artwork: [{ src: `/api/albums/${song.albumId}/cover` }],
      }
    : { title };

export const playbackState = (loaded: boolean, playing: boolean): MediaSessionPlaybackState =>
  loaded ? (playing ? "playing" : "paused") : "none";

/** Without controls, as when there is nothing to play, every handler is taken away. */
export function connect(media: MediaSession | undefined, controls: Controls | undefined) {
  const { play, pause, previous, next, seek, now } = controls ?? {};
  const handlers: [MediaSessionAction, MediaSessionActionHandler | null][] = [
    ["play", play ?? null],
    ["pause", pause ?? null],
    ["previoustrack", previous ?? null],
    ["nexttrack", next ?? null],
    ["seekto", seek ? ({ seekTime }) => seekTime !== undefined && seek(seekTime) : null],
    ["seekforward", seek ? ({ seekOffset }) => seek(now!() + (seekOffset ?? SKIP)) : null],
    [
      "seekbackward",
      seek ? ({ seekOffset }) => seek(Math.max(0, now!() - (seekOffset ?? SKIP))) : null,
    ],
  ];
  for (const [action, handler] of handlers) {
    try {
      media?.setActionHandler(action, handler);
    } catch {
      // This browser does not have the action. The others still work.
    }
  }
}

export function position(media: MediaSession | undefined, now: number, duration: number) {
  // With no arguments the position of the song before is taken back.
  if (duration > 0 && Number.isFinite(duration))
    media?.setPositionState?.({ duration, position: Math.min(now, duration) });
  else media?.setPositionState?.();
}
