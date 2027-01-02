import assert from "node:assert/strict";
import { test } from "node:test";
import { length } from "./format.ts";

test("a duration reads as minutes and seconds", () => {
  assert.equal(length(61_400), "1:01");
  assert.equal(length(0), "0:00");
  assert.equal(length(null), "");
});
