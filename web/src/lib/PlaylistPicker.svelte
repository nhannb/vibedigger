<script lang="ts">
  import { call, send } from "./api.ts";
  import { all, picker, type Summary } from "./playlists.svelte.ts";
  let dialog: HTMLDialogElement;
  let lists = $state.raw<Summary[]>([]);
  let filter = $state("");
  let error = $state("");
  let busy = $state(false);
  $effect(() => {
    if (!picker.item) return;
    dialog.showModal();
    filter = "";
    error = "";
    lists = [];
    let current = true;
    all<Summary>("playlists")
      .then((rows) => {
        if (current) lists = rows;
      })
      .catch((e) => (error = e.message));
    return () => {
      current = false;
    };
  });
  async function add(id?: number) {
    const item = picker.item;
    const name = id ? null : prompt("Playlist name")?.trim();
    if (!id && !name) return;
    busy = true;
    try {
      id ??= await call<number>("POST", "playlists", { name });
      await send("PUT", "playlists/" + id, item);
      picker.revision++;
      dialog.close();
    } catch (e) {
      error = (e as Error).message;
    } finally {
      busy = false;
    }
  }
</script>

<dialog bind:this={dialog} onclose={() => (picker.item = undefined)} aria-label="Add to playlist">
  <h2>Add to playlist</h2>
  <input
    type="search"
    placeholder="Search playlists"
    aria-label="Search playlists"
    bind:value={filter}
  />
  {#if error}<p role="alert">{error}</p>{/if}
  {#each lists.filter((l) => l.name.toLowerCase().includes(filter.toLowerCase())) as list (list.id)}
    <button disabled={busy} onclick={() => add(list.id)}>{list.name} · {list.songs}</button>
  {/each}
  <button disabled={busy} class="primary" onclick={() => add()}>+ New playlist</button>
  <button onclick={() => dialog.close()}>Cancel</button>
</dialog>

<style>
  dialog {
    background: var(--paper);
    color: var(--text);
    border: 1px solid var(--line);
    width: min(24rem, 90vw);
    max-height: 80dvh;
    border-radius: var(--radius);
  }
  dialog::backdrop {
    background: #0009;
  }
  button,
  input {
    display: block;
    width: 100%;
    margin-top: 0.6rem;
    text-align: left;
  }
</style>
