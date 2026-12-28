<!-- The albums in the import folder. -->
<script lang="ts">
  import { get, send, type ImportList } from "../lib/api.ts";
  import { count, number } from "../lib/format.ts";
  import Icon from "../lib/Icon.svelte";
  import ImportAlbum from "../lib/ImportAlbum.svelte";
  import { address, route } from "../lib/route.svelte.ts";

  let list = $state.raw<ImportList>();
  let error = $state("");
  let timer: ReturnType<typeof setTimeout>;

  async function load(page: number) {
    clearTimeout(timer);
    try {
      const answer = await get<ImportList>(`imports?page=${page}`);
      if (route.page !== "import" || route.argument || page !== route.at) return;
      [list, error] = [answer, ""];
      clearTimeout(timer);
      if (answer.looking) timer = setTimeout(() => void load(page), 1_000);
    } catch (reason) {
      error = (reason as Error).message;
    }
  }
  async function look() {
    try {
      await send("POST", "imports/look");
    } catch (reason) {
      error = (reason as Error).message;
    }
    if (route.page === "import") await load(route.at);
  }
  $effect(() => {
    // Files may have been added since the last visit.
    if (!route.argument) void look();
    return () => clearTimeout(timer);
  });

  const pages = $derived(list ? Math.ceil(list.total / list.page_size) : 0);
</script>

{#if route.argument}
  {#key route.argument}
    <ImportAlbum id={Number(route.argument)} />
  {/key}
{:else}
  {#if error}<p role="alert">{error}</p>{/if}
  {#if list}
    <div class={{ "empty-state": !list.total && !list.problem }}>
      {#if !list.total && !list.problem}
        <Icon name="import" />
        <h2>{list.looking ? "Checking your import folder…" : "Your import folder is empty"}</h2>
      {/if}
      <p class="quiet">
        Put albums or songs in <code>{list.folder}</code>. Review where each file goes before
        anything moves. Originals stay until the files are in your library.
      </p>
      {#if list.problem}<p role="alert">{list.problem}.</p>{/if}
      <button type="button" disabled={list.looking} onclick={look}>
        <Icon name="scan" /> Check folder
      </button>
      {#if list.looking}<span class="quiet" role="status">
          Reading files and matching albums…
        </span>{/if}
    </div>
  {/if}
  {#if list && !list.problem}
    {#if list.total > 0}
      <div class="scroll">
        <table class="stack">
          <thead><tr><th>In the folder</th><th>Match</th><th></th></tr></thead>
          <tbody>
            {#each list.items as album (album.id)}
              <tr>
                <td class="path">
                  <a href="#/import/{album.id}">{album.title}</a>
                  <span class="quiet">{album.artist}</span>
                  <br /><span class="quiet">{album.folder}</span>
                </td>
                <td>
                  {#if album.matched_title}
                    {album.matched_title} <span class="quiet">{album.matched_artist}</span>
                    <br /><span class="quiet">
                      {number(album.matched)} of {count(album.files, "file")} matched
                      {#if album.score !== null}
                        · {album.score < 85 ? "doubtful, " : ""}{album.score}% sure
                      {/if}
                    </span>
                  {:else if album.looked}
                    No match found
                  {:else if list.looking}
                    <span class="quiet">Waiting for its turn</span>
                  {/if}
                  {#if album.error}<span class="quiet">Did not answer: {album.error}</span>{/if}
                </td>
                <td class="number"><a href="#/import/{album.id}">Check and import</a></td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}
    {#if pages > 1}
      <nav class="pages" aria-label="Pages">
        {#if route.at > 0}<a href={address("", route.at - 1)}>Previous</a>{/if}
        <span class="quiet">Page {number(route.at + 1)} of {number(pages)}</span>
        {#if route.at + 1 < pages}<a href={address("", route.at + 1)}>Next</a>{/if}
      </nav>
    {/if}
  {:else if !list && !error}
    <p role="status">Asking the app…</p>
  {/if}
{/if}
