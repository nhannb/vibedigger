<script lang="ts">
  import Icon from "../lib/Icon.svelte";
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
  {#snippet head()}<th>Track</th><th>Album</th><th class="number">
      <span class="hidden">Playlist</span>
    </th>{/snippet}
  {#snippet row(hit: Hit)}
    <td>{hit.title}<br /><span class="quiet">{hit.artist}</span></td>
    <td><a href="#/album/{hit.album_id}">{hit.album}</a> {hit.year}</td><td class="number">
      <button
        class="icon-action"
        aria-label="Add {hit.title} to playlist"
        title="Add to playlist"
        onclick={() => (picker.item = { track: hit.id })}
      >
        <Icon name="addList" />
      </button>
    </td>
  {/snippet}
</List>
