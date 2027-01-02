/** The songs to play, in order. Nothing here changes a queue that it is given. */
import type { Song as Row } from "./api.ts";

/** What is kept of a song: ids and short texts. */
export type Song = {
  track: number;
  title: string;
  artist: string;
  album: string;
  albumId: number;
  artistId: number;
  /** Not known for a song from a track list, until it is its turn. */
  file?: number;
  /** The file is on another album, so the song cannot go on a playlist. */
  elsewhere?: boolean;
};
/** A song of a list. A missing one has null for its file. */
export type Listed = Omit<Song, "file"> & { file?: number | null };
export type Queue = {
  songs: Song[];
  /** The place of the current song. -1 in an empty queue. */
  at: number;
  /** While shuffled: the tracks in the order that they had before. */
  order?: number[];
};

export const MAX = 1000;
/** Previous starts a song again after this many seconds. */
const RESTART = 3;

export const empty: Queue = { songs: [], at: -1 };

/**
 * The queue of a list, from a click on the song at `start`. Shuffled, the click's place
 * does not count.
 */
export function fill(list: Listed[], start: number, shuffle = false, random = Math.random): Queue {
  const clicked = shuffle ? undefined : list[start];
  const seen = new Set<number>();
  const songs: Song[] = [];
  let at = -1;
  list.forEach((entry, i) => {
    const { file, ...song } = entry;
    if (file === null || seen.has(song.track)) return;
    // One file for each song, and the clicked one if it is this song.
    if (clicked && clicked.file !== null && clicked.track === song.track && i !== start) return;
    seen.add(song.track);
    if (at < 0 && i >= start) at = songs.length;
    songs.push(file === undefined ? song : { ...song, file });
  });
  if (!songs.length) return empty;
  if (at < 0) at = songs.length - 1;
  if (shuffle) {
    // A shuffled list starts at any of its songs, and off gives the list's own order.
    const mixed = mix(songs, random).slice(0, MAX);
    const taken = new Set(mixed);
    return { songs: mixed, at: 0, order: songs.filter((s) => taken.has(s)).map((s) => s.track) };
  }
  const from = Math.max(0, Math.min(at, songs.length - MAX));
  return { songs: songs.slice(from, from + MAX), at: at - from };
}

function mix<T>(list: T[], random: () => number) {
  const mixed = [...list];
  for (let i = mixed.length - 1; i > 0; i--) {
    const j = Math.floor(random() * (i + 1));
    [mixed[i], mixed[j]] = [mixed[j], mixed[i]];
  }
  return mixed;
}

/** The songs to come in random order. */
export function shuffled(queue: Queue, random = Math.random): Queue {
  const { songs, at } = queue;
  return {
    songs: [...songs.slice(0, at + 1), ...mix(songs.slice(at + 1), random)],
    at,
    order: songs.map((s) => s.track),
  };
}

/** The old order again. The current song stays current. */
export function unshuffled(queue: Queue): Queue {
  const { songs, at, order } = queue;
  if (!order) return queue;
  const place = new Map(order.map((track, i) => [track, i]));
  const restored = songs.toSorted((a, b) => place.get(a.track)! - place.get(b.track)!);
  return { songs: restored, at: restored.indexOf(songs[at]) };
}

export const jump = (queue: Queue, at: number): Queue =>
  at >= 0 && at < queue.songs.length ? { ...queue, at } : queue;

/** The queue at the next song, or nothing after the last. */
export const forward = (queue: Queue): Queue | undefined =>
  queue.at + 1 < queue.songs.length ? jump(queue, queue.at + 1) : undefined;

/** The queue at the song before, or nothing if this song is to start again. */
export const back = (queue: Queue, time: number): Queue | undefined =>
  time > RESTART || queue.at <= 0 ? undefined : jump(queue, queue.at - 1);

export function remove(queue: Queue, i: number): Queue {
  const songs = queue.songs.toSpliced(i, 1);
  if (!songs.length) return empty;
  return {
    ...queue,
    songs,
    at: Math.min(i < queue.at ? queue.at - 1 : queue.at, songs.length - 1),
  };
}

export function move(queue: Queue, i: number, by: number): Queue {
  const to = i + by;
  if (to < 0 || to >= queue.songs.length) return queue;
  const songs = queue.songs.toSpliced(i, 1);
  songs.splice(to, 0, queue.songs[i]);
  return { ...queue, songs, at: songs.indexOf(queue.songs[queue.at]) };
}

/** Without the songs of a file that was deleted. */
export function drop(queue: Queue, file: number): Queue {
  for (let i = queue.songs.length - 1; i >= 0; i--)
    if (queue.songs[i].file === file) queue = remove(queue, i);
  return queue;
}

/**
 * The file of a song, from the rows of its album. `stored` is kept only while the song still
 * has it, as a file id can later be another file's.
 */
export function fileFor(
  rows: Pick<Row, "track_id" | "file_id" | "missing" | "elsewhere">[],
  track: number,
  stored?: number,
) {
  const files = rows.flatMap((row) => {
    if (row.track_id !== track || row.missing) return [];
    const other = row.elsewhere?.unsure === false ? row.elsewhere.file_id : null;
    return row.file_id ?? other ?? [];
  });
  return stored !== undefined && files.includes(stored) ? stored : files[0];
}
