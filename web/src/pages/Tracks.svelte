<script lang="ts">
  import type { TrackHit } from "../lib/api.ts";
  import Cover from "../lib/Cover.svelte";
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
    <td>
      <div class="song">
        <Cover title={hit.album} url={hit.cover_url ?? `/api/albums/${hit.album_id}/cover`} />
        <div><strong>{hit.title}</strong><br /><span class="quiet">{hit.artist}</span></div>
      </div>
    </td>
    <td>
      <a class="album" href="#/album/{hit.album_id}">{hit.album}</a>{#if hit.year}
        · <span class="data">
          {hit.year}
        </span>{/if}
    </td><td class="number">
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

<style>
  .song {
    display: grid;
    grid-template-columns: 2.85rem minmax(0, 1fr);
    align-items: center;
    gap: 0.8rem;
  }
  .song .quiet,
  .album {
    font-size: 0.91rem;
  }
  .album {
    color: var(--quiet);
    font-weight: 400;
  }
  .data {
    font: 0.79rem var(--mono);
    color: var(--quiet);
  }
</style>
