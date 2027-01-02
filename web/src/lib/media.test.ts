import assert from "node:assert/strict";
import { test } from "node:test";
import { connect, describe, position } from "./media.ts";

const song = {
  track: 1,
  title: "Tideline",
  artist: "The Lanterns",
  album: "Harbour Lights",
  albumId: 8,
  artistId: 7,
};

/** What the browser keeps of the calls. */
function fake(unsupported: string[] = []) {
  const handlers: Record<string, ((details: object) => void) | null> = {};
  const positions: object[] = [];
  return {
    handlers,
    positions,
    media: {
      setActionHandler(action: string, handler: ((details: object) => void) | null) {
        if (unsupported.includes(action)) throw new TypeError(action);
        handlers[action] = handler;
      },
      setPositionState: (state: object) => positions.push(state),
    } as unknown as MediaSession,
  };
}

test("the lock screen gets title, artist, album and cover (M4-R6)", () => {
  assert.deepEqual(describe(song), {
    title: "Tideline",
    artist: "The Lanterns",
    album: "Harbour Lights",
    artwork: [{ src: "/api/albums/8/cover" }],
  });
  assert.deepEqual(describe(undefined, "Undertow"), { title: "Undertow" });
});

test("its buttons play, pause, go back and on, and seek (M4-R6)", () => {
  const { media, handlers } = fake();
  const calls: unknown[] = [];
  connect(media, {
    play: () => calls.push("play"),
    pause: () => calls.push("pause"),
    previous: () => calls.push("previous"),
    next: () => calls.push("next"),
    seek: (to) => calls.push(to),
    now: () => 20,
  });
  handlers.play!({});
  handlers.pause!({});
  handlers.previoustrack!({});
  handlers.nexttrack!({});
  handlers.seekto!({ seekTime: 42 });
  handlers.seekforward!({});
  handlers.seekbackward!({ seekOffset: 30 });
  assert.deepEqual(calls, ["play", "pause", "previous", "next", 42, 30, 0]);
});

test("a single preview has no previous or next", () => {
  const { media, handlers } = fake();
  connect(media, { play() {}, pause() {}, seek() {}, now: () => 0 });
  assert.deepEqual([handlers.previoustrack, handlers.nexttrack], [null, null]);
});

test("a browser without the API, or without one action, still works (M4-R6)", () => {
  const controls = { play() {}, pause() {}, seek() {}, now: () => 0 };
  connect(undefined, controls);
  position(undefined, 1, 2);
  const { media, handlers } = fake(["seekto"]);
  connect(media, controls);
  assert.ok(handlers.play);
});

test("the position is given only with a known length", () => {
  const { media, positions } = fake();
  position(media, 3, 0);
  position(media, 30, 20);
  position(media, 3, 20);
  assert.deepEqual(positions, [
    { duration: 20, position: 20 },
    { duration: 20, position: 3 },
  ]);
});
