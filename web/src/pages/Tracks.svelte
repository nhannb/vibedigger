<script lang="ts">
  import List from "../lib/List.svelte";
  import { route } from "../lib/route.svelte.ts";
  let { version }: { version: number } = $props();
  type Hit = { title: string; artist: string; album: string; album_id: number; year: string };
  const filters = $derived(
    new URLSearchParams({
      artist: route.filters[0],
      album: route.filters[1],
      year: route.filters[2],
    }),
  );
  function submit(event: SubmitEvent & { currentTarget: HTMLFormElement }) {
    event.preventDefault();
    const query = new URLSearchParams();
    new FormData(event.currentTarget).forEach((value, key) => {
      if (String(value).trim()) query.set(key, String(value).trim());
    });
    location.hash = "#/tracks?" + query;
  }
</script>

<h1>Tracks</h1>
<form onsubmit={submit}>
  <label>Title<input type="search" name="search" value={route.search} /></label>
  <label>Artist<input type="search" name="artist" value={route.filters[0]} /></label>
  <label>Album<input type="search" name="album" value={route.filters[1]} /></label>
  <label>
    Year<input name="year" inputmode="numeric" pattern={"[0-9]{4}"} value={route.filters[2]} />
  </label>
  <button type="submit" class="primary">Search</button>
  <button
    type="button"
    onclick={(event) => {
      event.currentTarget.form?.reset();
      location.hash = "#/tracks";
    }}
  >
    Clear
  </button>
</form>
<List source={"tracks?" + filters} empty="No matching tracks." {version}>
  {#snippet head()}<th>Track</th><th>Album</th>{/snippet}
  {#snippet row(hit: Hit)}
    <td>{hit.title}<br /><span class="quiet">{hit.artist}</span></td>
    <td><a href="#/album/{hit.album_id}">{hit.album}</a> {hit.year}</td>
  {/snippet}
</List>

<style>
  form {
    display: flex;
    gap: 0.75rem;
    flex-wrap: wrap;
    align-items: end;
    margin-bottom: 1rem;
  }
  label {
    display: grid;
    gap: 0.25rem;
    min-width: 0;
    flex: 1 1 10rem;
  }
  input {
    box-sizing: border-box;
    width: 100%;
    min-width: 0;
    margin: 0;
  }
  td {
    overflow-wrap: anywhere;
  }
</style>
