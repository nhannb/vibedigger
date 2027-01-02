<script lang="ts">
  import { untrack } from "svelte";
  import { get } from "./api.ts";
  import { keepsEscape, place } from "./controls.ts";
  import Cover from "./Cover.svelte";
  import { initials, length } from "./format.ts";
  import Icon from "./Icon.svelte";
  import {
    ended,
    failed,
    keep,
    next,
    player,
    previous,
    resolve,
    stop,
    toggle,
    toggleShuffle,
  } from "./player.svelte.ts";
  import Queue from "./Queue.svelte";
  import { picker } from "./playlists.svelte.ts";
  import { lookUp } from "./lookup.ts";
  import { action, needsFile, played, sought } from "./session.ts";

  const song = $derived(player.preview ? undefined : player.queue.songs[player.queue.at]);
  const title = $derived(player.preview?.title ?? song?.title);
  const url = $derived(
    player.preview?.url ??
      (!song || needsFile(player) ? undefined : `/api/files/${song.file}/audio`),
  );

  let audio = $state<HTMLAudioElement>();
  /** The element knows the song, so its time and state mean something. */
  let ready = false;
  let kept = 0;
  let settle: ReturnType<typeof setTimeout>;
  /** What the element says, for the page. */
  let now = $state(0);
  let total = $state(0);
  let muted = $state(false);
  const coming = $derived(Math.max(0, player.queue.songs.length - player.queue.at - 1));

  let open = $state(false);
  let queueButton = $state<HTMLButtonElement>();
  $effect(() => {
    if (!player.queue.songs.length) open = false;
  });
  function escape(event: KeyboardEvent) {
    if (event.key !== "Escape" || !open || event.defaultPrevented) return;
    const at = event.target as HTMLElement;
    const inDialog = at.closest?.("dialog") != null;
    if (keepsEscape({ tag: at.tagName, type: (at as HTMLInputElement).type, inDialog })) return;
    open = false;
    queueButton?.focus();
  }

  function seek(to: number) {
    now = to;
    if (!player.preview) player.time = to;
    if (!audio) return;
    // After an error the element takes no seek. It is loaded again, and starts there.
    if (audio.error) player.turn++;
    else if (ready) audio.currentTime = to;
  }

  function playPause() {
    toggle();
  }

  function back() {
    const at = player.queue.at;
    previous();
    if (player.queue.at === at) seek(0);
  }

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
      now = player.preview ? 0 : player.time;
      total = 0;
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
    if (!audio) return;
    // Not only when `ready`: some browsers load nothing until they are told to play.
    const next = action({
      hasSrc: audio.hasAttribute("src"),
      wanted,
      errored: audio.error !== null,
      paused: audio.paused,
    });
    if (next === "pause") audio.pause();
    else if (next === "play") resume();
    // A file that failed, or whose look-up did, is tried again.
    else if (next === "reload") untrack(() => player.turn++);
  });

  // A restored song may have lost its file, and some songs come without one.
  const wanted = $derived(sought(player));
  $effect(() => {
    const next = wanted;
    void player.turn;
    if (!next) return;
    let current = true;
    // A song ahead that cannot be found fails at its turn, not before.
    const give = (network = false) => current && next === song && failed(network);
    untrack(() => lookUp(next, get))
      .then((found) => {
        if (!current) return;
        if (found) resolve(next.track, found);
        else give();
      })
      // `fetch` throws a TypeError when the server cannot be reached.
      .catch((reason) => give(reason instanceof TypeError));
    return () => {
      current = false;
    };
  });

  function loaded() {
    ready = true;
    if (!audio) return;
    measure();
    if (!player.preview && player.time > 0) audio.currentTime = player.time;
  }

  /** Also later: a browser may correct the length while the file comes in. */
  function measure() {
    total = audio && Number.isFinite(audio.duration) ? audio.duration : 0;
  }

  function progress() {
    if (!ready || !audio) return;
    now = audio.currentTime;
    if (player.preview) return;
    // A seek to the stored time is no change, and an idle tab must not make one.
    if (Math.abs(audio.currentTime - player.time) < 0.5) return;
    player.time = audio.currentTime;
    if (Math.abs(player.time - kept) >= 5) {
      kept = player.time;
      keep();
    }
  }

  let height = $state(0);
</script>

<svelte:window onpagehide={keep} onkeydown={escape} />

<p class="hidden" aria-live="polite">
  {title === undefined ? "" : song ? `${song.title}, ${song.artist}` : `${title}, preview`}
</p>
<audio
  bind:this={audio}
  preload="metadata"
  onloadedmetadata={loaded}
  ondurationchange={measure}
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
    muted = audio!.muted;
    // A slider gives a step at a time, and the queue can be long.
    clearTimeout(settle);
    settle = setTimeout(keep, 500);
  }}
  onplaying={() => played(player)}
  onended={ended}
  onerror={() =>
    audio?.getAttribute("src") && failed(audio.error?.code === MediaError.MEDIA_ERR_NETWORK)}
></audio>

<div style:height={height + "px"}></div>
<div class="player" bind:offsetHeight={height}>
  <div role="status">
    {#if player.message}<p class="message">
        {player.message}
        <button type="button" onclick={() => (player.message = "")}>Dismiss</button>
      </p>{/if}
  </div>
  {#if title !== undefined}<div class="bar" role="group" aria-label="Player">
      <div class="what">
        <div class="art">
          <Cover
            title={initials(song?.album ?? title)}
            url={song ? `/api/albums/${song.albumId}/cover` : null}
          />
        </div>
        <div class="names">
          <strong>{title}</strong>
          {#if song}<span class="quiet">
              <a href="#/artist/{song.artistId}">{song.artist}</a> ·
              <a href="#/album/{song.albumId}">{song.album}</a>
            </span>
          {:else}<span class="quiet">{player.preview?.own ? "In quarantine" : "Preview"}</span>{/if}
        </div>
      </div>

      <div class="transport">
        <div class="buttons">
          <button
            type="button"
            class={["icon-action", player.queue.order && "on"]}
            title="Shuffle"
            aria-label="Shuffle"
            aria-pressed={player.queue.order !== undefined}
            disabled={!song}
            onclick={toggleShuffle}
          >
            <Icon name="shuffle" />
          </button>
          <button
            type="button"
            class="icon-action"
            title="Previous"
            aria-label="Previous"
            disabled={!song}
            onclick={back}
          >
            <Icon name="previous" />
          </button>
          <button
            type="button"
            class="main"
            title={player.playing ? "Pause" : "Play"}
            aria-label={player.playing ? "Pause" : "Play"}
            onclick={playPause}
          >
            <Icon name={player.playing ? "pause" : "play"} />
          </button>
          <button
            type="button"
            class="icon-action"
            title="Next"
            aria-label="Next"
            disabled={!song || !coming}
            onclick={next}
          >
            <Icon name="next" />
          </button>
          {#if song && !song.elsewhere}<button
              type="button"
              class="icon-action"
              title="Add to playlist"
              aria-label="Add to playlist"
              onclick={() => (picker.item = { track: song.track })}
            >
              <Icon name="addList" />
            </button>{/if}
          {#if player.preview}<button
              type="button"
              class="icon-action"
              title="Stop preview"
              aria-label="Stop preview"
              onclick={stop}
            >
              <Icon name="stop" />
            </button>{/if}
        </div>
        <div class="seek">
          <span>{length(now * 1000)}</span>
          <input
            type="range"
            min="0"
            step="1"
            {@attach (input) => place(input, total || 1, now)}
            disabled={!total}
            aria-label="Seek"
            aria-valuetext="{length(now * 1000)} of {length(total * 1000)}"
            oninput={(event) => seek(event.currentTarget.valueAsNumber)}
          />
          <span>{total ? length(total * 1000) : "–:––"}</span>
        </div>
      </div>

      <div class="extra">
        {#if player.queue.songs.length}<button
            type="button"
            bind:this={queueButton}
            aria-expanded={open}
            onclick={() => (open = !open)}
          >
            <Icon name="queue" /> Queue · {coming}<span class="hidden"> songs to come</span>
          </button>
          <!-- Right after its button, so that Tab goes into it. -->
          {#if open}<div class="panel"><Queue /></div>{/if}{/if}
        <button
          type="button"
          class="icon-action"
          title={muted ? "Unmute" : "Mute"}
          aria-label={muted ? "Unmute" : "Mute"}
          onclick={() => audio && (audio.muted = !audio.muted)}
        >
          <Icon name={muted ? "muted" : "volume"} />
        </button>
        <input
          type="range"
          class="volume"
          min="0"
          max="1"
          step="0.05"
          value={player.volume}
          aria-label="Volume"
          aria-valuetext="{Math.round(player.volume * 100)} %"
          oninput={(event) => audio && (audio.volume = event.currentTarget.valueAsNumber)}
        />
      </div>
    </div>{/if}
</div>

<style>
  .player {
    position: fixed;
    inset-inline: var(--rail-width) 0;
    z-index: 1;
    bottom: 0;
  }
  .panel {
    position: absolute;
    bottom: 100%;
    right: 0.5rem;
    width: min(28rem, calc(100% - 1rem));
    margin-bottom: 0.5rem;
  }
  .message {
    margin: 0;
    padding: 0.5rem 1rem;
    border-top: 1px solid var(--line);
    background: var(--surface);
  }
  .bar {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(0, 1.5fr) minmax(0, 1fr);
    align-items: center;
    gap: 0.5rem 1.5rem;
    padding: 0.6rem 1rem calc(0.6rem + env(safe-area-inset-bottom));
    border-top: 1px solid var(--line);
    background: var(--surface);
  }
  .what {
    display: flex;
    align-items: center;
    gap: 0.8rem;
    min-width: 0;
  }
  .art {
    flex: none;
    width: 3.5rem;
  }
  /* Too small for a title: the sleeve holds initials. */
  .art :global(.blank) {
    padding: 0.4rem;
  }
  .names {
    display: grid;
    min-width: 0;
  }
  .names > * {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .names .quiet {
    font-size: 0.85rem;
  }
  .names a {
    color: inherit;
    font-weight: 400;
  }
  .transport {
    display: grid;
    gap: 0.25rem;
  }
  .buttons,
  .extra {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 0.5rem;
  }
  .extra {
    justify-content: flex-end;
  }
  .extra button {
    white-space: nowrap;
  }
  .buttons :global(.on) {
    color: var(--accent-text);
  }
  .main {
    display: grid;
    place-items: center;
    width: 2.75rem;
    height: 2.75rem;
    padding: 0;
    border: 0;
    border-radius: 50%;
    background: var(--text);
    color: var(--paper);
  }
  .main:hover:not(:disabled) {
    background: var(--text);
    color: var(--paper);
  }
  .seek {
    display: flex;
    align-items: center;
    gap: 0.75rem;
    font: 0.79rem var(--mono);
    color: var(--quiet);
  }
  input[type="range"] {
    min-width: 0;
    padding: 0;
    /* The darker orange on a light ground, or Chrome draws the rest of the track black. */
    accent-color: var(--accent-text);
    background: transparent;
    border: 0;
  }
  .seek input {
    flex: 1;
  }
  .volume {
    width: 7rem;
  }
  @media (max-width: 70rem) {
    .bar {
      grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
    }
    .transport {
      grid-column: 1 / -1;
      grid-row: 2;
    }
  }
  /* A phone has its own volume keys, and no room for a slider. */
  @media (max-width: 47.5rem) {
    .bar {
      grid-template-columns: minmax(0, 1fr) auto;
    }
    .volume {
      display: none;
    }
  }
</style>
