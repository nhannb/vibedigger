<script lang="ts">
  import type { Artist } from "../lib/api.ts";
  import { count, number } from "../lib/format.ts";
  import List from "../lib/List.svelte";
  import Portrait from "../lib/Portrait.svelte";

  let { version }: { version: number } = $props();
</script>

<List source="artists" title="Artists" empty="No music has been found yet." searchable {version}>
  {#snippet card(artist: Artist)}
    <a class="artist" href="#/artist/{artist.id}">
      <Portrait url={artist.image_url} name={artist.name} />
      <span class="title">{artist.name}</span>
    </a>
    <p class="sub">{count(artist.albums, "album")} · {count(artist.tracks, "song")}</p>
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
