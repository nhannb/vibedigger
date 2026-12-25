<script lang="ts">
  import type { Artist } from "../lib/api.ts";
  import { number } from "../lib/format.ts";
  import List from "../lib/List.svelte";

  let { version }: { version: number } = $props();
</script>

<p class="kicker">Library / Browse</p>
<h1>Artists</h1>
<List source="artists" empty="No music has been found yet." searchable {version}>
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
