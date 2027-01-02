/** The one session of this browser, kept from page to page and over a reload. */
import { flushSync } from "svelte";
import { drop, type Queue } from "./queue.ts";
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

function change(run: () => void) {
  const { queue, preview } = player;
  run();
  if (player.queue !== queue || player.preview !== preview) player.turn++;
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

export const skipTo = (at: number) => change(() => session.jumpTo(player, at));

export function forget(file: number) {
  const current = player.queue.songs[player.queue.at];
  const queue = drop(player.queue, file);
  if (queue === player.queue) return;
  player.queue = queue;
  if (current?.file === file) {
    player.time = 0;
    player.playing = false;
    player.turn++;
  }
  keep();
}
