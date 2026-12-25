<script lang="ts">
  import type { Album } from "../lib/api.ts";
  import { kind, number, year } from "../lib/format.ts";
  import List from "../lib/List.svelte";

  let { version }: { version: number } = $props();
</script>

<h1>Albums</h1>
<List source="albums" empty="No music has been found yet." searchable {version}>
  {#snippet head()}
    <th>Album</th>
    <th>Artist</th>
    <th>Year</th>
    <th>Type</th>
    <th class="number">Songs</th>
  {/snippet}
  {#snippet row(album: Album)}
    <td><a href="#/album/{album.id}">{album.title}</a></td>
    <td><a href="#/artist/{album.artist_id}">{album.artist}</a></td>
    <td>{year(album.release_date)}</td>
    <td>{kind(album)}</td>
    <td class="number">{number(album.tracks)}</td>
  {/snippet}
</List>
