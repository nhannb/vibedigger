import assert from "node:assert/strict";
import { test } from "node:test";
import { cover, covered, popped, uncover } from "./view.ts";

/** As much of the browser's history as a view over the page needs. */
function fake() {
  const entries: unknown[] = [null];
  return {
    entries,
    get state() {
      return entries.at(-1);
    },
    pushState: (state: unknown) => void entries.push(state),
    back: () => void entries.pop(),
  };
}

test("a view over the page is an entry of its own, so that Back closes it (M4-R8)", () => {
  const history = fake();
  cover(history);
  assert.deepEqual([history.entries.length, covered(history)], [2, true]);
  // Closed by its button or Escape: the entry goes too.
  uncover(history);
  assert.deepEqual([history.entries.length, covered(history)], [1, false]);
});

test("a view that Back closed takes no second entry away (M4-R8)", () => {
  const history = fake();
  cover(history);
  history.back();
  uncover(history);
  assert.equal(history.entries.length, 1);
});

// The leave guard of the settings tells which way a move went by the number of each entry.
test("the entry of a view keeps the number of the one it covers (M5-R3)", () => {
  const history = fake();
  history.pushState({ place: 3 });
  cover(history);
  assert.deepEqual(history.state, { place: 3, covered: true });
});

test("Back closes the view, and what is open over it (M4-R8)", () => {
  const history = fake();
  let closed = 0;
  cover(history);
  history.back();
  popped(history, true, () => closed++);
  assert.deepEqual([closed, history.entries.length], [1, 1]);
});

test("Forward does not stay on the entry of a view that is closed (M4-R8)", () => {
  const history = fake();
  cover(history);
  popped(history, false, () => assert.fail("nothing to close"));
  assert.equal(history.entries.length, 1);
});
