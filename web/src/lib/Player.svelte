<script lang="ts">
  import Icon from "./Icon.svelte";
  import { picker } from "./playlists.svelte.ts";
  import { player } from "./player.svelte.ts";
  /** Right after the click, or the browser would not allow it. */
  function start(audio: HTMLAudioElement) {
    // If it still does not, the user can start it there.
    audio.play().catch(() => {});
    return () => audio.pause();
  }

  let height = $state(0);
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
  <div style:height={height + "px"}></div>
  <div class="player" bind:offsetHeight={height}>
    <span>
      {player.current.title}<span class="quiet">{player.current.isOwn ? "" : " Preview"}</span>
    </span>
    {#key player.current.url}<audio
        src={player.current.url}
        controls
        {@attach start}
        controlslist="nodownload"
        aria-label={player.current.title}
        onended={() => (player.current = player.current?.next?.())}
        onerror={fail}
      ></audio>{/key}
    {#if player.current.next}<button
        class="icon-action"
        title="Next track"
        aria-label="Next track"
        onclick={() => (player.current = player.current?.next?.())}
      >
        <Icon name="next" />
      </button>{/if}
    {#if player.current.track}<button
        class="icon-action"
        title="Add to playlist"
        aria-label="Add to playlist"
        onclick={() => {
          if (player.current?.track) picker.item = { track: player.current.track };
        }}
      >
        <Icon name="addList" />
      </button>{/if}
    <button
      type="button"
      class="icon-action"
      title="Stop"
      aria-label="Stop"
      onclick={() => (player.current = undefined)}
    >
      <Icon name="stop" />
    </button>
  </div>
{/if}

<style>
  .player {
    position: fixed;
    inset-inline: var(--rail-width) 0;

    z-index: 1;
    bottom: 0;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.5rem 1rem;

    padding: 0.6rem 1rem calc(0.6rem + env(safe-area-inset-bottom));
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
