<!-- What a scan does, above the page. -->
<script lang="ts">
  import { startScan, type Library } from "./api.ts";
  import { count, number } from "./format.ts";

  let { library, refresh }: { library: Library | undefined; refresh: () => void } = $props();

  const scan = $derived(library?.scan);

  async function acceptMissing() {
    await startScan(true);
    refresh();
  }
</script>

<div role="status">
  {#if !library || !scan}
    <p class="status">Asking the app…</p>
  {:else if scan.running}
    <p class="notice">
      {scan.total > 0
        ? `Reading ${number(scan.done)} of ${count(scan.total, "file")}.`
        : "Looking through the music folder."}
    </p>
  {:else if scan.last?.error}
    <p class="notice problem">
      The last scan stopped: {scan.last.error}
      {#if scan.last.can_accept}
        <button type="button" onclick={acceptMissing}>They are gone, mark them missing</button>
      {/if}
    </p>
  {/if}
</div>
