<!-- New releases of followed artists, and artists that the user may like. -->
<script lang="ts">
  import { addArtist, get, send, type Discovery, type Suggestion } from "../lib/api.ts";
  import Cover from "../lib/Cover.svelte";
  import { ago } from "../lib/format.ts";

  let found = $state.raw<Discovery>();
  let error = $state("");
  let timer: ReturnType<typeof setTimeout>;
  let isGone = false;

  async function load() {
    clearTimeout(timer);
    try {
      found = await get<Discovery>("discovery");
      error = "";
    } catch (reason) {
      error = (reason as Error).message;
    }
    if (!isGone && found?.running) timer = setTimeout(() => void load(), 2_000);
  }
  $effect(() => {
    void load();
    return () => {
      isGone = true;
      clearTimeout(timer);
    };
  });

  async function lookAgain() {
    try {
      await send("POST", "discovery/refresh");
    } catch (reason) {
      error = (reason as Error).message;
    }
    if (found) found = { ...found, running: true };
    timer = setTimeout(() => void load(), 1_000);
  }

  async function open(one: Suggestion) {
    try {
      location.hash = `#/artist/${await addArtist(one)}`;
    } catch (reason) {
      error = (reason as Error).message;
    }
  }

  const names = (one: Suggestion) => one.because.map(([name]) => name);
  const list = new Intl.ListFormat("en");
  const date = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeZone: "UTC" });
</script>

<p class="kicker">Library / New to you</p>
<h1>Discover</h1>
{#if error}<p role="alert">{error}</p>{/if}
{#if found}
  <h2>New from artists you follow</h2>
  {#if found.releases.length > 0}
    <ul class="cards">
      {#each found.releases as release (release.id)}
        <li>
          <a href="#/album/{release.id}">
            <Cover
              url={release.cover_url}
              title={release.title}
              share={release.songs ? Math.min(1, release.tracks / release.songs) : 0}
            />
            <span class="title">{release.title}</span>
          </a>
          <p><a href="#/artist/{release.artist_id}">{release.artist}</a></p>
          <p class="quiet">
            {release.release_date ? date.format(new Date(release.release_date)) : ""}
          </p>
        </li>
      {/each}
    </ul>
  {:else}
    <p class="quiet">
      {found.follows
        ? "Nothing came out in the last three months."
        : "Follow an artist on their page, and what they release shows up here."}
    </p>
  {/if}

  <h2>Artists you may like</h2>
  {#if found.artists.length > 0}
    <ul class="people">
      {#each found.artists as one (one.name)}
        <li>
          <button type="button" onclick={() => open(one)}>{one.name}</button>
          <span class="quiet">because of {list.format(names(one))}</span>
        </li>
      {/each}
    </ul>
  {:else}
    <p class="quiet">
      {found.running
        ? "Looking for some…"
        : "There are none yet. They need some music to start from."}
    </p>
  {/if}

  {#each found.shelves as shelf (shelf.seed)}
    <h2>Because you listen to {shelf.seed}</h2>
    <ul class="row">
      {#each shelf.artists as one (one.name)}
        <li><button type="button" onclick={() => open(one)}>{one.name}</button></li>
      {/each}
    </ul>
  {/each}

  <p class="end">
    <button type="button" disabled={found.running} onclick={lookAgain}>
      {found.running ? "Looking…" : "Look again"}
    </button>
    {#if found.checked_at > 0}
      <span class="quiet">
        Based on {found.history}, {ago(found.checked_at)}.
        {#if found.error}The last look had trouble. {found.error}.{/if}
      </span>
    {/if}
  </p>
{:else if !error}
  <p role="status">Asking the app…</p>
{/if}

<style>
  h2 {
    margin: 2rem 0 0.75rem;
  }
  ul {
    list-style: none;
    padding: 0;
  }
  .people {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(17rem, 1fr));
    gap: 0.9rem 1.5rem;
  }
  .people .quiet {
    display: block;
    margin: 0.25rem 0 0 0.8rem;
    font-size: 0.85rem;
  }
  .row {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
  }
  .end {
    margin-top: 2.5rem;
  }
</style>
