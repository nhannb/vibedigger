<script lang="ts">
  import type { ListedAlbum } from "../lib/api.ts";
  import Cover from "../lib/Cover.svelte";
  import { count, kind, number, year } from "../lib/format.ts";
  import type { LibraryResults } from "../lib/libraryResults.ts";
  import List from "../lib/List.svelte";

  let { results }: { results: LibraryResults<ListedAlbum> } = $props();
</script>

<List source="albums" empty="No music has been found yet." {results}>
  {#snippet card(album: ListedAlbum)}
    <a class={results.preview ? "preview-card" : undefined} href="#/album/{album.id}">
      <Cover url={album.cover_url ?? `/api/albums/${album.id}/cover`} title={album.title} />
      <span>
        <span class="title">{album.title}</span>
        {#if results.preview}<span class="sub">
            {album.artist}{#if year(album.release_date)}
              · <span class="data">{year(album.release_date)}</span>{/if}
          </span>{/if}
      </span>
    </a>
    {#if !results.preview}<p class="sub"><a href="#/artist/{album.artist_id}">{album.artist}</a></p>
      <p class="data">
        {[year(album.release_date), kind(album), count(album.tracks, "song")]
          .filter(Boolean)
          .join(" · ")}
      </p>{/if}
  {/snippet}
  {#snippet head()}
    <th>Album</th>
    <th>Artist</th>
    <th class="wide">Year</th>
    <th class="wide">Type</th>
    <th class="number">Songs</th>
  {/snippet}
  {#snippet row(album: ListedAlbum)}
    <td><a href="#/album/{album.id}">{album.title}</a></td>
    <td><a href="#/artist/{album.artist_id}">{album.artist}</a></td>
    <td class="wide">{year(album.release_date)}</td>
    <td class="wide">{kind(album)}</td>
    <td class="number">{number(album.tracks)}</td>
  {/snippet}
</List>

<style>
  @media (max-width: 47.5rem) {
    .wide {
      display: none;
    }
  }
</style>
