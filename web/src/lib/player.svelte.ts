/** The one session of this browser, kept from page to page and over a reload. */
import { drop, jump, type Queue } from "./queue.ts";
import * as session from "./session.ts";

const KEY = "player";

function stored() {
  try {
    return localStorage.getItem(KEY);
  } catch {
    return null;
  }
}

/** `turn` counts the times that a song starts, so that the same file is loaded again. */
export const player = $state({ ...session.read(stored()), turn: 0 });

export function keep() {
  try {
    localStorage.setItem(KEY, session.write(player));
  } catch {
    // Without storage it plays, and a reload forgets it.
  }
}

function change(run: () => void) {
  const { queue, preview } = player;
  run();
  if (player.queue !== queue || player.preview !== preview) player.turn++;
  keep();
}

export const play = (queue: Queue) => change(() => session.play(player, queue));
export const preview = (item: session.Preview) => change(() => session.preview(player, item));
export const ended = () => change(() => session.ended(player));
export const failed = () => change(() => session.failed(player));
export const stop = () => change(() => session.stop(player));
export const toggle = () => (player.playing = !player.playing);

export function skipTo(at: number) {
  change(() => {
    player.queue = jump(player.queue, at);
    player.time = 0;
    player.playing = true;
  });
}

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
