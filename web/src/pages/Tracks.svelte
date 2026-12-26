<script lang="ts">
  import List from "../lib/List.svelte";
  import { picker } from "../lib/playlists.svelte.ts";
  let { version }: { version: number } = $props();
  type Hit = {
    id: number;
    title: string;
    artist: string;
    album: string;
    album_id: number;
    year: string;
  };
</script>

<List source="tracks" title="Tracks" searchable empty="No matching tracks." {version}>
  {#snippet head()}<th>Track</th><th>Album</th><th>Playlist</th>{/snippet}
  {#snippet row(hit: Hit)}
    <td>{hit.title}<br /><span class="quiet">{hit.artist}</span></td>
    <td><a href="#/album/{hit.album_id}">{hit.album}</a> {hit.year}</td><td>
      <button onclick={() => (picker.item = { track: hit.id })}>+ Playlist</button>
    </td>
  {/snippet}
</List>
