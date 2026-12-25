<!-- Decoding every file, to find the damaged ones. -->
<script lang="ts">
  import { get, send, type Health } from "./api.ts";
  import { count, number } from "./format.ts";

  let health = $state.raw<Health>();
  let error = $state("");
  let timer: ReturnType<typeof setTimeout>;

  async function load() {
    clearTimeout(timer);
    try {
      [health, error] = [await get<Health>("check"), ""];
      if (health.running) timer = setTimeout(() => void load(), 2_000);
    } catch (reason) {
      error = (reason as Error).message;
    }
  }
  async function start() {
    try {
      await send("POST", "check");
    } catch (reason) {
      error = (reason as Error).message;
    }
    await load();
  }
  $effect(() => {
    void load();
    return () => clearTimeout(timer);
  });
</script>

<h2>Damaged files</h2>
<p class="quiet">
  Plays every file of the library through, silently, and lists those that are damaged or cut off. It
  changes no file, and takes long on a large library.
</p>
{#if error}<p role="alert">{error}</p>{/if}
<p>
  <button type="button" disabled={health?.running} onclick={start}>Check all files</button>
  <span class="quiet" role="status">
    {#if health?.running}
      Checked {number(health.done)} of {count(health.total, "file")}…
    {:else if health?.total}
      Checked {count(health.done, "file")}.
      {#if health.damaged > 0}
        <a href="#/files/unreadable">{number(health.damaged)} damaged</a>.
      {:else}
        None is damaged.
      {/if}
    {/if}
  </span>
</p>
