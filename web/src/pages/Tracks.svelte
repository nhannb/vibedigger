<script lang="ts">
  import type { TrackHit } from "../lib/api.ts";
  import Icon from "../lib/Icon.svelte";
  import type { LibraryResults } from "../lib/libraryResults.ts";
  import List from "../lib/List.svelte";
  import { picker } from "../lib/playlists.svelte.ts";

  let { results }: { results: LibraryResults<TrackHit> } = $props();
</script>

<List source="tracks" empty="No matching tracks." {results}>
  {#snippet head()}<th>Track</th><th>Album</th><th class="number">
      <span class="hidden">Playlist</span>
    </th>{/snippet}
  {#snippet row(hit: TrackHit)}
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
