<!-- A paginated table or grid, with compact previews in Library. -->
<script lang="ts" generics="T">
  import type { Snippet } from "svelte";
  import { get, type Page } from "./api.ts";
  import { number } from "./format.ts";
  import type { LibraryResults } from "./libraryResults.ts";
  import { address, route } from "./route.svelte.ts";

  interface Props {
    /** The API path, which may already have a query. */
    source: string;
    empty: string;
    /** The library owns the request and search controls for these lists. */
    results?: LibraryResults<T>;
    /** Changes when the library changed, to read the page again. */
    version?: number;
    /** One result of the grid. With it, the list can be shown either way. */
    card?: Snippet<[T]>;
    head: Snippet;
    row: Snippet<[T]>;
  }
  let { source, empty, version, card, head, row, results }: Props = $props();

  let fetched = $state.raw<Page<T>>();
  let failure = $state("");
  const page = $derived(results ? results.page : fetched);
  const error = $derived(results ? results.error : failure);
  const items = $derived(page?.items.slice(0, results?.preview) ?? []);

  $effect(() => {
    if (results) return;
    void version;
    const query = new URLSearchParams({ page: String(route.at) });
    let current = true;
    get<Page<T>>(`${source}${source.includes("?") ? "&" : "?"}${query}`)
      .then((answer) => current && ((fetched = answer), (failure = "")))
      .catch((reason: Error) => current && (failure = reason.message));
    // An answer that comes after a newer question is dropped.
    return () => (current = false);
  });

  const pages = $derived(page ? Math.ceil(page.total / page.page_size) : 0);
</script>

{#if results?.preview && (error || page?.total)}
  <div class="result-heading">
    <h2>{results.label}</h2>
    {#if results.more && page && page.total > results.preview}
      <a href={results.more}>View all {number(page.total)} →</a>
    {/if}
  </div>
{/if}

{#if error}
  <p role="alert">{error}</p>
{:else if page?.total === 0}
  {#if !results?.preview}<p class="quiet">{route.search ? "Nothing matches." : empty}</p>{/if}
{:else if page && card && (results?.preview || results?.view !== "list") && items.length}
  <ul class={results?.preview ? "previews" : "cards library"}>
    {#each items as item (item)}
      <li>{@render card(item)}</li>
    {/each}
  </ul>
{:else if page && (!results?.preview || items.length)}
  <div class="scroll">
    <table class={{ tracks: source === "tracks" }}>
      <thead><tr>{@render head()}</tr></thead>
      <tbody>
        {#each items as item (item)}
          <tr>{@render row(item)}</tr>
        {/each}
      </tbody>
    </table>
  </div>
{/if}
{#if !results?.preview && !error && pages > 1}
  <nav class="pages" aria-label="Pages">
    {#if route.at > 0}<a href={address(route.search, route.at - 1)}>Previous</a>{/if}
    <span class="quiet">Page {number(route.at + 1)} of {number(pages)}</span>
    {#if route.at + 1 < pages}<a href={address(route.search, route.at + 1)}>Next</a>{/if}
  </nav>
{/if}

<style>
  .result-heading {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 1rem;
    border-bottom: 1px solid var(--line);
    margin: 1.5rem 0 0.75rem;
  }
  .result-heading h2 {
    margin: 0 0 0.5rem;
  }
  .previews {
    list-style: none;
    padding: 0;
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 1rem;
  }

  .result-heading a {
    color: var(--quiet);
    font-size: 0.9rem;
  }
  .result-heading a:is(:hover, :focus-visible) {
    color: var(--text);
  }
  .tracks :global(td:first-child) {
    width: 53%;
  }
  @media (max-width: 68rem) {
    .previews {
      grid-template-columns: repeat(2, minmax(0, 1fr));
    }
  }
  @media (max-width: 38rem) {
    .previews {
      grid-template-columns: 1fr;
    }
    .tracks,
    .tracks tbody {
      display: block;
    }
    .tracks thead {
      display: none;
    }
    .tracks tr {
      display: grid;
      grid-template-columns: minmax(0, 1fr) auto;
      align-items: center;
      border-bottom: 1px solid var(--line);
      padding: 0.65rem 0;
    }
    .tracks :global(td),
    .tracks :global(td:first-child) {
      width: auto;
      height: auto;
      padding: 0;
      border: 0;
    }
    .tracks :global(td:last-child) {
      grid-column: 2;
      grid-row: 1/3;
    }
    .tracks :global(td:nth-child(2)) {
      padding-left: 3.65rem;
    }
  }
</style>
