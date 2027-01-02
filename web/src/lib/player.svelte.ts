/** The one session of this browser, kept from page to page and over a reload. */
import { flushSync } from "svelte";
import type { Found } from "./lookup.ts";
import type { Queue } from "./queue.ts";
import * as session from "./session.ts";

const KEY = "player";

function stored() {
  try {
    return localStorage.getItem(KEY);
  } catch {
    return null;
  }
}

const restored = session.read(stored());
const save = session.keeper(restored, (text) => {
  try {
    localStorage.setItem(KEY, text);
  } catch {
    // Without storage it plays, and a reload forgets it.
  }
});

/** `turn` counts the times that a song starts, so that the same file is loaded again. */
export const player = $state({ ...restored, turn: 0 });

export const keep = () => save(player);
export const resolve = (track: number, found: Found) =>
  save.quietly(player, () => session.resolved(player, track, found));

function change(run: () => void) {
  const before = session.source(player);
  run();
  if (session.source(player) !== before) player.turn++;
  keep();
  // The element is told to play before the click is over, as Safari wants it.
  flushSync();
}

export const play = (queue: Queue) => change(() => session.play(player, queue));
export const preview = (item: session.Preview) => change(() => session.preview(player, item));
export const ended = () => change(() => session.ended(player));
export const failed = (network = false) => change(() => session.failed(player, network));
export const stop = () => change(() => session.stop(player));
export const toggle = () => {
  session.toggle(player);
  flushSync();
};
export const previous = () => change(() => session.previous(player));

export const next = () => change(() => session.next(player));
export const clear = () => change(() => session.clear(player));
export const jumpTo = (at: number) => change(() => session.jumpTo(player, at));

/** Removing or moving the current song loads another only if the song changed. */
function edit(run: () => void) {
  const before = session.current(player);
  run();
  if (session.current(player) !== before) player.turn++;
  keep();
  flushSync();
}

export const removeSong = (i: number) => edit(() => session.removeSong(player, i));
export const toggleShuffle = () => edit(() => session.toggleShuffle(player));
export const moveSong = (i: number, by: number) => edit(() => session.moveSong(player, i, by));
export const forget = (file: number) => edit(() => session.forget(player, file));
