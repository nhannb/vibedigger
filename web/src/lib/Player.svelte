<script lang="ts">
  import { untrack } from "svelte";
  import { get, type AlbumDetail } from "./api.ts";
  import Icon from "./Icon.svelte";
  import { ended, failed, keep, player, skipTo, stop } from "./player.svelte.ts";
  import { picker } from "./playlists.svelte.ts";

  const song = $derived(player.preview ? undefined : player.queue.songs[player.queue.at]);
  const title = $derived(player.preview?.title ?? song?.title);
  const url = $derived(
    player.preview?.url ?? (song?.file === undefined ? undefined : `/api/files/${song.file}/audio`),
  );

  let audio = $state<HTMLAudioElement>();
  /** The element knows the song, so its time and state mean something. */
  let ready = false;
  let kept = 0;

  function resume() {
    audio?.play().catch((reason: Error) => {
      // The browser wants a click first. Other failures reach `onerror`.
      if (reason.name === "NotAllowedError") player.playing = false;
    });
  }

  $effect(() => {
    const element = audio;
    const source = url;
    void player.turn;
    if (!element) return;
    untrack(() => {
      ready = false;
      element.volume = player.volume;
      if (source === undefined) {
        element.removeAttribute("src");
        element.load();
        return;
      }
      element.src = source;
      if (player.playing) resume();
    });
  });

  $effect(() => {
    const wanted = player.playing;
    // Not only when `ready`: some browsers load nothing until they are told to play.
    if (!audio?.getAttribute("src")) return;
    if (!wanted) audio.pause();
    // An element that failed to load is loaded again, and then plays.
    else if (audio.error) untrack(() => player.turn++);
    else if (audio.paused) resume();
  });

  // A song from a track list has no file yet. Its album knows it.
  $effect(() => {
    const wanted = song;
    if (!wanted || wanted.file !== undefined) return;
    let current = true;
    get<AlbumDetail>(`albums/${wanted.albumId}`)
      .then((album) => {
        if (!current) return;
        const found = album.songs.find(
          (s) => s.track_id === wanted.track && s.file_id !== null && !s.missing,
        );
        if (found) wanted.file = found.file_id!;
        else failed();
      })
      .catch(() => current && failed());
    return () => {
      current = false;
    };
  });

  function loaded() {
    ready = true;
    if (audio && !player.preview && player.time > 0) audio.currentTime = player.time;
  }

  function progress() {
    if (!ready || !audio || player.preview) return;
    player.time = audio.currentTime;
    if (Math.abs(player.time - kept) >= 5) {
      kept = player.time;
      keep();
    }
  }

  let height = $state(0);
</script>

<svelte:window onpagehide={keep} />

{#if player.message}<div role="status">
    {player.message} <button type="button" onclick={() => (player.message = "")}>Dismiss</button>
  </div>{/if}
<div style:height={height + "px"}></div>
<div class="player" hidden={title === undefined} bind:offsetHeight={height}>
  <span>
    {title}<span class="quiet">{player.preview && !player.preview.own ? " Preview" : ""}</span>
  </span>
  <audio
    bind:this={audio}
    controls
    preload="metadata"
    controlslist="nodownload"
    aria-label={title}
    onloadedmetadata={loaded}
    ontimeupdate={progress}
    onplay={() => (player.playing = true)}
    onpause={() => {
      // The end of a song pauses it too, and the next one is to play.
      if (!ready || audio?.ended) return;
      player.playing = false;
      keep();
    }}
    onvolumechange={() => {
      player.volume = audio!.volume;
      keep();
    }}
    onended={ended}
    onerror={() => audio?.getAttribute("src") && failed()}
  ></audio>
  {#if song && player.queue.at + 1 < player.queue.songs.length}<button
      class="icon-action"
      title="Next track"
      aria-label="Next track"
      onclick={() => skipTo(player.queue.at + 1)}
    >
      <Icon name="next" />
    </button>{/if}
  {#if song && !song.elsewhere}<button
      class="icon-action"
      title="Add to playlist"
      aria-label="Add to playlist"
      onclick={() => (picker.item = { track: song.track })}
    >
      <Icon name="addList" />
    </button>{/if}
  <button type="button" class="icon-action" title="Stop" aria-label="Stop" onclick={stop}>
    <Icon name="stop" />
  </button>
</div>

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
  .player[hidden] {
    display: none;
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
