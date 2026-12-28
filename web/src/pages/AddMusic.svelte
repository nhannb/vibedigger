<script lang="ts">
  import Icon from "../lib/Icon.svelte";
  import { address, route } from "../lib/route.svelte.ts";
  import Search from "./Search.svelte";
  import Import from "./Import.svelte";

  // Keep the search draft and results mounted while reviewing the import folder.
  let find = $state("#/search");
  const importing = $derived(route.page === "import");
  $effect(() => {
    if (!importing) find = address(route.search, 0);
  });
</script>

{#if !importing || !route.argument}
  <h1>Add music</h1>
  <nav class="tabs" aria-label="Add music">
    <a href={find} aria-current={!importing ? "page" : undefined}>
      <Icon name="magnify" /> Find music
    </a>
    <a href="#/import" aria-current={importing ? "page" : undefined}>
      <Icon name="import" /> Import files
    </a>
  </nav>
{/if}
<div hidden={importing}><Search /></div>
{#if importing}<Import />{/if}
