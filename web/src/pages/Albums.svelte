<!-- All albums, or one artist's. -->
<script lang="ts">
  import { get, type Album, type Page } from "../lib/api.ts";
  import { kind, number, year } from "../lib/format.ts";
  import List from "../lib/List.svelte";

  let { artist, version }: { artist?: number; version: number } = $props();

  const source = $derived(artist === undefined ? "albums" : `albums?artist=${artist}`);
  let name = $state("");
  $effect(() => {
    if (artist === undefined) return;
    get<Page<Album>>(source)
      .then((page) => (name = page.items[0]?.artist ?? "Artist"))
      .catch(() => (name = "Artist"));
  });
</script>

<h1>{artist === undefined ? "Albums" : name}</h1>
<List
  {source}
  empty={artist === undefined ? "No music has been found yet." : "This artist has no albums here."}
  searchable={artist === undefined}
  {version}
>
  {#snippet head()}
    <th>Album</th>
    {#if artist === undefined}<th>Artist</th>{/if}
    <th>Year</th>
    <th>Type</th>
    <th class="number">Songs</th>
  {/snippet}
  {#snippet row(album: Album)}
    <td><a href="#/album/{album.id}">{album.title}</a></td>
    {#if artist === undefined}
      <td><a href="#/artist/{album.artist_id}">{album.artist}</a></td>
    {/if}
    <td>{year(album.release_date)}</td>
    <td>{kind(album)}</td>
    <td class="number">{number(album.tracks)}</td>
  {/snippet}
</List>
