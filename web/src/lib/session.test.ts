import assert from "node:assert/strict";
import { test } from "node:test";
import { fill, type Listed } from "./queue.ts";
import {
  action,
  clear,
  current,
  ended,
  failed,
  fresh,
  jumpTo,
  keeper,
  moveSong,
  needsFile,
  next,
  play,
  played,
  preview,
  previous,
  read,
  removeSong,
  resolved,
  sought,
  source,
  stop,
  toggle,
  toggleShuffle,
  write,
} from "./session.ts";

const song = (track: number): Listed => ({
  track,
  title: `Song ${track}`,
  artist: "The Lanterns",
  album: "Harbour Lights",
  albumId: 8,
  artistId: 7,
  file: track + 100,
});
const three = () => fill([song(1), song(2), song(3)], 0);
const playing = (at = 0) => {
  const session = fresh();
  play(session, { ...three(), at });
  return session;
};
const clip = { key: "clip4", title: "Undertow", url: "/api/tracks/4/clip", own: false };

test("a reload has the same queue, song, time and volume, paused (A2)", () => {
  const session = playing(1);
  session.time = 42.5;
  session.volume = 0.3;
  const after = read(write(session));
  // Its files are to be checked again, as they may have changed.
  assert.deepEqual(after, { ...session, playing: false, unchecked: [1, 2, 3] });
});

test("damaged stored data gives an empty queue and no error (A3)", () => {
  const good = JSON.parse(write(playing(1)));
  const damaged = [
    null,
    "",
    "{",
    "null",
    "[]",
    JSON.stringify({ ...good, at: 3 }),
    JSON.stringify({ ...good, at: -1 }),
    JSON.stringify({ ...good, time: -1 }),
    JSON.stringify({ ...good, volume: 2 }),
    JSON.stringify({ ...good, songs: [{ ...good.songs[0], track: "1" }] }),
    JSON.stringify({ ...good, songs: [{ ...good.songs[0], title: 4 }] }),
    JSON.stringify({ ...good, songs: [null] }),
    JSON.stringify({ ...good, songs: Array(1001).fill(good.songs[0]) }),
  ];
  for (const text of damaged) assert.deepEqual(read(text), fresh(), String(text));
});

test("the next song follows, and the last one stays, paused", () => {
  const session = playing(1);
  session.time = 200;
  ended(session);
  assert.deepEqual([session.queue.at, session.time, session.playing], [2, 0, true]);
  ended(session);
  assert.deepEqual([session.queue.at, session.time, session.playing], [2, 0, false]);
});

test("a song that fails is named and skipped (A4)", () => {
  const session = playing(0);
  failed(session);
  assert.deepEqual([session.queue.at, session.playing], [1, true]);
  assert.match(session.message, /Song 1/);
});

test("when all songs fail, playback stops once (A5)", () => {
  const session = playing(0);
  let failures = 0;
  while (session.playing) {
    failed(session);
    failures++;
  }
  assert.equal(failures, 3);
  assert.equal(session.message, "This browser cannot play any song in the queue.");
});

test("a song that cannot load while paused keeps its place", () => {
  const session = read(write(playing(1)));
  failed(session);
  assert.deepEqual([session.queue.at, session.playing], [1, false]);
  assert.match(session.message, /Song 2/);
});

test("a preview is a single item and leaves the stored queue alone (R9)", () => {
  const session = playing(1);
  session.time = 12;
  const stored = write(session);
  preview(session, clip);
  assert.equal(write(session), stored);
  ended(session);
  assert.deepEqual([session.preview, session.playing, session.queue.at], [undefined, false, 1]);
  assert.equal(session.time, 12);
  preview(session, clip);
  failed(session);
  assert.equal(session.message, "There is no preview of “Undertow” right now.");
  assert.equal(write(session), stored);
  preview(session, clip);
  stop(session);
  assert.equal(write(session), stored);
});

test("stop clears the queue and keeps the volume", () => {
  const session = playing(1);
  session.volume = 0.5;
  stop(session);
  assert.deepEqual(session, { ...fresh(), volume: 0.5 });
});

const many = (at: number) => {
  const session = fresh();
  play(session, fill([1, 2, 3, 4, 5, 6, 7, 8].map(song), at));
  return session;
};

test("three failures in a row stop at the first of them (M4-R7)", () => {
  const session = many(4);
  session.time = 30;
  failed(session);
  failed(session);
  assert.equal(session.playing, true);
  failed(session);
  assert.deepEqual([session.queue.at, session.time, session.playing], [4, 30, false]);
  assert.match(session.message, /Three songs/);
  // The place is loaded again, paused, and fails again: the message stays.
  failed(session);
  assert.match(session.message, /Three songs/);
});

test("a song that plays ends the row of failures (M4-R7)", () => {
  const session = many(0);
  failed(session);
  failed(session);
  played(session);
  failed(session);
  failed(session);
  assert.deepEqual([session.queue.at, session.playing], [4, true]);
});

test("Play again starts a new row of failures (M4-R7)", () => {
  const session = many(0);
  failed(session);
  failed(session);
  failed(session);
  toggle(session);
  assert.deepEqual([session.playing, session.message], [true, ""]);
  failed(session);
  assert.deepEqual([session.queue.at, session.playing], [1, true]);
});

test("a network error stops in place (M4-R7)", () => {
  const session = many(4);
  session.time = 30;
  failed(session, true);
  assert.deepEqual([session.queue.at, session.time, session.playing], [4, 30, false]);
  assert.match(session.message, /reach the server/);
  toggle(session);
  failed(session);
  failed(session, true);
  assert.deepEqual([session.queue.at, session.time, session.playing], [4, 30, false]);
});

test("failures at the end of the queue keep the first one's place (M4-R7)", () => {
  const session = many(6);
  failed(session);
  failed(session);
  assert.deepEqual([session.queue.at, session.playing], [6, false]);
});

test("a tab that changed nothing writes nothing (M4-R5)", () => {
  let storage: string | null = null;
  const tab = () => {
    const session = read(storage);
    const keep = keeper(session, (text) => (storage = text));
    return { session, keep: () => keep(session) };
  };
  const idle = tab();
  const a = tab();
  play(a.session, three());
  a.keep();
  const kept = storage;
  idle.keep();
  assert.equal(storage, kept);
  // Another idle tab with the queue, while this one goes on.
  const stale = tab();
  ended(a.session);
  a.keep();
  const newer = storage;
  failed(stale.session);
  stale.keep();
  assert.equal(storage, newer);
});

test("a restored song's file is checked before it plays (M4-R5)", () => {
  const session = read(write(playing(1)));
  assert.equal(needsFile(session), true);
  resolved(session, 2, { file: 102 });
  assert.equal(needsFile(session), false);
  jumpTo(session, 2);
  assert.equal(needsFile(session), true);
  assert.equal(needsFile(playing(1)), false);
});

test("what the player does with its element", () => {
  const element = { hasSrc: true, wanted: true, errored: false, paused: true };
  assert.equal(action(element), "play");
  assert.equal(action({ ...element, paused: false }), "none");
  assert.equal(action({ ...element, errored: true }), "reload");
  // The look-up of its file failed: Play tries again.
  assert.equal(action({ ...element, hasSrc: false }), "reload");
  assert.equal(action({ ...element, wanted: false, paused: false }), "pause");
  assert.equal(action({ ...element, wanted: false }), "none");
  assert.equal(action({ ...element, wanted: false, hasSrc: false }), "none");
});

test("previous restarts after 3 s and otherwise goes back (M4-R1)", () => {
  const session = playing(1);
  session.time = 10;
  previous(session);
  assert.deepEqual([session.queue.at, session.time], [1, 0]);
  previous(session);
  assert.equal(session.queue.at, 0);
});

test("a jump in the queue starts that song (M4-R4)", () => {
  const session = playing(0);
  session.playing = false;
  session.time = 9;
  jumpTo(session, 2);
  assert.deepEqual([session.queue.at, session.time, session.playing], [2, 0, true]);
});

test("removing the playing song goes on with the one after it (M4-R4)", () => {
  const session = playing(1);
  session.time = 9;
  removeSong(session, 0);
  assert.deepEqual([session.queue.at, session.time, session.playing], [0, 9, true]);
  removeSong(session, 0);
  assert.deepEqual([session.queue.songs[0].track, session.time, session.playing], [3, 0, true]);
  removeSong(session, 0);
  assert.deepEqual([session.queue.at, session.playing], [-1, false]);
});

test("removing the playing last song stops (M4-R4)", () => {
  const session = playing(2);
  removeSong(session, 2);
  assert.deepEqual([session.queue.at, session.playing], [1, false]);
});

test("reordering keeps the song and its time (M4-R4)", () => {
  const session = playing(0);
  session.time = 9;
  moveSong(session, 0, 1);
  assert.deepEqual([session.queue.at, session.time, session.playing], [1, 9, true]);
});

test("shuffle leaves the song playing, and is kept over a reload (M4-R3, R5)", () => {
  const session = playing(1);
  session.time = 9;
  toggleShuffle(session);
  assert.deepEqual([session.queue.at, session.time, session.playing], [1, 9, true]);
  assert.deepEqual(read(write(session)).queue, session.queue);
  toggleShuffle(session);
  assert.deepEqual(session.queue, { ...three(), at: 1 });
});

test("a damaged shuffle order drops the stored queue (M4-R5)", () => {
  const session = playing(1);
  toggleShuffle(session);
  const good = JSON.parse(write(session));
  for (const order of [null, "1", [1.5], Array(1001).fill(1)])
    assert.deepEqual(read(JSON.stringify({ ...good, order })), fresh(), String(order));
});

test("the next song's file is looked up before its turn (M4-R5)", () => {
  const session = read(write(playing(0)));
  assert.equal(sought(session)?.track, 1);
  resolved(session, 1, { file: 101 });
  assert.equal(sought(session)?.track, 2);
  resolved(session, 2, { file: 102 });
  assert.equal(sought(session), undefined);
  preview(session, clip);
  assert.equal(sought(session), undefined);
});

test("a song that moved takes its new album along (M4-R5)", () => {
  const session = read(write(playing(0)));
  resolved(session, 1, { file: 30, albumId: 9, album: "Low Water", artistId: 7 });
  const { file, albumId, album } = session.queue.songs[0];
  assert.deepEqual([file, albumId, album], [30, 9, "Low Water"]);
});

test("a look-up alone does not make an idle tab write (M4-R5)", () => {
  let storage: string | null = write(playing(0));
  const session = read(storage);
  const keep = keeper(session, (text) => (storage = text));
  keep.quietly(session, () => resolved(session, 1, { file: 30 }));
  storage = "newer";
  keep(session);
  assert.equal(storage, "newer");
});

test("Previous after a stop starts a new row of failures (M4-R7)", () => {
  const session = many(4);
  failed(session);
  failed(session);
  failed(session);
  previous(session);
  assert.equal(session.queue.at, 3);
  toggle(session);
  failed(session);
  assert.deepEqual([session.queue.at, session.playing], [4, true]);
});

test("the controls after a stop on an error take back what was said (M4-R7)", () => {
  for (const control of [previous, (session: ReturnType<typeof fresh>) => jumpTo(session, 5)]) {
    const session = many(4);
    failed(session);
    failed(session);
    failed(session);
    control(session);
    assert.equal(session.message, "");
  }
});

test("Next leaves a paused player paused, as Previous does (M4-R1)", () => {
  const session = many(0);
  toggle(session);
  next(session);
  assert.deepEqual([session.queue.at, session.playing], [1, false]);
  toggle(session);
  next(session);
  assert.deepEqual([session.queue.at, session.playing], [2, true]);
});

test("Next on the last song stays there (M4-R1)", () => {
  const session = many(6);
  next(session);
  session.time = 9;
  next(session);
  assert.deepEqual([session.queue.at, session.time, session.playing], [7, 9, true]);
});

test("Clear empties the queue and leaves a preview playing (M4-R4)", () => {
  const session = many(3);
  preview(session, { key: "k", title: "Clip", url: "/clip", own: false });
  clear(session);
  assert.equal(session.queue.songs.length, 0);
  assert.deepEqual([session.preview?.key, session.playing], ["k", true]);
});

/** The player starts the sound over when what these two give has changed. */
test("work on the queue does not start a preview over (M4-R9)", () => {
  const session = many(0);
  preview(session, { key: "k", title: "Clip", url: "/clip", own: false });
  const before = [source(session), current(session)];
  removeSong(session, 0);
  assert.equal(current(session), before[1]);
  clear(session);
  assert.equal(source(session), before[0]);
  assert.equal(current(session), before[1]);
});

test("a jump in the queue ends a preview and plays the song (M4-R4)", () => {
  const session = many(0);
  preview(session, { key: "k", title: "Clip", url: "/clip", own: false });
  jumpTo(session, 2);
  assert.deepEqual([session.preview, session.queue.at, session.playing], [undefined, 2, true]);
});
