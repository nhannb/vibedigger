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

export function connect(media: MediaSession | undefined, controls: Controls) {
  const { play, pause, previous, next, seek, now } = controls;
  const handlers: [MediaSessionAction, MediaSessionActionHandler | null][] = [
    ["play", play],
    ["pause", pause],
    ["previoustrack", previous ?? null],
    ["nexttrack", next ?? null],
    ["seekto", ({ seekTime }) => seekTime !== undefined && seek(seekTime)],
    ["seekforward", ({ seekOffset }) => seek(now() + (seekOffset ?? SKIP))],
    ["seekbackward", ({ seekOffset }) => seek(Math.max(0, now() - (seekOffset ?? SKIP)))],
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
  if (duration > 0) media?.setPositionState?.({ duration, position: Math.min(now, duration) });
}
