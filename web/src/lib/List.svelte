<!-- A list read one page at a time, with an optional search box. -->
<script lang="ts" generics="T">
  import type { Snippet } from "svelte";
  import { get, type Page } from "./api.ts";
  import { number } from "./format.ts";
  import { address, follow, route } from "./route.svelte.ts";

  interface Props {
    /** The API path, which may already have a query. */
    source: string;
    empty: string;
    searchable?: boolean;
    /** Changes when the library changed, to read the page again. */
    version: number;
    head: Snippet;
    row: Snippet<[T]>;
  }
  let { source, empty, searchable = false, version, head, row }: Props = $props();

  let page = $state.raw<Page<T>>();
  let error = $state("");
  let waiting: ReturnType<typeof setTimeout>;

  $effect(() => {
    void version;
    const query = new URLSearchParams({ page: String(route.at) });
    if (route.search) query.set("search", route.search);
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

{#if searchable}
  <input
    type="search"
    placeholder="Search"
    aria-label="Search"
    value={route.search}
    oninput={search}
  />
{/if}

{#if error}
  <p>{error}</p>
{:else if page?.total === 0}
  <p class="quiet">{route.search ? "Nothing matches." : empty}</p>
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
  {#if pages > 1}
    <nav class="pages" aria-label="Pages">
      {#if route.at > 0}<a href={address(route.search, route.at - 1)}>Previous</a>{/if}
      <span class="quiet">Page {number(route.at + 1)} of {number(pages)}</span>
      {#if route.at + 1 < pages}<a href={address(route.search, route.at + 1)}>Next</a>{/if}
    </nav>
  {/if}
{/if}
