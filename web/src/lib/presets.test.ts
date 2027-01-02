import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { apply, presets, recognise, stays } from "./presets.ts";

/** What the server starts with, read from where it is written. */
const source = readFileSync(new URL("../../../src/rules/quality.rs", import.meta.url), "utf8");
const defaults = [
  ...source.matchAll(/(flac|mp3)\("([^"]+)", ([\d_]+)(?:, (?:Some\(([\d_]+)\)|None))?\)/g),
].map(([, format, label, first, rate]) => ({
  label,
  format,
  bit_depth: format === "flac" ? Number(first) : null,
  min_sample_rate: rate ? Number(rate.replaceAll("_", "")) : null,
  max_sample_rate: null,
  min_bitrate: format === "mp3" ? Number(first) : null,
}));

const balanced = () => ({
  targets: structuredClone(defaults),
  good_enough: 4,
  max_mb: 100,
  lossless_mb_min: 15,
  lossy_mb_min: 3,
});

test("the server's default preferences are Balanced (M5-R2)", () => {
  assert.equal(defaults.length, 8);
  assert.equal(recognise(balanced()), "Balanced");
});

test("each preset has the targets, good enough and limits of the spec (M5-R2)", () => {
  const labels = (name: keyof typeof presets) => presets[name].targets.map((t) => t.label);
  const good = (name: keyof typeof presets) => labels(name)[presets[name].good_enough];
  const limits = (name: keyof typeof presets) => {
    const { max_mb, lossless_mb_min, lossy_mb_min } = presets[name];
    return [max_mb, lossless_mb_min, lossy_mb_min];
  };
  assert.deepEqual(labels("Best"), [
    "FLAC 24-bit, 192 kHz",
    "FLAC 24-bit, 96 kHz",
    "FLAC 24-bit, 48 kHz",
    "FLAC 24-bit, 44.1 kHz",
    "FLAC 16-bit",
    "MP3 320",
  ]);
  assert.deepEqual([good("Best"), limits("Best")], ["FLAC 24-bit, 44.1 kHz", [500, 50, 3]]);
  assert.deepEqual([good("Balanced"), limits("Balanced")], ["FLAC 16-bit", [100, 15, 3]]);
  assert.deepEqual(labels("Small"), ["MP3 320", "MP3 256"]);
  assert.deepEqual([good("Small"), limits("Small")], ["MP3 320", [100, 15, 3]]);
});

test("values that match no preset are Custom, and recognising changes nothing (M5-R2)", () => {
  const reordered = balanced();
  reordered.targets.reverse();
  const before = structuredClone(reordered);
  assert.equal(recognise(reordered), "Custom");
  assert.deepEqual(reordered, before);
  assert.equal(recognise({ ...balanced(), max_mb: 101 }), "Custom");
  assert.equal(recognise({ ...balanced(), good_enough: 0 }), "Custom");
});

test("picking a preset sets its values and no others (M5-R2)", () => {
  const preferences = { ...balanced(), template: "{title}" };
  apply(preferences, "Small");
  assert.deepEqual([recognise(preferences), preferences.template], ["Small", "{title}"]);
  // What is changed afterwards does not change the preset.
  preferences.targets.pop();
  assert.equal(presets.Small.targets.length, 2);
});

test("Custom, once open, stays open while a typed value matches a preset (M5-R2)", () => {
  // 1,000 MB a track matches none. Erasing a zero on the way to another number gives 100.
  let open = stays(false, { ...balanced(), max_mb: 1000 });
  assert.equal(open, true);
  open = stays(open, balanced());
  assert.equal(open, true);
  // Values that are a preset do not open it by themselves.
  assert.equal(stays(false, balanced()), false);
});
