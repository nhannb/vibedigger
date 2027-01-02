import assert from "node:assert/strict";
import { test } from "node:test";
import {
  MAX,
  back,
  drop,
  empty,
  fileFor,
  fill,
  forward,
  jump,
  move,
  remove,
  shuffled,
  type Listed,
  unshuffled,
} from "./queue.ts";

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

test("a kept file plays only if the song still has it (M4-R5)", () => {
  const row = (track_id: number, file_id: number | null, missing = false) => ({
    track_id,
    file_id,
    missing,
    elsewhere: null,
  });
  const rows = [row(1, 11), row(1, 12), row(2, 13), row(3, 14, true)];
  assert.equal(fileFor(rows, 1, 12), 12);
  // The id now belongs to another song: this song's own file plays.
  assert.equal(fileFor(rows, 1, 13), 11);
  assert.equal(fileFor(rows, 2), 13);
  assert.equal(fileFor(rows, 3, 14), undefined);
  assert.equal(fileFor(rows, 4, 11), undefined);
  const other = { album_id: 9, album: "Low Water", file_id: 20, unsure: false };
  assert.equal(fileFor([{ ...row(5, null), elsewhere: other }], 5, 20), 20);
  assert.equal(fileFor([{ ...row(5, null), elsewhere: { ...other, unsure: true } }], 5), undefined);
});

const five = [song(1), song(2), song(3), song(4), song(5)];

test("shuffle mixes the songs to come, and off restores the order (M4-R3)", () => {
  const queue = fill(five, 1);
  const mixed = shuffled(queue, () => 0);
  assert.deepEqual([tracks(mixed), mixed.at], [[1, 2, 4, 5, 3], 1]);
  const restored = unshuffled(mixed);
  assert.deepEqual(restored, queue);
  // The playing song stays, at its place in the old order.
  const later = unshuffled(jump(mixed, 3));
  assert.deepEqual([tracks(later), later.at], [[1, 2, 3, 4, 5], 4]);
});

test("a shuffled queue keeps its old order through jumps, moves and removals (M4-R3)", () => {
  let queue = shuffled(fill(five, 0), () => 0);
  queue = remove(move(jump(queue, 1), 2, 1), 4);
  const restored = unshuffled(queue);
  assert.equal(restored.songs[restored.at].track, queue.songs[queue.at].track);
  assert.deepEqual(
    tracks(restored),
    [1, 2, 3, 4, 5].filter((n) => tracks(queue).includes(n)),
  );
});

test("a list that was started shuffled can be put in order (M4-R3)", () => {
  const queue = unshuffled(fill(three, 0, true, () => 0));
  assert.deepEqual([tracks(queue), queue.at, queue.order], [[1, 2, 3], 1, undefined]);
});
