<script lang="ts">
  import { tick, untrack } from "svelte";
  import { MediaQuery } from "svelte/reactivity";
  import { get } from "./api.ts";
  import { keepsEscape, place } from "./controls.ts";
  import Cover from "./Cover.svelte";
  import { initials, length } from "./format.ts";
  import Icon from "./Icon.svelte";
  import { connect, describe, playbackState, position } from "./media.ts";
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
  import { cover, popped, uncover } from "./view.ts";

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

  const phone = new MediaQuery("max-width: 47.5rem");
  /** The Now playing view of a phone. */
  let view = $state<HTMLDialogElement>();
  /** It is open, and stays so when the phone is turned and counts as wide. */
  let viewing = $state(false);
  // After a reload the entry of a view that is gone is still there.
  uncover(history);

  function show() {
    viewing = true;
    view?.showModal();
    cover(history);
  }

  async function closed() {
    if (!viewing) return;
    viewing = false;
    uncover(history);
    await tick();
    // What opened it may be gone: after a turn of the phone, or with the last song.
    if (document.activeElement !== document.body) return;
    const play = document.querySelector<HTMLElement>(".player .main");
    (play ?? document.getElementById("main"))?.focus({ preventScroll: true });
  }

  // The view goes with the last thing to play. It is closed while it is still there.
  $effect.pre(() => {
    if (title === undefined)
      untrack(() => {
        view?.close();
        void closed();
      });
  });

  /** A link of the view takes the place of the view's entry, so that Back returns past it. */
  function go(event: MouseEvent) {
    if (!view?.open || event.metaKey || event.ctrlKey || event.shiftKey) return;
    event.preventDefault();
    location.replace((event.currentTarget as HTMLAnchorElement).href);
    view.close();
  }

  async function stopPreview() {
    stop();
    await tick();
    if (title === undefined && document.activeElement === document.body)
      document.getElementById("main")?.focus({ preventScroll: true });
  }

  const media = "mediaSession" in navigator ? navigator.mediaSession : undefined;
  $effect(() => {
    if (!media) return;
    media.metadata =
      title === undefined ? null : new MediaMetadata(describe(song, player.preview?.title));
  });
  $effect(() => {
    if (media) media.playbackState = playbackState(title !== undefined, player.playing);
  });
  $effect(() => {
    const single = !song;
    connect(
      media,
      title === undefined
        ? undefined
        : {
            play: () => player.playing || playPause(),
            pause: () => player.playing && playPause(),
            previous: single ? undefined : back,
            next: single ? undefined : next,
            seek,
            now: () => now,
          },
    );
  });
  $effect(() => position(media, now, total));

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
  /** For what has to stay above the player, such as the Save bar of the settings. */
  $effect(() => document.documentElement.style.setProperty("--player-height", `${height}px`));
</script>

<svelte:window
  onpagehide={keep}
  onkeydown={escape}
  onpopstate={() =>
    popped(history, view?.open ?? false, () => {
      // The playlist picker is over the view, so it goes too.
      picker.item = undefined;
      view?.close();
    })}
/>

{#snippet announcement()}
  <p class="hidden" aria-live="polite">
    {title === undefined ? "" : song ? `${song.title}, ${song.artist}` : `${title}, preview`}
  </p>
{/snippet}

{#snippet art(large = false)}
  <div class="art">
    <Cover
      title={large ? (song?.album ?? title!) : initials(song?.album ?? title!)}
      url={song ? `/api/albums/${song.albumId}/cover` : null}
    />
  </div>
{/snippet}

{#snippet links()}
  {#if song}<span class="quiet">
      <a href="#/artist/{song.artistId}" onclick={go}>{song.artist}</a> ·
      <a href="#/album/{song.albumId}" onclick={go}>{song.album}</a>
    </span>
  {:else}<span class="quiet">{player.preview?.own ? "In quarantine" : "Preview"}</span>{/if}
{/snippet}

{#snippet playButton()}
  <button
    type="button"
    class="main"
    title={player.playing ? "Pause" : "Play"}
    aria-label={player.playing ? "Pause" : "Play"}
    onclick={playPause}
  >
    <Icon name={player.playing ? "pause" : "play"} />
  </button>
{/snippet}

{#snippet nextButton()}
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
{/snippet}

{#snippet transport()}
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
      {@render playButton()}
      {@render nextButton()}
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
          onclick={stopPreview}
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
{/snippet}

{#snippet volume()}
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
{/snippet}

{#snippet message()}
  <div role="status">
    {#if player.message}<p class="message">
        {player.message}
        <button type="button" onclick={() => (player.message = "")}>Dismiss</button>
      </p>{/if}
  </div>
{/snippet}

{@render announcement()}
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
  {@render message()}
  {#if title !== undefined}
    {#if phone.current}<div class="bar slim" role="group" aria-label="Player">
        <button type="button" class="what" aria-haspopup="dialog" onclick={show}>
          {@render art()}
          <span class="names">
            <strong>{title}</strong>
            <span class="quiet">{song?.artist ?? "Preview"}</span>
          </span>
          <span class="hidden">, open Now playing</span>
        </button>
        {@render playButton()}
        {@render nextButton()}
      </div>
    {:else}<div class="bar" role="group" aria-label="Player">
        <div class="what">
          {@render art()}
          <div class="names">
            <strong>{title}</strong>
            {@render links()}
          </div>
        </div>
        {@render transport()}
        <div class="extra">
          {#if player.queue.songs.length}<button
              type="button"
              bind:this={queueButton}
              aria-expanded={open}
              onclick={() => (open = !open)}
            >
              <Icon name="queue" /> Queue · {coming} <span class="hidden">songs to come</span>
            </button>
            <!-- Right after its button, so that Tab goes into it. -->
            {#if open}<div class="panel"><Queue /></div>{/if}{/if}
          {@render volume()}
        </div>
      </div>{/if}
  {/if}
</div>

{#if (phone.current || viewing) && title !== undefined}
  <dialog class="now" bind:this={view} aria-labelledby="now-heading" onclose={closed}>
    <header>
      <h2 id="now-heading">Now playing</h2>
      <button type="button" class="icon-action" aria-label="Close" onclick={() => view?.close()}>
        <Icon name="close" />
      </button>
    </header>
    <!-- The page behind a modal view is silent to screen readers. -->
    {@render announcement()}
    {@render message()}
    {@render art(true)}
    <div class="names">
      <strong>{title}</strong>
      {@render links()}
    </div>
    {@render transport()}
    <div class="extra">{@render volume()}</div>
    {#if player.queue.songs.length}<Queue />{/if}
  </dialog>
{/if}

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
  .slim {
    display: flex;
    gap: 0.5rem;
  }
  button.what {
    flex: 1;
    justify-content: flex-start;
    padding: 0;
    border: 0;
    background: none;
    text-align: left;
  }
  .slim .art {
    width: 2.75rem;
  }
  .now {
    box-sizing: border-box;
    width: 100%;
    max-width: 100%;
    height: 100%;
    max-height: 100%;
    margin: 0;
    padding: 1rem 1rem calc(1rem + env(safe-area-inset-bottom));
    border: 0;
    background: var(--paper);
    color: var(--text);
    overflow-y: auto;
  }
  /* The page behind the view stays where it is. */
  :global(html:has(dialog.now[open])) {
    overflow: hidden;
  }
  .now {
    overscroll-behavior: contain;
  }
  .now[open] {
    display: flex;
    flex-direction: column;
    gap: 1rem;
  }
  .now > :global(*) {
    flex: none;
  }
  .now header {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }
  .now h2 {
    margin: 0;
  }
  .now .art {
    width: min(100%, 20rem, 45vh);
    align-self: center;
  }
  .now .art :global(.blank) {
    padding: 0.75rem;
  }
  .now .names {
    text-align: center;
  }
  .now .names > * {
    white-space: normal;
  }
  .now .names a {
    display: inline-block;
    min-height: 44px;
    line-height: 44px;
  }
  .now .extra {
    justify-content: center;
  }
  .now .main {
    width: 3.5rem;
    height: 3.5rem;
  }
  .now input[type="range"] {
    min-height: 44px;
  }
  .now .volume {
    width: 12rem;
  }
  @media (max-width: 47.5rem) {
    .main {
      min-width: 44px;
      min-height: 44px;
    }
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
</style>
