<script lang="ts">
  import { tick } from "svelte";
  import { call, send } from "./api.ts";
  import { all, picker, type Summary } from "./playlists.svelte.ts";
  import { count } from "./format.ts";
  import Icon from "./Icon.svelte";
  import Cover from "./Cover.svelte";
  let dialog: HTMLDialogElement;
  let input = $state<HTMLInputElement>();
  type Choice = Pick<Summary, "id" | "name" | "songs" | "covers">;
  let lists = $state.raw<Choice[]>([]);
  let filter = $state("");
  let error = $state("");
  let busy = $state(false);
  let creating = $state(false);
  let loading = $state(false);
  let name = $state("");
  let notice = $state("");
  let timer: ReturnType<typeof setTimeout>;
  const matches = $derived(
    lists.filter((l) => l.name.toLowerCase().includes(filter.trim().toLowerCase())),
  );
  $effect(() => {
    if (!picker.item) return;
    filter = "";
    error = "";
    lists = [];
    creating = false;
    notice = "";
    loading = true;
    let active = true;
    dialog.showModal();
    void tick().then(() => {
      if (active) input?.focus();
    });
    all<Summary>("playlists")
      .then((rows) => {
        if (active) lists = rows;
      })
      .catch((e) => {
        if (active) error = e.message;
      })
      .finally(() => {
        if (active) loading = false;
      });
    return () => {
      active = false;
    };
  });
  $effect(() => () => clearTimeout(timer));
  async function mode(create: boolean) {
    creating = create;
    error = "";
    name = filter.trim();
    await tick();
    input?.focus();
    input?.select();
  }
  async function add(list?: Choice) {
    if (busy || !picker.item) return;
    const title = list?.name ?? name.trim();
    if (!title) return;
    busy = true;
    error = "";
    try {
      const id = list?.id ?? (await call<number>("POST", "playlists", { name: title }));
      if (!list) {
        lists = [...lists, { id, name: title, songs: 0, covers: [] }];
        creating = false;
        filter = "";
      }
      await send("PUT", "playlists/" + id, picker.item);
      dialog.close();
      notice = "Added to " + title;
      clearTimeout(timer);
      timer = setTimeout(() => (notice = ""), 3000);
    } catch (e) {
      error = (e as Error).message;
    } finally {
      busy = false;
      picker.revision++;
    }
  }
</script>

<dialog
  bind:this={dialog}
  aria-labelledby="picker-heading"
  oncancel={(event) => {
    if (busy) event.preventDefault();
  }}
  onclose={() => (picker.item = undefined)}
>
  <header>
    <h2 id="picker-heading">{creating ? "New playlist" : "Add to playlist"}</h2>
    <button
      class="icon-action"
      title="Close"
      aria-label="Close"
      disabled={busy}
      onclick={() => dialog.close()}
    >
      <Icon name="close" />
    </button>
  </header>
  {#if error}<p role="alert">{error}</p>{/if}
  {#if creating}
    <form
      onsubmit={(event) => {
        event.preventDefault();
        void add();
      }}
    >
      <label>
        Playlist name<input
          bind:this={input}
          bind:value={name}
          maxlength="256"
          required
          disabled={busy}
        />
      </label>
      <footer>
        <button type="button" disabled={busy} onclick={() => mode(false)}>Back</button>
        <button class="primary" disabled={busy || !name.trim()}>Create and add</button>
      </footer>
    </form>
  {:else}
    <div class="search">
      <Icon name="magnify" /><input
        type="search"
        placeholder="Search playlists"
        aria-label="Search playlists"
        bind:this={input}
        bind:value={filter}
      />
    </div>
    <div class="choices">
      {#each matches as list (list.id)}
        <button class="choice" disabled={busy} onclick={() => add(list)}>
          <span class="thumb" aria-hidden="true">
            {#if list.covers[0]}<Cover url={list.covers[0]} title="♪" />{:else}<Icon
                name="playlists"
              />{/if}
          </span>
          <span class="label">{list.name}<small>{count(list.songs, "track")}</small></span><Icon
            name="search"
          />
        </button>
      {:else}
        <p class="quiet">
          {loading
            ? "Loading playlists…"
            : lists.length
              ? "No matching playlists."
              : "Create your first playlist below."}
        </p>
      {/each}
    </div>
    <button class="create" disabled={busy} onclick={() => mode(true)}>
      <Icon name="addList" /> New playlist
    </button>
  {/if}
</dialog>
{#if notice}<div class="confirmation" role="status"><Icon name="check" />{notice}</div>{/if}

<style>
  dialog {
    background: var(--paper);
    color: var(--text);
    border: 1px solid var(--line);
    width: min(25rem, 92vw);
    max-height: 85dvh;
    box-sizing: border-box;
    padding: 1.15rem;
    border-radius: 0.85rem;
    box-shadow: 0 18px 70px #0005;
  }
  dialog::backdrop {
    background: #0009;
  }
  header,
  footer,
  .search,
  .confirmation {
    display: flex;
    align-items: center;
    gap: 0.6rem;
  }
  header {
    justify-content: space-between;
    margin-bottom: 1rem;
  }
  h2 {
    margin: 0;
    font-size: 1.3rem;
  }
  input {
    width: 100%;
    box-sizing: border-box;
    margin: 0;
  }
  label {
    display: grid;
    gap: 0.4rem;
  }
  .search {
    position: relative;
    color: var(--quiet);
  }
  .search :global(svg) {
    position: absolute;
    left: 0.8rem;
    pointer-events: none;
  }
  .search input {
    padding-left: 2.5rem;
    color: var(--text);
  }
  .choices {
    margin: 0.75rem -0.4rem;
    max-height: 44dvh;
    overflow-y: auto;
    padding: 0.3rem;
  }
  .choice,
  .create {
    width: 100%;
    border: 0;
    justify-content: flex-start;
    gap: 0.85rem;
    padding: 0.55rem;
  }
  .choice {
    font-size: 1rem;
    text-align: left;
  }
  .choice :global(svg),
  small {
    color: var(--quiet);
  }
  .choice:hover :global(svg),
  .create {
    color: var(--accent-text);
  }
  .thumb {
    display: grid;
    place-items: center;
    aspect-ratio: 1;
    background: var(--raised);
    border-radius: var(--radius);
    width: 2.75rem;
    flex: none;
  }
  .thumb :global(.cover) {
    width: 100%;
  }
  .label {
    flex: 1;
    overflow-wrap: anywhere;
  }
  small {
    display: block;
    font-weight: 400;
    margin-top: 0.15rem;
  }
  .create {
    border-top: 1px solid var(--line);
    padding-top: 0.9rem;
  }
  footer {
    justify-content: flex-end;
    margin-top: 1rem;
  }
  .confirmation {
    position: fixed;
    top: 1rem;
    left: 50%;
    transform: translateX(-50%);
    z-index: 6;
    background: var(--raised);
    color: var(--text);
    padding: 0.7rem 1rem;
    box-shadow: 0 8px 24px #0004;
    border-radius: var(--radius);
    overflow-wrap: anywhere;
  }
  .confirmation :global(svg) {
    color: var(--ok);
  }
</style>
