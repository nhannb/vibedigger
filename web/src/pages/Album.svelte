<script lang="ts">
  import { get, type AlbumDetail } from "../lib/api.ts";
  import { length, quality, year } from "../lib/format.ts";

  let { id, version }: { id: number; version: number } = $props();

  let album = $state.raw<AlbumDetail>();
  let error = $state("");
  $effect(() => {
    void version;
    let current = true;
    get<AlbumDetail>(`albums/${id}`)
      .then((answer) => current && ((album = answer), (error = "")))
      .catch((reason: Error) => current && (error = reason.message));
    return () => (current = false);
  });

  const manyDiscs = $derived(new Set(album?.songs.map((song) => song.disc)).size > 1);
  const manyArtists = $derived(album?.songs.some((song) => song.artist !== album?.artist));
</script>

{#if error}
  <p>{error}</p>
{:else if album}
  <h1>{album.title}</h1>
  <p>
    <a href="#/artist/{album.artist_id}">{album.artist}</a>
    <span class="quiet">{year(album.release_date)}</span>
  </p>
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
          <tr>
            <td class="number">{manyDiscs ? `${song.disc}-${song.number ?? "?"}` : song.number}</td>
            <td>{song.title}</td>
            {#if manyArtists}<td>{song.artist}</td>{/if}
            <td class="number">{length(song.duration_ms)}</td>
            <td>{quality(song)}{song.missing ? " (missing)" : ""}</td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
{/if}
