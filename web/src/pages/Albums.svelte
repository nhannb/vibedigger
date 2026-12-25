<script lang="ts">
  import type { Album } from "../lib/api.ts";
  import { kind, number, year } from "../lib/format.ts";
  import List from "../lib/List.svelte";

  let { version }: { version: number } = $props();
</script>

<p class="kicker">Library / Browse</p>
<h1>Albums</h1>
<List source="albums" empty="No music has been found yet." searchable {version}>
  {#snippet head()}
    <th>Album</th>
    <th>Artist</th>
    <th class="wide">Year</th>
    <th class="wide">Type</th>
    <th class="number">Songs</th>
  {/snippet}
  {#snippet row(album: Album)}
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
