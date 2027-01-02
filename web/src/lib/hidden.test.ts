import assert from "node:assert/strict";
import { globSync, readFileSync } from "node:fs";
import test from "node:test";

/**
 * Svelte drops the space that starts an element, so a screen reader would run
 * the words into what is before them, as in "5songs to come". The space goes
 * before the span.
 */
test("no hidden words start with a space inside their span (M4-R11)", () => {
  const root = new URL("..", import.meta.url).pathname;
  const pages = globSync("**/*.svelte", { cwd: root });
  assert.ok(pages.includes("App.svelte"));
  const found = pages.filter((page) =>
    /<span class="hidden"[^>]*> /.test(readFileSync(root + page, "utf8")),
  );
  assert.deepEqual(found, []);
});
