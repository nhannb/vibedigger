<script lang="ts">
  import { tick } from "svelte";
  import { all, picker, type Summary, type Song } from "../lib/playlists.svelte.ts";
  import { call, send } from "../lib/api.ts";
  import { player, type Playing } from "../lib/player.svelte.ts";
  import { route } from "../lib/route.svelte.ts";
  import { ago, count, length } from "../lib/format.ts";
  import Icon from "../lib/Icon.svelte";
  import Cover from "../lib/Cover.svelte";
  let { version }: { version: number } = $props();
  let lists = $state.raw<Summary[]>([]);
  let songs = $state.raw<Song[]>([]);
  let error = $state("");
  let filter = $state("");
  let loading = $state(true);
  let busy = $state(false);
  let dragged: number | undefined;
  const id = $derived(Number(route.argument));
  const current = $derived(lists.find((l) => l.id === id));
  const matches = (text: string) => text.toLowerCase().includes(filter.trim().toLowerCase());
  const shown = $derived(songs.filter((s) => matches([s.title, s.artist, s.album].join(" "))));
  $effect(() => {
    void id;
    filter = "";
  });
  $effect(() => {
    void version;
    void picker.revision;
    const target = id;
    let active = true;
    loading = true;
    error = "";
    Promise.all([
      all<Summary>("playlists"),
      target ? all<Song>("playlists/" + target) : Promise.resolve([]),
    ])
      .then(([rows, tracks]) => {
        if (active) {
          lists = rows;
          songs = tracks;
          loading = false;
        }
      })
      .catch((e) => {
        if (active) {
          error = e.message;
          loading = false;
        }
      });
    return () => {
      active = false;
    };
  });
  $effect(() => {
    if (!lists.some((list) => list.sync && list.server)) return;
    const timer = setTimeout(
      () => picker.revision++,
      lists.some((list) => list.sync && list.pending) ? 5000 : 30000,
    );
    return () => clearTimeout(timer);
  });
  function status(list: Summary) {
    if (!list.server) return "Media server disconnected";
    if (list.pending) return "Sync pending";
    if (list.sync_error) return list.sync_error;
    return list.synced_at ? "Synced " + ago(list.synced_at) : "Waiting for sync";
  }
  async function act(run: () => Promise<void>) {
    if (busy) return;
    busy = true;
    try {
      await run();
      picker.revision++;
    } catch (e) {
      error = (e as Error).message;
    } finally {
      busy = false;
    }
  }
  let dialog: HTMLDialogElement;
  let field = $state<HTMLInputElement>();
  let cancelButton: HTMLButtonElement;
  let verb = $state<"Create" | "Copy" | "Rename" | "Delete">("Create");
  let target = $state<Summary>();
  let name = $state("");
  let saveError = $state("");
  async function open(action: typeof verb, list?: Summary) {
    target = list;
    verb = action;
    name = (list?.name ?? "") + (action === "Copy" ? " copy" : "");
    saveError = "";
    await tick();
    dialog.showModal();
    if (action === "Delete") cancelButton.focus();
    else {
      field?.focus();
      field?.select();
    }
  }
  async function save(event: SubmitEvent) {
    event.preventDefault();
    if (busy || (verb !== "Delete" && !name.trim())) return;
    busy = true;
    saveError = "";
    try {
      if (verb === "Delete" && target) {
        await send("DELETE", "playlists/" + target.id);
        location.hash = "#/playlists";
      } else if (verb === "Rename" && target) {
        await send("PUT", "playlists/" + target.id, { rename: name.trim() });
      } else {
        const key = await call<number>("POST", "playlists", {
          name: name.trim(),
          copy: target?.id,
        });
        location.hash = "#/playlists/" + key;
      }
      dialog.close();
      picker.revision++;
    } catch (e) {
      saveError = (e as Error).message;
    } finally {
      busy = false;
    }
  }
  function change(body: unknown) {
    void act(() => send("PUT", "playlists/" + id, body));
  }
  function move(track: number | undefined, target: number) {
    if (track && track !== target) change({ move: { track, target } });
    dragged = undefined;
  }
  function play(start = 0, shuffle = false) {
    const queue = shown.slice(start).filter((s) => s.file !== null);
    if (shuffle)
      for (let i = queue.length - 1; i > 0; i--) {
        const j = Math.floor(Math.random() * (i + 1));
        [queue[i], queue[j]] = [queue[j], queue[i]];
      }
    let index = 0;
    function next(): Playing | undefined {
      const s = queue[index++];
      if (!s) return;
      return {
        key: s.path ?? s.id,
        track: s.id,
        title: s.title,
        url: "/api/files/" + s.file + "/audio",
        isOwn: true,
        next: index < queue.length ? next : undefined,
      };
    }
    player.message = "";
    player.current = next();
  }
  function exportList(list: Summary) {
    const paths = songs.flatMap((s) => (s.path && !/[\r\n]/.test(s.path) ? ["./" + s.path] : []));
    const url = URL.createObjectURL(
      new Blob(["#EXTM3U\n" + paths.join("\n") + "\n"], { type: "audio/x-mpegurl" }),
    );
    const a = document.createElement("a");
    a.download = list.name + ".m3u8";
    a.href = url;
    a.click();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
  }
  function duration(ms: number) {
    const m = Math.round(ms / 60000);
    return m >= 60
      ? " · " + Math.floor(m / 60) + "h " + (m % 60) + "m"
      : m
        ? " · " + m + " min"
        : "";
  }
</script>

<dialog
  class="playlist-dialog"
  bind:this={dialog}
  aria-labelledby="playlist-heading"
  oncancel={(e) => {
    if (busy) e.preventDefault();
  }}
>
  <form onsubmit={save}>
    <header>
      <h2 id="playlist-heading">{verb === "Create" ? "New" : verb} playlist</h2>
      <button
        class="icon-action"
        type="button"
        aria-label="Close"
        disabled={busy}
        onclick={() => dialog.close()}
      >
        <Icon name="close" />
      </button>
    </header>
    {#if verb === "Delete"}<p>
        Delete “{target?.name}”? Your music files will stay in the library.
      </p>
    {:else}<label>
        Playlist name<input
          bind:this={field}
          bind:value={name}
          maxlength="256"
          required
          readonly={busy}
        />
      </label>{/if}
    {#if saveError}<p role="alert">{saveError}</p>{/if}
    <footer>
      <button bind:this={cancelButton} type="button" disabled={busy} onclick={() => dialog.close()}>
        Cancel
      </button>
      <button class="primary" disabled={busy || (verb !== "Delete" && !name.trim())}>
        {verb} playlist
      </button>
    </footer>
  </form>
</dialog>

{#snippet artwork(list: Summary)}
  <div class={["art", { single: list.covers.length < 2 }]}>
    {#each list.covers.length < 2 ? [list.covers[0] ?? null] : Array.from({ length: 4 }, (_, i) => list.covers[i % list.covers.length]) as url}
      <Cover {url} title={list.name} />
    {/each}
  </div>
{/snippet}
{#if error}<p role="alert">{error}</p>{/if}
{#if !id}
  <div class="actions">
    <h1>Playlists</h1>
    <button class="primary" onclick={() => open("Create")}>
      <Icon name="search" /> New playlist
    </button>
  </div>
  <div class="search-field">
    <Icon name="magnify" /><input
      type="search"
      placeholder="Search playlists"
      aria-label="Search playlists"
      bind:value={filter}
    />
  </div>
  <ul class="cards library">
    {#each lists.filter((l) => matches(l.name)) as list (list.id)}
      <li>
        <a href="#/playlists/{list.id}">
          {@render artwork(list)}<span class="title">{list.name}</span>
        </a>
        <p class="sub">{count(list.songs, "track")}{duration(list.ms)}</p>
        {#if list.sync}<p class="sub">{list.server ?? "Media server"} · {status(list)}</p>{/if}
      </li>
    {/each}
  </ul>
  {#if !loading && !lists.length}<div class="empty-state">
      <Icon name="playlists" />
      <h2>No playlists yet</h2>
      <p>Create a playlist, then add songs from Tracks or an album.</p>
    </div>
  {:else if !loading && !lists.some((l) => matches(l.name))}<p class="quiet">
      No matching playlists.
    </p>{/if}
{:else}
  <a href="#/playlists">‹ Playlists</a>
  {#if current}
    <div class="hero">
      {@render artwork(current)}
      <div>
        <h1>{current.name}</h1>
        <p class="quiet meta">{count(current.songs, "track")}{duration(current.ms)}</p>
        <div class="actions toolbar">
          <button class="primary" disabled={!shown.some((s) => s.file)} onclick={() => play()}>
            <Icon name="play" />Play
          </button>
          <button
            class="icon-action"
            title="Shuffle"
            aria-label="Shuffle"
            disabled={!shown.some((s) => s.file)}
            onclick={() => play(0, true)}
          >
            <Icon name="shuffle" />
          </button>
          <a href="#/library/tracks"><Icon name="search" /> Add tracks</a>
          <div class="management">
            <button
              class="icon-action"
              title="Rename playlist"
              aria-label="Rename playlist"
              onclick={() => open("Rename", current)}
            >
              <Icon name="edit" />
            </button>
            <button
              class="icon-action"
              title="Duplicate playlist"
              aria-label="Duplicate playlist"
              onclick={() => open("Copy", current)}
            >
              <Icon name="copy" />
            </button>
            <button
              class="icon-action"
              title="Export M3U8 to your music folder"
              aria-label="Export M3U8"
              onclick={() => exportList(current)}
            >
              <Icon name="downloads" />
            </button>
            <button
              class="icon-action"
              title="Delete playlist"
              aria-label="Delete playlist"
              onclick={() => open("Delete", current)}
            >
              <Icon name="trash" />
            </button>
          </div>
        </div>
        <div class="sync">
          <label>
            <input
              type="checkbox"
              role="switch"
              checked={current.sync}
              disabled={busy || (!current.server && !current.sync)}
              onchange={(event) => change({ sync: event.currentTarget.checked })}
            />Sync to {current.server ?? "media server"}
          </label>
          {#if current.sync || !current.server}
            <span class="quiet" role="status">{status(current)}</span>
            {#if current.sync && current.server && current.sync_error}<button
                disabled={busy}
                onclick={() => change({ sync: true })}
              >
                Retry now
              </button>{/if}
          {/if}
          <details>
            <summary>How sync works</summary>
            <p class="quiet">
              Edits flow from vibedigger to the server. Turning sync off or deleting this playlist
              leaves the server copy intact.
            </p>
          </details>
        </div>
      </div>
    </div>
    <div class="search-field">
      <Icon name="magnify" /><input
        type="search"
        placeholder="Filter tracks"
        aria-label="Filter tracks"
        bind:value={filter}
      />
    </div>
    {#if !songs.length}<p>Choose Add to playlist on a track, an album or the player.</p>
    {:else}
      <ol>
        {#each shown as song, i (song.id)}
          <li
            ondragover={(e) => e.preventDefault()}
            ondrop={(e) => {
              e.preventDefault();
              move(dragged, song.id);
            }}
          >
            <button
              class="handle"
              draggable="true"
              ondragstart={(e) => {
                dragged = song.id;
                e.dataTransfer?.setData("text/plain", String(song.id));
              }}
              ondragend={() => (dragged = undefined)}
              aria-label={"Move " + song.title + " up"}
              disabled={busy}
              onclick={() => {
                if (i) move(song.id, shown[i - 1].id);
              }}
            >
              ⠿ {i + 1}
            </button>
            <div>
              <button class="song" disabled={!song.file} onclick={() => play(i)}>
                {song.title}
              </button><br /><span class="quiet">{song.artist} · {song.album}</span>
            </div>
            <span>{song.file ? length(song.ms) : "Unavailable"}</span>
            <div class="actions">
              <button
                class="icon-action"
                title="Move up"
                disabled={i === 0 || busy}
                aria-label={"Move " + song.title + " up"}
                onclick={() => move(song.id, shown[i - 1].id)}
              >
                <Icon name="up" />
              </button>
              <button
                class="icon-action"
                title="Move down"
                disabled={i === shown.length - 1 || busy}
                aria-label={"Move " + song.title + " down"}
                onclick={() => move(song.id, shown[i + 1].id)}
              >
                <Icon name="down" />
              </button>
              <button
                class="icon-action"
                title="Remove from playlist"
                aria-label="Remove {song.title} from playlist"
                disabled={busy}
                onclick={() => change({ remove: song.id })}
              >
                <Icon name="close" />
              </button>
            </div>
          </li>
        {/each}
      </ol>
    {/if}
  {:else if !loading}<p>Playlist unavailable.</p>{/if}
{/if}

<style>
  .hero h1 {
    font-size: clamp(2rem, 4vw, 3.4rem);
    line-height: 1.08;
  }
  .meta {
    margin: 0.5rem 0 1.2rem;
  }
  .toolbar a {
    display: inline-flex;
    align-items: center;
    gap: 0.3rem;
    text-decoration: none;
    font-weight: 600;
    font-size: 0.9rem;
    min-height: 2.75rem;
  }
  .toolbar .primary {
    border-radius: 2rem;
    padding-inline: 1.15rem;
  }
  .management,
  .sync,
  .sync label {
    display: flex;
    align-items: center;
  }
  .management {
    margin-left: 0.35rem;
    border-left: 1px solid var(--line-strong);
    padding-left: 0.65rem;
  }
  .sync {
    gap: 0.35rem 1rem;
    flex-wrap: wrap;
    border-top: 1px solid var(--line);
    margin-top: 0.9rem;
    padding-top: 0.7rem;
    font-size: 0.88rem;
  }
  .sync label {
    gap: 0.5rem;
    cursor: pointer;
    min-height: 2.25rem;
  }
  .sync input {
    appearance: none;
    position: relative;
    width: 2.2rem;
    height: 1.25rem;
    border-radius: 1rem;
    background: var(--line-strong);
    margin: 0;
    cursor: pointer;
  }
  .sync input:before {
    content: "";
    position: absolute;
    top: 50%;
    left: 0.16rem;
    transform: translateY(-50%);
    width: 0.85rem;
    height: 0.85rem;
    border-radius: 50%;
    background: var(--text);
  }
  .sync input:checked {
    background: var(--accent-fill);
    border-color: var(--accent-fill);
  }
  .sync input:checked:before {
    left: auto;
    right: 0.16rem;
    background: var(--on-accent);
  }
  .sync summary {
    cursor: pointer;
    color: var(--quiet);
  }
  .sync details[open] {
    flex-basis: 100%;
  }
  .handle {
    border: none;
    color: var(--quiet);
    padding: 0.2rem;
    font-family: var(--mono);
  }
  ol .actions {
    gap: 0;
  }
  @media (max-width: 56rem) {
    .management {
      margin: 0;
      border: 0;
      padding: 0;
      flex-basis: 100%;
    }
  }
  @media (max-width: 47.5rem) {
    .sync label,
    .sync summary {
      min-height: 2.75rem;
      line-height: 2.75rem;
    }
    .hero .art {
      width: 7rem;
    }
  }

  .actions,
  .hero {
    display: flex;
    gap: 0.6rem;
    flex-wrap: wrap;
    align-items: center;
  }
  .hero {
    gap: 1.5rem;
    margin: 1.5rem 0;
  }
  .hero > div:last-child {
    flex: 1 1 20rem;
    min-width: 0;
  }
  h1 {
    margin: 0 auto 0 0;
    overflow-wrap: anywhere;
  }
  .search-field {
    margin: 1rem 0;
  }
  .art {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    aspect-ratio: 1;
    overflow: hidden;
    border-radius: var(--radius);
  }
  .art.single {
    grid-template-columns: 1fr;
  }
  .hero .art {
    width: min(12rem, 50vw);
  }
  ol {
    padding: 0;
  }
  ol li {
    display: grid;
    grid-template-columns: auto 1fr auto auto;
    gap: 1rem;
    align-items: center;
    border-bottom: 1px solid var(--line);
    padding: 0.75rem 0;
    overflow-wrap: anywhere;
  }
  button[draggable] {
    cursor: grab;
  }
  .song {
    background: none;
    padding: 0;
    border: none;
    text-align: left;
    font-weight: bold;
  }
  @media (max-width: 700px) {
    ol li {
      grid-template-columns: auto 1fr auto;
      gap: 0.5rem;
    }
    ol .actions {
      grid-column: 2/-1;
    }
  }
</style>
