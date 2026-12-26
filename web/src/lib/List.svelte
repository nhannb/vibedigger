<!-- A list read one page at a time, with an optional search box. -->
<script lang="ts" generics="T">
  import type { Snippet } from "svelte";
  import { get, type Page } from "./api.ts";
  import { number } from "./format.ts";
  import { parseTracks } from "./trackQuery";
  import Icon from "./Icon.svelte";
  import { address, follow, route } from "./route.svelte.ts";

  interface Props {
    /** The API path, which may already have a query. */
    source: string;
    empty: string;
    searchable?: boolean;
    /** Changes when the library changed, to read the page again. */
    version: number;
    /** Heads the list, with the number of results. */
    title?: string;
    /** One result of the grid. With it, the list can be shown either way. */
    card?: Snippet<[T]>;
    head: Snippet;
    row: Snippet<[T]>;
  }
  let { source, empty, searchable = false, version, title, card, head, row }: Props = $props();

  let page = $state.raw<Page<T>>();
  let error = $state("");
  let waiting: ReturnType<typeof setTimeout>;

  /** Grid or table, kept in this browser for each list. */
  const key = $derived(`view:${source}`);
  let chosen = $state<string>();
  const view = $derived(chosen ?? localStorage.getItem(key) ?? "grid");
  function show(next: "grid" | "list") {
    chosen = next;
    localStorage.setItem(key, next);
  }

  $effect(() => {
    void version;
    const query = source === "tracks" ? parseTracks(route.search) : new URLSearchParams();
    query.set("page", String(route.at));
    if (source !== "tracks" && route.search) query.set("search", route.search);
    let current = true;
    get<Page<T>>(`${source}${source.includes("?") ? "&" : "?"}${query}`)
      .then((answer) => current && ((page = answer), (error = "")))
      .catch((reason: Error) => current && (error = reason.message));
    // An answer that comes after a newer question is dropped.
    return () => (current = false);
  });

  const pages = $derived(page ? Math.ceil(page.total / page.page_size) : 0);

  function search(event: Event & { currentTarget: HTMLInputElement }) {
    const text = event.currentTarget.value;
    clearTimeout(waiting);
    waiting = setTimeout(() => {
      history.replaceState(null, "", address(text, 0));
      follow();
    }, 200);
  }
  $effect(() => () => clearTimeout(waiting));
</script>

{#if title}
  <h1>
    {title}
    {#if page}<span class="total">{number(page.total)}</span>{/if}
  </h1>
  <p class="hidden" role="status">
    {#if page}{number(page.total)} {page.total === 1 ? "result" : "results"}{/if}
  </p>
{/if}
{#if searchable || card}
  <div class="tools">
    {#if searchable}
      <input
        type="search"
        placeholder={title ? `Search ${title.toLowerCase()}` : "Search"}
        aria-label={title ? `Search ${title.toLowerCase()}` : "Search"}
        value={route.search}
        oninput={search}
      />
    {/if}
    {#if source === "tracks"}<details>
        <summary>Search filters</summary>
        <p>
          Try <code>Hey Soul Sister artist:Train album:"Save Me San Francisco" year:2009</code>. Use
          <code>year:2010-2020</code>
          or <code>year:&gt;2020</code> for a range.
        </p>
      </details>{/if}
    {#if card}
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
{/if}

{#if error}
  <p>{error}</p>
{:else if page?.total === 0}
  <p class="quiet">{route.search ? "Nothing matches." : empty}</p>
{:else if page && card && view === "grid"}
  <ul class="cards library">
    {#each page.items as item (item)}
      <li>{@render card(item)}</li>
    {/each}
  </ul>
{:else if page}
  <div class="scroll">
    <table>
      <thead><tr>{@render head()}</tr></thead>
      <tbody>
        {#each page.items as item (item)}
          <tr>{@render row(item)}</tr>
        {/each}
      </tbody>
    </table>
  </div>
{/if}
{#if !error && pages > 1}
  <nav class="pages" aria-label="Pages">
    {#if route.at > 0}<a href={address(route.search, route.at - 1)}>Previous</a>{/if}
    <span class="quiet">Page {number(route.at + 1)} of {number(pages)}</span>
    {#if route.at + 1 < pages}<a href={address(route.search, route.at + 1)}>Next</a>{/if}
  </nav>
{/if}

<style>
  .total {
    margin-left: 0.5rem;
    vertical-align: middle;
    color: var(--quiet);
    font: 0.9rem var(--mono);
    letter-spacing: 0;
  }
  .tools {
    display: flex;
    gap: 1rem;
    align-items: center;
    justify-content: space-between;
    margin-bottom: 1.5rem;
  }
  .tools input {
    margin: 0;
  }
  .tools .tabs {
    margin: 0 0 0 auto;
    flex-wrap: nowrap;
  }
  .tools button {
    min-width: 2.75rem;
    min-height: 2.75rem;
    justify-content: center;
  }
</style>
