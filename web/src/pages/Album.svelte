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

  let playing = $state.raw<{ key: string | number; title: string; url: string; isOwn: boolean }>();
  let silent = $state("");

  /** One row can be one of several files of a song. */
  const keyOf = (song: Song) => song.path ?? song.track_id;

  function play(song: Song) {
    silent = "";
    const key = keyOf(song);
    if (playing?.key === key) {
      playing = undefined;
      return;
    }
    // The song on another edition is the same, unless that is not sure.
    const other = song.elsewhere?.unsure === false ? song.elsewhere.file_id : null;
    const file = song.missing ? null : (song.file_id ?? other);
    const url = file === null ? `/api/tracks/${song.track_id}/clip` : `/api/files/${file}/audio`;
    playing = { key, title: song.title, url, isOwn: file !== null };
  }

  /** Right after the click, or the browser would not allow it. */
  function start(audio: HTMLAudioElement) {
    // If it still does not, the user can start it there.
    audio.play().catch(() => {});
    return () => audio.pause();
  }

  function fail() {
    if (!playing) return;
    silent = playing.isOwn
      ? `This browser cannot play the file of “${playing.title}”.`
      : `There is no preview of “${playing.title}” right now.`;
    playing = undefined;
  }

  $effect(() => {
    // Not when only the version changes.
    void id;
    return () => (playing = undefined);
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
          {#each album.songs as song (keyOf(song))}
            <tr class={{ absent: song.path === null }}>
              <td class="number">
                {manyDiscs ? `${song.disc}-${song.number ?? "?"}` : song.number}
              </td>
              <td>
                <button
                  type="button"
                  class="play"
                  aria-label={playing?.key === keyOf(song)
                    ? `Stop ${song.title}`
                    : `Play ${song.title}`}
                  onclick={() => play(song)}
                >
                  <svg viewBox="0 0 10 10" aria-hidden="true">
                    <path
                      d={playing?.key === keyOf(song) ? "M1.5 1.5h7v7h-7z" : "M2 .5v9L9.5 5z"}
                    />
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
{#if playing}
  <div class="player">
    <span>
      {playing.title}<span class="quiet">{playing.isOwn ? "" : " Preview from Deezer"}</span>
    </span>
    {#key playing.url}<audio
        src={playing.url}
        controls
        {@attach start}
        controlslist="nodownload"
        aria-label={playing.title}
        onended={() => (playing = undefined)}
        onerror={fail}
      ></audio>{/key}
  </div>
{/if}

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
  .player {
    position: sticky;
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
    height: 2.25rem;
  }
  .find:hover {
    background: none;
  }
</style>
