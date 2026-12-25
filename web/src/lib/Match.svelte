<!-- Who the artist is at one service, and a way to correct that. -->
<script lang="ts">
  import { get, send, type Candidate, type Source } from "./api.ts";

  interface Props {
    artist: { id: number; name: string };
    source: Source;
    changed: () => void;
  }
  let { artist, source, changed }: Props = $props();

  let open = $state(false);
  // svelte-ignore state_referenced_locally
  let text = $state(artist.name);
  let found = $state.raw<Candidate[]>();
  let message = $state("");

  const basis = {
    linked: "Found through links that people checked.",
    name: "Found by name.",
    user: "You picked this one.",
  };
  const path = $derived(`artists/${artist.id}/matches/${source.id}`);

  async function search(event?: SubmitEvent) {
    event?.preventDefault();
    message = "Searching…";
    const query = new URLSearchParams({ source: source.id, search: text });
    try {
      found = await get<Candidate[]>(`artists/${artist.id}/candidates?${query}`);
      message = found.length === 0 ? `${source.name} has nobody with this name.` : "";
    } catch (reason) {
      found = undefined;
      message = (reason as Error).message;
    }
  }

  async function change(method: "PUT" | "DELETE", body?: { source_id: string | null }) {
    try {
      await send(method, path, body);
      open = false;
      changed();
    } catch (reason) {
      message = (reason as Error).message;
    }
  }

  function toggle() {
    open = !open;
    if (open) void search();
  }
</script>

<li>
  <p>
    <strong>{source.name}</strong>
    {#if source.page_url}
      <a href={source.page_url} target="_blank" rel="noreferrer">Artist page</a>
      <span class="quiet">
        {source.basis ? basis[source.basis] : ""}
        {source.is_base ? "Its list is the main one, and the others fill the gaps." : ""}
      </span>
    {:else if source.basis === "user"}
      <span class="quiet">You said the artist is not there.</span>
    {:else}
      <span class="quiet">Not found there.</span>
    {/if}
    <button type="button" onclick={toggle} aria-expanded={open}>
      {open ? "Close" : "Change"}
    </button>
  </p>
  {#if open}
    <form onsubmit={search}>
      <input type="search" bind:value={text} aria-label="Artist at {source.name}" required />
      <button>Search</button>
    </form>
    {#if message}<p role="status">{message}</p>{/if}
    <ul>
      {#each found ?? [] as one (one.id)}
        <li>
          <button type="button" onclick={() => change("PUT", { source_id: one.id })}>
            This one
          </button>
          <a href={one.page_url} target="_blank" rel="noreferrer">{one.name}</a>
          <span class="quiet">{one.note ?? ""}</span>
        </li>
      {/each}
    </ul>
    <p>
      <button type="button" onclick={() => change("PUT", { source_id: null })}>
        The artist is not at {source.name}
      </button>
      {#if source.basis === "user"}
        <button type="button" onclick={() => change("DELETE")}>Undo my choice</button>
      {/if}
    </p>
  {/if}
</li>

<style>
  li {
    padding: 0.5rem 0;
  }
  p {
    margin: 0;
  }
  ul {
    list-style: none;
    padding: 0;
  }
  form {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
    align-items: center;
  }
</style>
