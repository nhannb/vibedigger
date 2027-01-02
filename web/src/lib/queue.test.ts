import assert from "node:assert/strict";
import { test } from "node:test";
import { back, drop, empty, fill, forward, jump, MAX, move, remove, type Listed } from "./queue.ts";

const song = (track: number, file: number | null | undefined = track + 100): Listed => ({
  track,
  title: `Song ${track}`,
  artist: "The Lanterns",
  album: "Harbour Lights",
  albumId: 8,
  artistId: 7,
  file,
});
const tracks = (queue: { songs: { track: number }[] }) => queue.songs.map((s) => s.track);
const three = [song(1), song(2), song(3)];

test("play on song 2: 2 and 3 play, previous goes to 1 (A1)", () => {
  let queue = fill(three, 1);
  assert.deepEqual([tracks(queue), queue.at], [[1, 2, 3], 1]);
  assert.equal(forward(queue)?.at, 2);
  assert.equal(forward(jump(queue, 2)), undefined);
  queue = back(queue, 1)!;
  assert.equal(queue.at, 0);
});

test("previous restarts a song after 3 s, and the first song", () => {
  assert.equal(back(fill(three, 1), 3.1), undefined);
  assert.equal(back(fill(three, 0), 0), undefined);
});

test("missing songs are left out, and the next one starts", () => {
  const queue = fill([song(1), song(2, null), song(3)], 1);
  assert.deepEqual([tracks(queue), queue.at], [[1, 3], 1]);
  assert.deepEqual(fill([song(1, null)], 0), empty);
});

test("a song with a file that is not known yet stays", () => {
  assert.deepEqual(tracks(fill([song(1, undefined)], 0)), [1]);
});

test("a song is there once, as the file that was clicked", () => {
  const queue = fill([song(1, 11), song(1, 12), song(2)], 1);
  assert.deepEqual([tracks(queue), queue.songs[0].file, queue.at], [[1, 2], 12, 0]);
});

test("shuffle takes every song once, in random order", () => {
  const queue = fill(three, 0, true, () => 0);
  assert.deepEqual([tracks(queue), queue.at], [[2, 3, 1], 0]);
});

test("at most 1,000 songs, with the clicked one among them", () => {
  const many = Array.from({ length: MAX + 500 }, (_, i) => song(i + 1));
  const first = fill(many, 10);
  assert.deepEqual([first.songs.length, first.songs[first.at].track], [MAX, 11]);
  const last = fill(many, MAX + 499);
  assert.deepEqual([last.songs.length, last.songs[last.at].track], [MAX, MAX + 500]);
});

test("removing keeps the playing song, or takes the one after it", () => {
  const queue = fill(three, 1);
  assert.deepEqual([tracks(remove(queue, 0)), remove(queue, 0).at], [[2, 3], 0]);
  assert.deepEqual([tracks(remove(queue, 2)), remove(queue, 2).at], [[1, 2], 1]);
  assert.deepEqual([tracks(remove(queue, 1)), remove(queue, 1).at], [[1, 3], 1]);
  assert.equal(remove(jump(queue, 2), 2).at, 1);
  assert.deepEqual(remove(fill([song(1)], 0), 0), empty);
});

test("moving a song keeps the playing one", () => {
  const queue = fill(three, 0);
  assert.deepEqual([tracks(move(queue, 0, 1)), move(queue, 0, 1).at], [[2, 1, 3], 1]);
  assert.deepEqual([tracks(move(queue, 2, -2)), move(queue, 2, -2).at], [[3, 1, 2], 1]);
  assert.equal(move(queue, 0, -1), queue);
});

test("a deleted file leaves the queue", () => {
  assert.deepEqual(tracks(drop(fill(three, 2), 102)), [1, 3]);
});
