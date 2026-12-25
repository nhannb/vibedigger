<script lang="ts">
  import { get, send, type AlbumDetail } from "../lib/api.ts";
  import Cover from "../lib/Cover.svelte";
  import { count, length, number, quality, year } from "../lib/format.ts";

  let { id, version }: { id: number; version: number } = $props();

  let album = $state.raw<AlbumDetail>();
  let error = $state("");
  let reading = $state(false);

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
          </tr>
        </thead>
        <tbody>
          {#each album.songs as song (song.path ?? song.track_id)}
            <tr class={{ absent: song.path === null }}>
              <td class="number">
                {manyDiscs ? `${song.disc}-${song.number ?? "?"}` : song.number}
              </td>
              <td>{song.title}</td>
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
            </tr>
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
  .top {
    display: flex;
    flex-wrap: wrap;
    gap: 1.5rem;
    margin: 1.5rem 0;
  }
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
    margin-top: 0;
  }
  h2 {
    font-size: 1.15rem;
    margin: 2rem 0 0.25rem;
  }
  .absent {
    color: var(--quiet);
  }
</style>
