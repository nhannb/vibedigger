<script lang="ts">
  import type { Artist } from "../lib/api.ts";
  import { count, number } from "../lib/format.ts";
  import type { LibraryResults } from "../lib/libraryResults.ts";
  import List from "../lib/List.svelte";
  import Portrait from "../lib/Portrait.svelte";

  let { results }: { results: LibraryResults<Artist> } = $props();
</script>

<List source="artists" empty="No music has been found yet." {results}>
  {#snippet card(artist: Artist)}
    <a class={results.preview ? "preview-card" : "artist"} href="#/artist/{artist.id}">
      <Portrait url={artist.image_url} name={artist.name} />
      <span>
        <span class="title">{artist.name}</span>
        {#if results.preview}<span class="sub">{count(artist.albums, "album")}</span>{/if}
      </span>
    </a>
    {#if !results.preview}<p class="sub">
        {count(artist.albums, "album")} · {count(artist.tracks, "song")}
      </p>{/if}
  {/snippet}
  {#snippet head()}
    <th>Artist</th>
    <th class="number">Albums</th>
    <th class="number">Songs</th>
  {/snippet}
  {#snippet row(artist: Artist)}
    <td><a href="#/artist/{artist.id}">{artist.name}</a></td>
    <td class="number">{number(artist.albums)}</td>
    <td class="number">{number(artist.tracks)}</td>
  {/snippet}
</List>

<style>
  .artist + p {
    text-align: center;
  }
  .artist {
    display: block;
    text-align: center;
  }
</style>
