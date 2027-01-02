import assert from "node:assert/strict";
import { test } from "node:test";
import { lookUp } from "./lookup.ts";

const song = { track: 1, albumId: 8, file: 12 };
const row = (track_id: number, file_id: number) => ({
  track_id,
  file_id,
  missing: false,
  elsewhere: null,
});
const moved = { file_id: 30, album_id: 9, album: "Low Water", artist_id: 7 };

/** Answers from a table of paths, and notes what was asked. */
function server(answers: Record<string, unknown>) {
  const asked: string[] = [];
  const get = async <T>(path: string) => {
    asked.push(path);
    const answer = answers[path];
    if (answer instanceof Error) throw answer;
    return answer as T;
  };
  return { get, asked };
}

test("a song on its album keeps its file, with one request (M4-R5)", async () => {
  const { get, asked } = server({ "albums/8": { songs: [row(1, 11), row(1, 12)] } });
  assert.deepEqual(await lookUp(song, get), { file: 12 });
  assert.deepEqual(asked, ["albums/8"]);
});

test("a song that moved to another album is found by its track (M4-R5)", async () => {
  for (const album of [{ songs: [row(2, 12)] }, new Error("This does not exist.")]) {
    const { get } = server({ "albums/8": album, "tracks?id=1": { items: [moved] } });
    assert.deepEqual(await lookUp(song, get), {
      file: 30,
      albumId: 9,
      album: "Low Water",
      artistId: 7,
    });
  }
});

test("a song without a file is gone, and an unreachable server says so (M4-R7)", async () => {
  const gone = server({ "albums/8": { songs: [] }, "tracks?id=1": { items: [] } });
  assert.equal(await lookUp(song, gone.get), undefined);
  const down = server({ "albums/8": new TypeError("Failed to fetch") });
  await assert.rejects(lookUp(song, down.get), TypeError);
});
