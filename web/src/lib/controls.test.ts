import assert from "node:assert/strict";
import { test } from "node:test";
import { keepsEscape, place } from "./controls.ts";

/** A range input cuts its value to the maximum at the moment it is set. */
function range() {
  let value = 0;
  return {
    max: "1",
    get value() {
      return String(value);
    },
    set value(next: string) {
      value = Math.min(Number(next), Number(this.max));
    },
  };
}

test("the seek bar holds a place that was known before the length (M4-R5)", () => {
  const input = range();
  place(input, 1, 40);
  place(input, 60, 40);
  assert.deepEqual([input.max, input.value], ["60", "40"]);
});

test("Escape belongs to a field or a dialog before the queue (M4-R12)", () => {
  assert.equal(keepsEscape({ tag: "INPUT", type: "search", inDialog: false }), true);
  assert.equal(keepsEscape({ tag: "TEXTAREA", inDialog: false }), true);
  assert.equal(keepsEscape({ tag: "SELECT", inDialog: false }), true);
  assert.equal(keepsEscape({ tag: "BUTTON", inDialog: true }), true);
  assert.equal(keepsEscape({ tag: "INPUT", type: "range", inDialog: false }), false);
  assert.equal(keepsEscape({ tag: "BUTTON", inDialog: false }), false);
});
