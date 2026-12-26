<script lang="ts">
  import { player } from "./player.svelte.ts";
  /** Right after the click, or the browser would not allow it. */
  function start(audio: HTMLAudioElement) {
    // If it still does not, the user can start it there.
    audio.play().catch(() => {});
    return () => audio.pause();
  }

  function fail() {
    if (!player.current) return;
    player.message = player.current.isOwn
      ? `This browser cannot play the file of “${player.current.title}”.`
      : `There is no preview of “${player.current.title}” right now.`;
    player.current = undefined;
  }
</script>

{#if player.message}<div role="status">
    {player.message} <button type="button" onclick={() => (player.message = "")}>Dismiss</button>
  </div>{/if}
{#if player.current}
  <div class="player">
    <span>
      {player.current.title}<span class="quiet">{player.current.isOwn ? "" : " Preview"}</span>
    </span>
    {#key player.current.url}<audio
        src={player.current.url}
        controls
        {@attach start}
        controlslist="nodownload"
        aria-label={player.current.title}
        onended={() => (player.current = undefined)}
        onerror={fail}
      ></audio>{/key}
    <button type="button" onclick={() => (player.current = undefined)}>Stop</button>
  </div>
{/if}

<style>
  .player {
    position: sticky;
    z-index: 2;
    bottom: 0.75rem;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.5rem 1rem;
    margin-top: 1rem;
    padding: 0.6rem 1rem;
    border: 1px solid var(--line);
    border-radius: var(--radius);
    background: var(--raised);
  }
  .player audio {
    flex: 1 1 18rem;
    min-width: 0;
    height: 2.25rem;
  }
  .player > span {
    max-width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
