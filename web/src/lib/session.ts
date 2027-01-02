/** What the player does, without the page: the queue, the position, and a preview. */
import { empty, forward, MAX, type Queue, type Song } from "./queue.ts";

/** A clip or a file in quarantine. It plays alone and is not kept. */
export type Preview = { key: string; title: string; url: string; own: boolean };

export type Session = {
  queue: Queue;
  /** Seconds into the current song of the queue. */
  time: number;
  volume: number;
  playing: boolean;
  preview?: Preview;
  /** The songs of this queue that could not be played. */
  failed: number[];
  message: string;
};

export const fresh = (): Session => ({
  queue: empty,
  time: 0,
  volume: 1,
  playing: false,
  preview: undefined,
  failed: [],
  message: "",
});

function start(session: Session, queue: Queue) {
  session.queue = queue;
  session.time = 0;
}

/** A new queue, from a click on a list. */
export function play(session: Session, queue: Queue) {
  start(session, queue);
  session.preview = undefined;
  session.playing = queue.songs.length > 0;
  session.failed = [];
  session.message = "";
}

export function preview(session: Session, item: Preview) {
  session.preview = item;
  session.playing = true;
  session.message = "";
}

export function ended(session: Session) {
  if (session.preview) {
    session.preview = undefined;
    session.playing = false;
    return;
  }
  const next = forward(session.queue);
  start(session, next ?? session.queue);
  session.playing = next !== undefined;
}

/** The browser cannot play the current file, or it is gone. */
export function failed(session: Session) {
  const single = session.preview;
  if (single) {
    session.message = single.own
      ? `This browser cannot play the file of “${single.title}”.`
      : `There is no preview of “${single.title}” right now.`;
    session.preview = undefined;
    session.playing = false;
    return;
  }
  const song: Song | undefined = session.queue.songs[session.queue.at];
  if (!song) return;
  session.message = `Could not play “${song.title}”.`;
  // Paused, as after a reload: the place in the queue stays.
  if (!session.playing) return;
  if (!session.failed.includes(song.track)) session.failed.push(song.track);
  const next = forward(session.queue);
  if (next) {
    session.message = `Could not play “${song.title}”, so it was skipped.`;
    return start(session, next);
  }
  session.playing = false;
  session.time = 0;
  if (session.queue.songs.every(({ track }) => session.failed.includes(track)))
    session.message = "This browser cannot play any song in the queue.";
}

/** Ends a preview, or else clears the queue. */
export function stop(session: Session) {
  if (session.preview) session.preview = undefined;
  else {
    start(session, empty);
    session.failed = [];
    session.message = "";
  }
  session.playing = false;
}

/** What the browser keeps. A preview is not part of it. */
export const write = ({ queue, time, volume }: Session) =>
  JSON.stringify({ songs: queue.songs, at: queue.at, time, volume });

const id = (value: unknown) => Number.isSafeInteger(value) && (value as number) >= 0;
const text = (value: unknown) => typeof value === "string";

function isSong(song: Song) {
  return (
    id(song.track) &&
    id(song.albumId) &&
    id(song.artistId) &&
    text(song.title) &&
    text(song.artist) &&
    text(song.album) &&
    (song.file === undefined || id(song.file))
  );
}

/** The session of stored text, paused. Data that cannot be read is dropped. */
export function read(stored: string | null): Session {
  try {
    const { songs, at, time, volume } = JSON.parse(stored!);
    const valid =
      Array.isArray(songs) &&
      songs.length <= MAX &&
      songs.every(isSong) &&
      (songs.length ? id(at) && at < songs.length : at === -1) &&
      Number.isFinite(time) &&
      time >= 0 &&
      Number.isFinite(volume) &&
      volume >= 0 &&
      volume <= 1;
    if (valid) return { ...fresh(), queue: { songs, at }, time, volume };
  } catch {
    // Not JSON, or not an object.
  }
  return fresh();
}
