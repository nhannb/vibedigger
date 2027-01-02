import assert from "node:assert/strict";
import { test } from "node:test";
import { changes } from "./changes.ts";

const saved = {
  upgrade: false,
  max_mb: 100,
  targets: [{ label: "FLAC" }, { label: "MP3" }],
  automatic: { rename: false, retag: false },
};

test("what is as it was saved is no change, so no Save bar (M5-R3)", () => {
  assert.deepEqual(changes(saved, structuredClone(saved)), []);
});

test("each setting that differs is one change (M5-R3)", () => {
  const now = structuredClone(saved);
  now.max_mb = 200;
  now.targets.reverse();
  now.automatic.rename = true;
  now.automatic.retag = true;
  assert.deepEqual(changes(saved, now), [
    "max_mb",
    "targets",
    "automatic.rename",
    "automatic.retag",
  ]);
});

test("a value put back is no change, and neither is an empty field that was not there (M5-R3)", () => {
  const now = structuredClone(saved);
  now.upgrade = true;
  now.upgrade = false;
  assert.deepEqual(changes(saved, now), []);
  assert.deepEqual(changes({ url: "a" }, { url: "a", api_key: "" }), []);
  assert.deepEqual(changes({ url: "a" }, { url: "a", api_key: "k" }), ["api_key"]);
});
