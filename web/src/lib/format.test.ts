import assert from "node:assert/strict";
import { test } from "node:test";
import { initials, length } from "./format.ts";

test("a duration reads as minutes and seconds", () => {
  assert.equal(length(61_400), "1:01");
  assert.equal(length(0), "0:00");
  assert.equal(length(null), "");
});

test("a sleeve too small for a title shows initials", () => {
  assert.equal(initials("Harbour Lights at Dawn"), "HL");
  assert.equal(initials("  salt "), "S");
  assert.equal(initials("𝔄 tide"), "𝔄T");
  assert.equal(initials(""), "");
});
