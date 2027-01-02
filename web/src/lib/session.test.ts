import assert from "node:assert/strict";
import { test } from "node:test";
import { fill, type Listed } from "./queue.ts";
import { ended, failed, fresh, play, preview, read, stop, write } from "./session.ts";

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
  assert.deepEqual(after, { ...session, playing: false });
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
