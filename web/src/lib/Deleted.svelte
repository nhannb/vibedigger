<!-- Says that a file was deleted, and offers to bring it back. -->
<script lang="ts">
  import { send } from "./api.ts";

  interface Props {
    title: string;
    /** The entry in the recycle bin. Null if the file was gone already. */
    recycled: number | null;
    restored: () => void;
  }
  let { title, recycled, restored }: Props = $props();

  let error = $state("");

  async function undo() {
    try {
      await send("POST", `recycled/${recycled}/restore`);
      restored();
    } catch (reason) {
      error = (reason as Error).message;
    }
  }
</script>

<p class="status" role="status">
  {#if recycled === null}
    Removed “{title}” from the library.
  {:else}
    Moved “{title}” to the <a href="#/downloads/recycled">recycle bin</a>.
    <button type="button" onclick={undo}>Undo</button>
  {/if}
</p>
{#if error}<p role="alert">{error}</p>{/if}
