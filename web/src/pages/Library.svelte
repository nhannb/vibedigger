<script lang="ts">
  import { get, type Artist, type ListedAlbum, type Page, type TrackHit } from "../lib/api.ts";
  import { number } from "../lib/format.ts";
  import Icon from "../lib/Icon.svelte";
  import type { LibraryResults } from "../lib/libraryResults.ts";
  import { address, follow, libraryAddress, route, type LibraryTab } from "../lib/route.svelte.ts";
  import { parseTracks } from "../lib/trackQuery.ts";
  import Albums from "./Albums.svelte";
  import Artists from "./Artists.svelte";
  import Tracks from "./Tracks.svelte";

  let { version }: { version: number } = $props();
  const labels = { artists: "Artists", albums: "Albums", tracks: "Tracks" };
  const tabs = ["", "artists", "albums", "tracks"] as const;
  let draft = $state("");
  let waiting: ReturnType<typeof setTimeout>;

  $effect(() => {
    draft = route.search;
    // Back, forward, and leaving Library cancel an edit in flight.
    void route.argument;
    void route.at;
    return () => clearTimeout(waiting);
  });

  function update(text: string) {
    draft = text;
    clearTimeout(waiting);
    waiting = setTimeout(() => {
      history.replaceState(history.state, "", address(text.trim(), 0));
      follow();
    }, 200);
  }

  let views = $state<Record<string, string>>({});
  const view = $derived(
    views[route.argument] ?? localStorage.getItem("view:" + route.argument) ?? "grid",
  );
  function show(next: string) {
    views[route.argument] = next;
    localStorage.setItem("view:" + route.argument, next);
  }

  function load<T>(tab: LibraryTab, limit: number) {
    let result = $state.raw<{ page?: Page<T>; error?: string }>({});
    const query = $derived.by(() => {
      const trackQuery = parseTracks(route.search);
      const params =
        tab === "tracks"
          ? trackQuery
          : new URLSearchParams({ search: trackQuery.get("search") ?? "" });
      if (tab !== "artists") params.set("metadata", "true");
      params.set("page", String(route.argument === tab ? route.at : 0));
      return params.toString();
    });

    $effect(() => {
      void version;
      let current = true;
      result = {};
      get<Page<T>>(`${tab}?${query}`)
        .then((page) => {
          if (current) result = { page };
        })
        .catch((error: Error) => {
          if (current) result = { error: error.message };
        });
      return () => {
        current = false;
      };
    });

    return () =>
      ({
        ...result,
        view,
        label: labels[tab],
        preview: route.argument ? undefined : limit,
        more: libraryAddress(tab, draft.trim()),
      }) satisfies LibraryResults<T>;
  }

  const artists = load<Artist>("artists", 3);
  const albums = load<ListedAlbum>("albums", 3);
  const tracks = load<TrackHit>("tracks", 5);
  const results = { artists, albums, tracks };
  const counts = $derived([artists().page?.total, albums().page?.total, tracks().page?.total]);
  const failed = $derived(artists().error || albums().error || tracks().error);
</script>

<h1>Library</h1>
<div class="search-field">
  <Icon name="magnify" />
  <input
    type="search"
    placeholder="Search artists, albums, and tracks"
    aria-label="Search library"
    value={draft}
    oninput={(event) => update(event.currentTarget.value)}
  />
</div>

<div class="library-controls">
  <nav class="tabs" aria-label="Library results">
    {#each tabs as tab (tab)}
      {const total = $derived(tab ? results[tab]().page?.total : undefined)}
      <a
        href={libraryAddress(tab, draft.trim())}
        aria-current={route.argument === tab ? "page" : undefined}
      >
        {tab ? labels[tab] : "All"}{#if total !== undefined}<span>{number(total)}</span>{/if}
      </a>
    {/each}
  </nav>
  {#if (route.argument === "artists" || route.argument === "albums") && results[route.argument]().page?.total}
    <div class="tabs" role="group" aria-label="View">
      <button
        type="button"
        aria-label="Grid"
        aria-pressed={view === "grid"}
        onclick={() => show("grid")}
      >
        <Icon name="grid" />
      </button>
      <button
        type="button"
        aria-label="List"
        aria-pressed={view === "list"}
        onclick={() => show("list")}
      >
        <Icon name="list" />
      </button>
    </div>
  {/if}
</div>

{#if route.argument === "tracks"}
  <details>
    <summary>Search filters</summary>
    <p>
      Use <code>artist:Train album:"Save Me San Francisco" year:2009</code>. For a year range, use
      <code>year:2010-2020</code>
      or <code>year:&gt;2020</code>.
    </p>
  </details>
{/if}

{#if !route.argument && counts.every((total) => total === 0)}
  <p class="quiet" role="status">
    {route.search ? "Nothing matches." : "No music has been found yet."}
  </p>
{:else if !route.argument && !failed && counts.every((total) => total === undefined)}
  <p class="quiet" role="status">Searching library…</p>
{/if}

{#if !route.argument || route.argument === "artists"}
  <Artists results={artists()} />
{/if}
{#if !route.argument || route.argument === "albums"}
  <Albums results={albums()} />
{/if}
{#if !route.argument || route.argument === "tracks"}
  <Tracks results={tracks()} />
{/if}

<style>
  .library-controls {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 0.5rem;
    margin: 1rem 0;
  }
  .library-controls .tabs {
    margin: 0;
  }
  .tabs span {
    font: 0.79rem var(--mono);
    color: var(--quiet);
  }
  .tabs a[aria-current] span {
    color: inherit;
  }
  @media (max-width: 30rem) {
    .tabs a {
      padding-inline: 0.4rem;
      gap: 0.25rem;
    }
    .tabs span {
      font-size: 0.7rem;
    }
    .tabs {
      gap: 0.1rem;
    }
  }
  details {
    margin-bottom: 1rem;
  }
</style>
