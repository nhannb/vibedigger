import assert from "node:assert/strict";
import { test } from "node:test";
import { traveller } from "./leave.ts";

/** The browser's list of entries. A move tells the traveller, as `hashchange` does. */
function browser() {
  const entries: { page: string; state: unknown }[] = [{ page: "library", state: null }];
  let at = 0;
  let unsaved = false;
  let leave: (() => void) | undefined;
  let shown = "library";
  const history = {
    get state() {
      return entries[at].state;
    },
    replaceState: (state: unknown) => void (entries[at].state = state),
    go(delta: number) {
      at += delta;
      arrive();
    },
  };
  const travel = traveller(history);
  function arrive() {
    const page = entries[at].page;
    const follow = travel(
      () => unsaved && page !== "settings",
      (go) => (leave = go),
    );
    if (follow) shown = page;
  }
  return {
    link(page: string) {
      entries.splice(++at, entries.length, { page, state: null });
      arrive();
    },
    back: () => history.go(-1),
    forward: () => history.go(1),
    change: () => (unsaved = true),
    leave: () => leave?.(),
    asked: () => leave !== undefined,
    state: () => [shown, entries[at].page, at],
  };
}

test("without changes a move is followed and nothing is asked (M5-R3)", () => {
  const tab = browser();
  tab.link("settings");
  tab.link("playlists");
  tab.back();
  assert.deepEqual([tab.state(), tab.asked()], [["settings", "settings", 1], false]);
});

for (const [name, move, target] of [
  ["a link", (tab: ReturnType<typeof browser>) => tab.link("playlists"), ["playlists", 2]],
  ["Back", (tab: ReturnType<typeof browser>) => tab.back(), ["library", 0]],
] as const) {
  test(`with changes ${name} asks, and staying leaves all as it was (M5-R3)`, () => {
    const tab = browser();
    tab.link("settings");
    tab.change();
    move(tab);
    assert.deepEqual([tab.state(), tab.asked()], [["settings", "settings", 1], true]);
    // Asked again the next time.
    move(tab);
    assert.deepEqual(tab.state(), ["settings", "settings", 1]);
    tab.leave();
    assert.deepEqual(tab.state(), [target[0], target[0], target[1]]);
  });
}

test("Forward is taken back and made again as well (M5-R3)", () => {
  const tab = browser();
  tab.link("settings");
  tab.link("discover");
  tab.back();
  tab.change();
  tab.forward();
  assert.deepEqual(tab.state(), ["settings", "settings", 1]);
  tab.leave();
  assert.deepEqual(tab.state(), ["discover", "discover", 2]);
});
