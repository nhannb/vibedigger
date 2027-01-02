import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import type { Preferences } from "./api.ts";
import { leaveText, tasks, unusable } from "./settings.ts";

const preferences = {
  max_mb: 100,
  lossless_mb_min: 15,
  lossy_mb_min: 3,
  seed_ratio: 1,
  seed_hours: 72,
} as Preferences;

test("numbers that the server can take are not complained about (M5-R3)", () => {
  assert.equal(unusable(preferences), undefined);
  // An empty torrent limit sets none.
  assert.equal(unusable({ ...preferences, seed_ratio: null, seed_hours: null }), undefined);
});

test("a field that cannot be saved is named, with its group (M5-R3)", () => {
  // An emptied number field holds null.
  const empty = null as unknown as number;
  for (const [change, field, name] of [
    [{ max_mb: empty }, "max_mb", "Track limit"],
    [{ lossless_mb_min: 0 }, "lossless_mb_min", "Lossless"],
    [{ lossy_mb_min: 1.5 }, "lossy_mb_min", "Lossy"],
    [{ seed_ratio: -1 }, "seed_ratio", "ratio"],
    [{ seed_hours: 2.5 }, "seed_hours", "hours"],
  ] as const) {
    const found = unusable({ ...preferences, ...change });
    assert.equal(found?.group, "Downloads");
    assert.equal(found?.field, field);
    assert.ok(found?.message.includes(name), found?.message);
  }
});

test("the leave question says what is not saved (M5-R3)", () => {
  assert.equal(leaveText(2, []), "Your changes to the settings have not been saved.");
  assert.equal(leaveText(0, ["Soulseek"]), "What you typed for Soulseek has not been saved.");
  assert.equal(
    leaveText(1, ["Soulseek", "Torrent client"]),
    "Your changes to the settings, and what you typed for Soulseek and Torrent client, have not been saved.",
  );
});

test("every task that can run without asking says what it will change (M5-R6)", () => {
  const rust = readFileSync(new URL("../../../src/preferences.rs", import.meta.url), "utf8");
  const fields = /pub struct Automatic \{([^}]*)\}/.exec(rust)![1];
  const names = [...fields.matchAll(/pub (\w+): bool/g)].map((match) => match[1]);
  assert.deepEqual(Object.keys(tasks).sort(), names.sort());
  for (const [name, about] of Object.values(tasks)) assert.ok(name && about);
});
