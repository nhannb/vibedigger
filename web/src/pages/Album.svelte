<script lang="ts">
  import { call, get, send, type AlbumDetail, type Song } from "../lib/api.ts";
  import Cover from "../lib/Cover.svelte";
  import Find from "../lib/Find.svelte";
  import { count, length, number, quality, year } from "../lib/format.ts";

  interface Props {
    id: number;
    version: number;
    canDownload: boolean;
  }
  let { id, version, canDownload }: Props = $props();

  let album = $state.raw<AlbumDetail>();
  let error = $state("");
  let reading = $state(false);
  /** The track that is being looked for. */
  let finding = $state<number>();
  let started = $state("");

  /** One for all songs, so that only one plays at a time. */
  const player = new Audio();
  let playing = $state<number>();
  let silent = $state("");

  function stop() {
    playing = undefined;
    player.removeAttribute("src");
    player.load();
  }

  async function play(song: Song) {
    const isPlaying = playing === song.track_id;
    stop();
    silent = "";
    if (isPlaying) return;
    playing = song.track_id;
    // Asked for within the click, or the browser would not play it.
    player.src = `/api/tracks/${song.track_id}/clip`;
    try {
      await player.play();
    } catch {
      // Another click also ends up here.
      if (playing !== song.track_id) return;
      stop();
      silent = `There is no preview of “${song.title}” right now.`;
    }
  }

  // Also when the page shows another album.
  $effect(() => {
    void id;
    player.onended = stop;
    return stop;
  });

  async function load() {
    try {
      album = await get<AlbumDetail>(`albums/${id}`);
      error = "";
    } catch (reason) {
      error = (reason as Error).message;
    }
  }

  async function readSongs() {
    reading = true;
    try {
      await send("POST", `albums/${id}/songs`);
      await load();
    } catch (reason) {
      error = (reason as Error).message;
    }
    reading = false;
  }

  async function choose(method: "PUT" | "DELETE", edition: number) {
    try {
      await send(method, `albums/${edition}/target`);
      await load();
    } catch (reason) {
      error = (reason as Error).message;
    }
  }

  async function complete() {
    try {
      const { songs } = await call<{ songs: number }>("POST", `albums/${id}/complete`);
      started =
        songs === 0 ? "There is nothing to get." : `Getting ${count(songs, "song")}, one by one.`;
    } catch (reason) {
      error = (reason as Error).message;
    }
  }

  $effect(() => {
    void version;
    void load().then(() => {
      if (album?.needs_songs && !reading) void readSongs();
    });
  });

  const manyDiscs = $derived(new Set(album?.songs.map((song) => song.disc)).size > 1);
  const manyArtists = $derived(album?.songs.some((song) => song.artist !== album?.artist));
  const owned = $derived(
    new Set(
      album?.songs
        .filter((song) => song.path !== null || song.elsewhere?.unsure === false)
        .map((song) => song.track_id),
    ).size,
  );
  const total = $derived(new Set(album?.songs.map((song) => song.track_id)).size);
</script>

{#if album}
  <div class="top">
    <div class="cover">
      <Cover url={album.cover_url} title={album.title} share={total > 0 ? owned / total : 0} />
    </div>
    <div>
      <h1>{album.title}</h1>
      <p>
        <a href="#/artist/{album.artist_id}">{album.artist}</a>
        <span class="quiet">{year(album.release_date)}</span>
      </p>
      {#if total > 0}
        <p>
          {owned === total
            ? `You have all ${count(total, "song")}`
            : `You have ${number(owned)} of ${count(total, "song")}`}
        </p>
        {#if started}
          <p role="status">{started} <a href="#/downloads">Show downloads</a></p>
        {:else if canDownload && owned < total}
          <p><button type="button" onclick={complete}>Get the missing songs</button></p>
        {/if}
      {/if}
    </div>
  </div>

  {#if album.editions.length > 1}
    <h2>Editions</h2>
    <p class="quiet">
      Only one edition is completed, so that no song is downloaded twice. The most complete one is
      chosen unless you pick another.
    </p>
    <div class="scroll">
      <table>
        <thead>
          <tr><th>Edition</th><th>Year</th><th class="number">Songs</th><th>To complete</th></tr>
        </thead>
        <tbody>
          {#each album.editions as edition (edition.id)}
            <tr>
              <td>
                {#if edition.id === album.id}
                  <strong>{edition.title}</strong>
                {:else}
                  <a href="#/album/{edition.id}">{edition.title}</a>
                {/if}
                <span class="quiet">
                  {edition.source ? `Listed by ${edition.source}` : "Only in your folder"}
                </span>
              </td>
              <td>{year(edition.release_date)}</td>
              <td class="number">{edition.songs ?? ""}</td>
              <td>
                {#if edition.is_locked}
                  Your choice
                  <button type="button" onclick={() => choose("DELETE", edition.id)}>Undo</button>
                {:else if edition.is_target}
                  Chosen for you
                {:else}
                  <button type="button" onclick={() => choose("PUT", edition.id)}>Pick</button>
                {/if}
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
    <h2>Songs</h2>
  {/if}

  {#if silent}<p class="status" role="status">{silent}</p>{/if}
  {#if reading}<p class="status" role="status">Reading the songs of this release…</p>{/if}
  {#if album.songs.length > 0}
    <div class="scroll">
      <table>
        <thead>
          <tr>
            <th class="number">#</th>
            <th>Song</th>
            {#if manyArtists}<th>Artist</th>{/if}
            <th class="number">Length</th>
            <th>Quality</th>
            {#if canDownload}<th></th>{/if}
          </tr>
        </thead>
        <tbody>
          {#each album.songs as song (song.path ?? song.track_id)}
            <tr class={{ absent: song.path === null }}>
              <td class="number">
                {manyDiscs ? `${song.disc}-${song.number ?? "?"}` : song.number}
              </td>
              <td>
                <button
                  type="button"
                  class="play"
                  aria-label={playing === song.track_id
                    ? `Stop the preview of ${song.title}`
                    : `Play a preview of ${song.title}`}
                  onclick={() => play(song)}
                >
                  <svg viewBox="0 0 10 10" aria-hidden="true">
                    <path d={playing === song.track_id ? "M1.5 1.5h7v7h-7z" : "M2 .5v9L9.5 5z"} />
                  </svg>
                </button>
                {song.title}
              </td>
              {#if manyArtists}<td>{song.artist}</td>{/if}
              <td class="number">{length(song.duration_ms)}</td>
              <td>
                {#if song.elsewhere}
                  {song.elsewhere.unsure ? "Maybe on" : "On"}
                  <a href="#/album/{song.elsewhere.album_id}">{song.elsewhere.album}</a>
                {:else}
                  {quality(song)}{song.missing ? " (missing)" : ""}
                {/if}
              </td>
              {#if canDownload}
                <td class="number">
                  {#if song.path === null && song.elsewhere?.unsure !== false}
                    <button
                      type="button"
                      aria-label="Find {song.title}"
                      disabled={finding === song.track_id}
                      onclick={() => (finding = song.track_id)}
                    >
                      Find
                    </button>
                  {/if}
                </td>
              {/if}
            </tr>
            {#if finding === song.track_id && song.path === null}
              <tr class="find">
                <td colspan={manyArtists ? 6 : 5}>
                  <Find
                    track={song.track_id}
                    title={song.title}
                    arrived={load}
                    close={() => (finding = undefined)}
                  />
                </td>
              </tr>
            {/if}
          {/each}
        </tbody>
      </table>
    </div>
  {:else if !reading && !error}
    <p class="quiet">The songs of this release are not known.</p>
  {/if}
{/if}
{#if error}<p role="alert">{error}</p>{/if}

<style>
  .top > div:last-child {
    flex: 1 1 15rem;
  }
  .top p {
    margin: 0.4rem 0;
  }
  .cover {
    width: 11rem;
  }
  h1 {
    margin: 0;
  }
  h2 {
    font-size: 1.1rem;
    margin: 2.25rem 0 0.75rem;
  }
  .absent {
    color: var(--quiet);
  }
  .play {
    border: 0;
    background: none;
    padding: 0.35rem;
    margin: -0.35rem 0.25rem -0.35rem -0.35rem;
    color: var(--quiet);
    line-height: 0;
    vertical-align: middle;
  }
  .play:hover,
  .play[aria-label^="Stop"] {
    color: var(--accent-text);
  }
  .play svg {
    width: 0.8rem;
    height: 0.8rem;
    fill: currentColor;
  }
  .find:hover {
    background: none;
  }
</style>
