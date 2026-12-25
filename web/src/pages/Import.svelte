<!-- The albums in the import folder. -->
<script lang="ts">
  import { get, send, type ImportList } from "../lib/api.ts";
  import { count, number } from "../lib/format.ts";
  import ImportAlbum from "../lib/ImportAlbum.svelte";
  import { address, route } from "../lib/route.svelte.ts";

  let list = $state.raw<ImportList>();
  let error = $state("");
  let timer: ReturnType<typeof setTimeout>;

  async function load(page: number) {
    clearTimeout(timer);
    try {
      const answer = await get<ImportList>(`imports?page=${page}`);
      if (route.argument || page !== route.at) return;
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
    await load(route.at);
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
  <p class="kicker">Manage / From a folder</p>
  <h1>Import</h1>
  {#if list}
    <p class="quiet">
      Put albums or songs into <code>{list.folder}</code>. Nothing moves until you have seen where
      it goes. Files get the same checks as downloads, and the originals stay until they are in the
      library.
    </p>
    {#if list.problem}<p role="alert">{list.problem}.</p>{/if}
  {/if}
  {#if error}<p role="alert">{error}</p>{/if}

  {#if list && !list.problem}
    <p>
      <button type="button" disabled={list.looking} onclick={look}>Look again</button>
      <span class="quiet" role="status">
        {#if list.looking}
          Reading the files and asking which albums they are…
        {:else if list.total === 0}
          There is no music in the folder.
        {/if}
      </span>
    </p>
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
