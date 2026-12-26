<script lang="ts">
  import List from "../lib/List.svelte";
  import { route } from "../lib/route.svelte.ts";
  let { version }: { version: number } = $props();
  type Hit = { title: string; artist: string; album: string; album_id: number; year: string };
</script>

<List source="tracks" title="Tracks" searchable empty="No matching tracks." {version}>
  {#snippet head()}<th>Track</th><th>Album</th>{/snippet}
  {#snippet row(hit: Hit)}
    <td>{hit.title}<br /><span class="quiet">{hit.artist}</span></td>
    <td><a href="#/album/{hit.album_id}">{hit.album}</a> {hit.year}</td>
  {/snippet}
</List>
