<!-- Decoding every file, to find the damaged ones. -->
<script lang="ts">
  import { get, send, type Health } from "./api.ts";
  import { count, number } from "./format.ts";

  let health = $state.raw<Health>();
  let error = $state("");
  let active = true;
  let starting = $state(false);
  let timer: ReturnType<typeof setTimeout>;

  async function load() {
    clearTimeout(timer);
    try {
      [health, error] = [await get<Health>("check"), ""];
      if (active && health.running) timer = setTimeout(() => void load(), 2_000);
    } catch (reason) {
      error = (reason as Error).message;
    }
  }
  async function start() {
    starting = true;
    try {
      await send("POST", "check");
    } catch (reason) {
      await load();
      if (!health?.running) error = (reason as Error).message;
      starting = false;
      return;
    }
    await load();
    starting = false;
  }
  $effect(() => {
    void load();
    return () => {
      active = false;
      clearTimeout(timer);
    };
  });
</script>

<h1>Damaged files</h1>
<p class="quiet">
  Plays every file of the library through, silently, and lists those that are damaged or cut off. It
  changes no file, and continues in the background when you leave this page.
</p>
{#if error}<p role="alert">{error}</p>{/if}
<p>
  <button type="button" disabled={starting || health?.running} onclick={start}>
    Check all files
  </button>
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
