<!-- The line under the header: what the library holds and what a scan does. -->
<script lang="ts">
  import { startScan, type Library, type Problem } from "./api.ts";
  import { count, number } from "./format.ts";

  let { library, refresh }: { library: Library | undefined; refresh: () => void } = $props();

  const scan = $derived(library?.scan);
  const problems: Problem[] = ["missing", "unreadable", "untagged"];

  async function acceptMissing() {
    await startScan(true);
    refresh();
  }
</script>

<p class="status" role="status">
  {#if !library || !scan}
    Asking the app…
  {:else if scan.running && scan.total > 0}
    Reading {number(scan.done)} of {count(scan.total, "file")}.
  {:else if scan.running}
    Looking through the music folder.
  {:else if scan.last?.error}
    The last scan stopped: {scan.last.error}
    {#if scan.last.can_accept}
      <button type="button" onclick={acceptMissing}>They are gone, mark them missing</button>
    {/if}
  {:else}
    {count(library.artists, "artist")}, {count(library.albums, "album")},
    {count(library.files, "file")}.
  {/if}
  {#if library}
    {#if library.downloading > 0}
      <a href="#/downloads">{number(library.downloading)} downloading</a>{" "}
    {/if}
    {#if library.quarantined > 0}
      <a href="#/downloads/quarantine">{number(library.quarantined)} in quarantine</a>{" "}
    {/if}
    {#each problems.filter((problem) => library[problem] > 0) as problem (problem)}
      <a href="#/files/{problem}">{number(library[problem])} {problem}</a>{" "}
    {/each}
  {/if}
</p>
