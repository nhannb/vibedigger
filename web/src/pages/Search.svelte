<!-- Finds any artist or album, also when nothing of theirs is here. -->
<script lang="ts">
  import {
    call,
    get,
    type Found,
    type FoundAlbum,
    type FoundArtist,
    type Opened,
  } from "../lib/api.ts";
  import Cover from "../lib/Cover.svelte";
  import Icon from "../lib/Icon.svelte";
  import Portrait from "../lib/Portrait.svelte";
  import { count, kind, year } from "../lib/format.ts";
  import { address, route } from "../lib/route.svelte.ts";
  import SameName from "../lib/SameName.svelte";

  type What = { source: string; artist_id?: string; album_id?: string };

  let text = $state(route.search);
  let found = $state.raw<Found>();
  let isBusy = $state(false);
  let error = $state("");
  let question = $state.raw<{ what: What; ask: NonNullable<Opened["ask"]> }>();
  let latest = 0;

  async function search(text: string, source?: string) {
    const mine = ++latest;
    [question, error, isBusy] = [undefined, "", true];
    const query = new URLSearchParams(source ? { text, source } : { text });
    try {
      const answer = await get<Found>(`search?${query}`);
      if (mine === latest) found = answer;
    } catch (reason) {
      if (mine === latest) error = (reason as Error).message;
    }
    if (mine === latest) isBusy = false;
  }
  let submitted: string | undefined;
  $effect(() => {
    if (route.page !== "search" || submitted === route.search) return;
    submitted = route.search;
    latest++;
    isBusy = false;
    question = undefined;
    error = "";
    text = route.search;
    found = undefined;
    if (route.search) void search(route.search);
  });

  function submit(event: SubmitEvent) {
    event.preventDefault();
    const words = text.trim();
    if (!words) return;
    // The same words again, perhaps after an outage.
    if (words === route.search) void search(words);
    else location.hash = address(words, 0);
  }

  async function open(what: What, answer: { same_as?: number; is_new?: boolean } = {}) {
    [question, error, isBusy] = [undefined, "", true];
    try {
      const opened = await call<Opened>("POST", "search/open", { ...what, ...answer });
      if (route.page !== "search") return;
      if (opened.ask) question = { what, ask: opened.ask };
      else if (opened.album) location.hash = `#/album/${opened.album}`;
      else location.hash = `#/artist/${opened.artist}`;
    } catch (reason) {
      error = (reason as Error).message;
    } finally {
      isBusy = false;
    }
  }

  function openArtist(one: FoundArtist) {
    if (one.known) location.hash = `#/artist/${one.known}`;
    else if (found?.source) void open({ source: found.source.id, artist_id: one.id });
  }
  function openAlbum(one: FoundAlbum) {
    if (one.known) location.hash = `#/album/${one.known}`;
    else void open({ source: one.release.source, album_id: one.release.id });
  }

  /** How many have the name of the first one, which is the closest. */
  const alike = $derived.by(() => {
    const names = found?.artists.map((one) => one.name.toLowerCase()) ?? [];
    return names.filter((name) => name === names[0]).length;
  });

  const about = (one: FoundAlbum) =>
    [
      year(one.release.date),
      kind(one.release),
      one.release.tracks ? count(one.release.tracks, "song") : "",
      one.known ? "already listed" : "",
    ]
      .filter(Boolean)
      .join(" · ");
</script>

<form onsubmit={submit}>
  <div class="search-field">
    <Icon name="magnify" />
    <input
      type="search"
      aria-label="Artist or album"
      placeholder="Search for an artist or album"
      bind:value={text}
    />
  </div>
  <button type="submit" class="primary" disabled={isBusy || !text.trim()}>Search</button>
</form>

{#if question}
  <SameName
    name={question.ask.name}
    artists={question.ask.artists}
    choose={(id) =>
      question && open(question.what, id === null ? { is_new: true } : { same_as: id })}
    cancel={() => (question = undefined)}
  />
{/if}
{#if error}<p role="alert">{error}</p>{/if}

<div role="status">
  {#if isBusy}
    <p>Asking the services…</p>
  {:else if found}
    <p class="quiet">
      {#if found.source}
        Found at {found.source.name}.
      {:else if found.trouble.length > 0}
        Nobody who answered knows this.
      {:else}
        No service knows this.
      {/if}
      {#if found.trouble.length > 0}Did not answer: {found.trouble.join("; ")}.{/if}
    </p>
  {/if}
</div>
{#if found?.source && found.others.length > 0}
  <p class="others">
    <span class="quiet">Not what you look for?</span>
    {#each found.others as other (other.id)}
      <button type="button" disabled={isBusy} onclick={() => search(route.search, other.id)}>
        Search {other.name}
      </button>
    {/each}
  </p>
{/if}

{#if found && found.artists.length > 0}
  <h2>Artists</h2>
  {#if alike > 1}
    <p>{alike} of them are called {found.artists[0].name}. Pick the one you mean.</p>
  {/if}
  <ul class="artists">
    {#each found.artists as one (one.id)}
      <li>
        <div class="portrait"><Portrait url={one.image_url} name={one.name} /></div>
        <div>
          <button type="button" disabled={isBusy} onclick={() => openArtist(one)}>
            {one.name}
          </button>
          <p class="quiet">
            {#if one.note}{one.note}.{/if}
            {#if one.known}Already listed.{/if}
            <a href={one.page_url} target="_blank" rel="noreferrer">Who is this?</a>
          </p>
        </div>
      </li>
    {/each}
  </ul>
{/if}

{#if found && found.albums.length > 0}
  <h2>Albums</h2>
  <ul class="cards library">
    {#each found.albums as one (one.release.id)}
      <li>
        <button type="button" class="card" disabled={isBusy} onclick={() => openAlbum(one)}>
          <Cover url={one.release.cover_url} title={one.release.title} />
          <span class="title">{one.release.title}</span>
        </button>
        <p class="sub">{one.artist}</p>
        <p class="data">{about(one)}</p>
      </li>
    {/each}
  </ul>
{/if}

<style>
  form {
    display: flex;
    align-items: stretch;
    gap: 0.75rem;
  }
  .search-field {
    flex: 1;
  }
  h2 {
    margin: 2rem 0 0.75rem;
  }
  .others {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.5rem;
  }
  .artists {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(min(17rem, 100%), 1fr));
    gap: 1rem 1.5rem;
    list-style: none;
    padding: 0;
  }
  .artists li {
    display: flex;
    align-items: center;
    gap: 0.9rem;
  }
  .artists p {
    margin: 0.3rem 0 0;
    font-size: 0.85rem;
  }
  .portrait {
    flex: none;
    width: 4.65rem;
  }
  .card {
    display: block;
    width: 100%;
    padding: 0;
    color: inherit;
    text-align: left;
    background: none;
    border: 0;
    border-radius: var(--radius);
  }
  button.card:hover:not(:disabled) {
    background: none;
  }
  .card:hover .title {
    text-decoration: underline;
  }
</style>
