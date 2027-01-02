/** What the player does, without the page: the queue, the position, and a preview. */
import type { Found } from "./lookup.ts";
import {
  back,
  drop,
  empty,
  forward,
  jump,
  MAX,
  move,
  remove,
  shuffled,
  unshuffled,
  type Queue,
  type Song,
} from "./queue.ts";

/** So many failures in a row stop playback: something more than one file is wrong. */
const IN_A_ROW = 3;

/** A clip or a file in quarantine. It plays alone and is not kept. */
export type Preview = { key: string; title: string; url: string; own: boolean };

export type Session = {
  queue: Queue;
  /** Seconds into the current song of the queue. */
  time: number;
  volume: number;
  playing: boolean;
  preview?: Preview;
  /** The songs that could not be played since one last did. */
  failed: number[];
  /** Where the first of them was, to stay there if playback stops. */
  from?: { track: number; time: number };
  /** Songs whose stored file may no longer be theirs. */
  unchecked: number[];
  message: string;
};

export const fresh = (): Session => ({
  queue: empty,
  time: 0,
  volume: 1,
  playing: false,
  preview: undefined,
  failed: [],
  from: undefined,
  unchecked: [],
  message: "",
});

function forgetFailures(session: Session) {
  session.failed = [];
  session.from = undefined;
}

function start(session: Session, queue: Queue) {
  session.queue = queue;
  session.time = 0;
}

/** A new queue, from a click on a list. */
export function play(session: Session, queue: Queue) {
  start(session, queue);
  session.preview = undefined;
  session.playing = queue.songs.length > 0;
  forgetFailures(session);
  session.unchecked = [];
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

export function jumpTo(session: Session, at: number) {
  start(session, jump(session.queue, at));
  session.preview = undefined;
  session.playing = true;
  forgetFailures(session);
  session.message = "";
}

export function toggle(session: Session) {
  session.playing = !session.playing;
  if (!session.playing) return;
  forgetFailures(session);
  session.message = "";
}

/** A song is heard, so what failed before it was not more than that. */
export const played = (session: Session) => forgetFailures(session);

/** Stops at the first song of the row of failures. */
function halt(session: Session, message: string) {
  const { from, queue } = session;
  if (from) {
    const at = queue.songs.findIndex((song) => song.track === from.track);
    if (at >= 0) session.queue = jump(queue, at);
    session.time = from.time;
  }
  session.playing = false;
  session.message = message;
}

/**
 * The browser cannot play the current file, or it is gone. With `network` the server could
 * not be reached, which says nothing about the file.
 */
export function failed(session: Session, network = false) {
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
  const unreachable = "Could not reach the server, so playback stopped.";
  const alone = `Could not play “${song.title}”.`;
  // Paused, as after a reload or a stop: the place stays, and so does what was said.
  if (!session.playing) {
    if (!session.failed.length) session.message = network ? unreachable : alone;
    return;
  }
  if (network) return halt(session, unreachable);
  if (!session.failed.length) session.from = { track: song.track, time: session.time };
  if (!session.failed.includes(song.track)) session.failed.push(song.track);
  const next = forward(session.queue);
  if (next && session.failed.length < IN_A_ROW) {
    session.message = `Could not play “${song.title}”, so it was skipped.`;
    return start(session, next);
  }
  const all = session.queue.songs.every(({ track }) => session.failed.includes(track));
  halt(
    session,
    all
      ? "This browser cannot play any song in the queue."
      : session.failed.length >= IN_A_ROW
        ? "Three songs in a row could not be played, so playback stopped."
        : alone,
  );
}

const needs = (session: Session, song: Song | undefined) =>
  song !== undefined && (song.file === undefined || session.unchecked.includes(song.track));

/** The current song has no file that can be trusted yet. */
export const needsFile = (session: Session) =>
  !session.preview && needs(session, session.queue.songs[session.queue.at]);

/**
 * The song whose file is to be looked up: the current one, or else the next, so that it
 * starts without a wait, also on a locked phone.
 */
export function sought(session: Session) {
  if (session.preview) return;
  const { songs, at } = session.queue;
  return [songs[at], songs[at + 1]].find((song) => needs(session, song));
}

export function resolved(session: Session, track: number, found: Found) {
  const song = session.queue.songs.find((s) => s.track === track);
  if (song) Object.assign(song, found);
  session.unchecked = session.unchecked.filter((other) => other !== track);
}

/** What to do with the element so that it does what is wanted. */
export function action(element: {
  hasSrc: boolean;
  wanted: boolean;
  errored: boolean;
  paused: boolean;
}): "none" | "pause" | "reload" | "play" {
  const { hasSrc, wanted, errored, paused } = element;
  if (!wanted) return hasSrc && !paused ? "pause" : "none";
  if (!hasSrc || errored) return "reload";
  return paused ? "play" : "none";
}

/**
 * Writes the session only when what is kept of it has changed here, so that an idle tab
 * leaves what another one wrote. What was only looked up goes in `quietly`: by itself it
 * is not a change.
 */
export function keeper(stored: Session, save: (text: string) => void) {
  let last = write(stored);
  const keep = (session: Session) => {
    const text = write(session);
    if (text === last) return;
    save(text);
    last = text;
  };
  keep.quietly = (session: Session, change: () => void) => {
    const unchanged = write(session) === last;
    change();
    if (unchanged) last = write(session);
  };
  return keep;
}

const song = ({ queue }: Session): Song | undefined => queue.songs[queue.at];

/** Starts the song before, or this one again. */
export function previous(session: Session) {
  start(session, back(session.queue, session.time) ?? session.queue);
  forgetFailures(session);
  session.message = "";
}

/** Starts the song after, if there is one. A paused player stays paused, as with Previous. */
export function next(session: Session) {
  const queue = forward(session.queue);
  if (!queue) return;
  start(session, queue);
  forgetFailures(session);
  session.message = "";
}

/** What is played from: a new one of these starts the sound over. */
export const source = ({ preview, queue }: Session) => preview ?? queue;

/** The same for an edit of the queue, which only another current song does. */
export const current = ({ preview, queue }: Session) => preview ?? queue.songs[queue.at];

/** Takes songs out. If the current one goes, the one after it takes its place. */
function without(session: Session, queue: Queue) {
  const current = song(session);
  session.queue = queue;
  if (song(session) === current) return;
  session.time = 0;
  if (!session.queue.songs.length) session.playing = false;
}

export function removeSong(session: Session, i: number) {
  const { at, songs } = session.queue;
  const last = i === at && at === songs.length - 1;
  without(session, remove(session.queue, i));
  if (last) session.playing = false;
}

/** The songs of a deleted file leave the queue, and it stops if one was playing. */
export function forget(session: Session, file: number) {
  const current = song(session);
  without(session, drop(session.queue, file));
  if (current?.file === file) session.playing = false;
}

export function moveSong(session: Session, i: number, by: number) {
  session.queue = move(session.queue, i, by);
}

export function toggleShuffle(session: Session) {
  const { queue } = session;
  session.queue = queue.order ? unshuffled(queue) : shuffled(queue);
}

/** Empties the queue. A preview that plays goes on. */
export function clear(session: Session) {
  start(session, empty);
  forgetFailures(session);
  session.unchecked = [];
  session.message = "";
  if (!session.preview) session.playing = false;
}

/** Ends a preview, or else clears the queue. */
export function stop(session: Session) {
  if (!session.preview) return clear(session);
  session.preview = undefined;
  session.playing = false;
}

/** What the browser keeps. A preview is not part of it. */
export const write = ({ queue, time, volume }: Session) =>
  JSON.stringify({ ...queue, time, volume });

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
    const { songs, at, order, time, volume } = JSON.parse(stored!);
    const valid =
      Array.isArray(songs) &&
      songs.length <= MAX &&
      songs.every(isSong) &&
      (songs.length ? id(at) && at < songs.length : at === -1) &&
      (order === undefined || (Array.isArray(order) && order.length <= MAX && order.every(id))) &&
      Number.isFinite(time) &&
      time >= 0 &&
      Number.isFinite(volume) &&
      volume >= 0 &&
      volume <= 1;
    const queue = order === undefined ? { songs, at } : { songs, at, order };
    if (valid) {
      const unchecked = songs.filter((s: Song) => s.file !== undefined).map((s: Song) => s.track);
      return { ...fresh(), queue, time, volume, unchecked };
    }
  } catch {
    // Not JSON, or not an object.
  }
  return fresh();
}
