<!-- The songs of the queue: jump to one, move it, take it out, or clear them all. -->
<script lang="ts">
  import { tick } from "svelte";
  import Icon from "./Icon.svelte";
  import { clear, jumpTo, moveSong, player, removeSong } from "./player.svelte.ts";

  let list = $state<HTMLOListElement>();

  /** A row that moves or goes takes the focus with it, so it is given back. */
  async function focus(row: number, button: string) {
    await tick();
    if (!player.queue.songs.length) return leave();
    const rows = list?.children;
    if (!rows?.length) return;
    const item = rows[Math.min(row, rows.length - 1)];
    (
      item.querySelector<HTMLButtonElement>(`.${button}:not(:disabled)`) ??
      item.querySelector<HTMLButtonElement>(".jump")
    )?.focus();
  }

  /**
   * The queue is gone and its button with it, so the page takes the focus. A view that stays
   * open over the page, as for a preview, keeps it.
   */
  function leave(view = list?.closest("dialog")) {
    if (view?.isConnected) view.querySelector("button")?.focus();
    else document.getElementById("main")?.focus({ preventScroll: true });
  }

  async function empty() {
    const view = list?.closest("dialog");
    clear();
    await tick();
    leave(view);
  }

  function shift(i: number, by: number) {
    moveSong(i, by);
    void focus(i + by, by < 0 ? "up" : "down");
  }
  function take(i: number) {
    removeSong(i);
    void focus(i, "remove");
  }
</script>

<section aria-label="Queue">
  <header>
    <h2>Queue</h2>
    <button type="button" onclick={empty}>Clear</button>
  </header>
  <ol bind:this={list}>
    {#each player.queue.songs as song, i (song.track)}
      <li class={{ current: i === player.queue.at }}>
        <button
          type="button"
          class="jump"
          aria-current={i === player.queue.at ? "true" : undefined}
          onclick={() => jumpTo(i)}
        >
          <span>{song.title}</span>
          <span class="quiet">{song.artist}</span>
        </button>
        <button
          type="button"
          class="icon-action up"
          title="Move up"
          aria-label="Move {song.title} up"
          disabled={i === 0}
          onclick={() => shift(i, -1)}
        >
          <Icon name="up" />
        </button>
        <button
          type="button"
          class="icon-action down"
          title="Move down"
          aria-label="Move {song.title} down"
          disabled={i === player.queue.songs.length - 1}
          onclick={() => shift(i, 1)}
        >
          <Icon name="down" />
        </button>
        <button
          type="button"
          class="icon-action remove"
          title="Remove from queue"
          aria-label="Remove {song.title} from queue"
          onclick={() => take(i)}
        >
          <Icon name="close" />
        </button>
      </li>
    {/each}
  </ol>
</section>

<style>
  section {
    display: flex;
    flex-direction: column;
    max-height: min(28rem, 55vh);
    border: 1px solid var(--line-strong);
    border-radius: var(--radius);
    background: var(--surface);
  }
  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 0.5rem 0.75rem;
    border-bottom: 1px solid var(--line);
  }
  h2 {
    margin: 0;
    font-size: 1rem;
  }
  @media (max-width: 47.5rem) {
    /* The Now playing view scrolls, not the list in it. */
    section {
      max-height: none;
    }
  }
  ol {
    margin: 0;
    padding: 0;
    list-style: none;
    overflow-y: auto;
  }
  li {
    display: flex;
    align-items: center;
    gap: 0.25rem;
    padding: 0 0.5rem;
    border-bottom: 1px solid var(--line);
  }
  .current {
    background: var(--raised);
  }
  .jump {
    flex: 1;
    min-width: 0;
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    justify-items: start;
    padding: 0.4rem 0.25rem;
    border: 0;
    background: none;
    text-align: left;
  }
  .jump span {
    max-width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .jump .quiet {
    font-size: 0.85rem;
    font-weight: 400;
  }
  .current .jump span:first-child {
    color: var(--accent-text);
  }
</style>
