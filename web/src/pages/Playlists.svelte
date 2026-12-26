<script lang="ts">
  import { all, picker, type Summary, type Song } from "../lib/playlists.svelte.ts";
  import { call, send } from "../lib/api.ts";
  import { player, type Playing } from "../lib/player.svelte.ts";
  import { route } from "../lib/route.svelte.ts";
  import { ago, count, length } from "../lib/format.ts";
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
  function create(copy?: Summary) {
    const name = prompt("Playlist name", copy ? copy.name + " copy" : "")?.trim();
    if (name)
      void act(async () => {
        const key = await call<number>("POST", "playlists", { name, copy: copy?.id });
        location.hash = "#/playlists/" + key;
      });
  }
  function change(body: unknown) {
    void act(() => send("PUT", "playlists/" + id, body));
  }
  function rename(list: Summary) {
    const name = prompt("Playlist name", list.name)?.trim();
    if (name) change({ rename: name });
  }
  function remove(list: Summary) {
    if (confirm("Delete “" + list.name + "”? Your music files will stay in the library."))
      void act(async () => {
        await send("DELETE", "playlists/" + list.id);
        location.hash = "#/playlists";
      });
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
    return m ? Math.floor(m / 60) + "h " + (m % 60) + "m" : "";
  }
</script>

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
    <button class="primary" onclick={() => create()}>+ New playlist</button>
  </div>
  <input
    type="search"
    placeholder="Search playlists"
    aria-label="Search playlists"
    bind:value={filter}
  />
  <ul class="cards library">
    {#each lists.filter((l) => matches(l.name)) as list (list.id)}
      <li>
        <a href="#/playlists/{list.id}">
          {@render artwork(list)}<span class="title">{list.name}</span>
        </a>
        <p class="sub">{count(list.songs, "track")} {duration(list.ms)}</p>
        {#if list.sync}<p class="sub">{list.server ?? "Media server"} · {status(list)}</p>{/if}
      </li>
    {/each}
  </ul>
  {#if !loading && !lists.length}<p>
      Create a playlist, then add music from Tracks or an album.
    </p>{/if}
{:else}
  <a href="#/playlists">‹ Playlists</a>
  {#if current}
    <div class="hero">
      {@render artwork(current)}
      <div>
        <h1>{current.name}</h1>
        <p>{count(current.songs, "track")} {duration(current.ms)}</p>
        <label>
          <input
            type="checkbox"
            checked={current.sync}
            disabled={busy || (!current.server && !current.sync)}
            onchange={(event) => change({ sync: event.currentTarget.checked })}
          />
          Sync to {current.server ?? "media server"}
        </label>
        <p class="quiet">
          Changes flow from vibedigger only. Turning sync off or deleting this list keeps the server
          copy.
        </p>
        {#if current.sync || !current.server}<p role="status">
            {status(current)}
            {#if current.sync_error && current.server && current.sync}<button
                disabled={busy}
                onclick={() => change({ sync: true })}
              >
                Retry now
              </button>{/if}
          </p>{/if}

        <div class="actions">
          <button class="primary" disabled={!shown.some((s) => s.file)} onclick={() => play()}>
            Play
          </button>
          <button disabled={!shown.some((s) => s.file)} onclick={() => play(0, true)}>
            Shuffle
          </button>
          <a href="#/tracks">+ Add tracks</a>
          <button onclick={() => rename(current)}>Rename</button>
          <button onclick={() => create(current)}>Duplicate</button>
          <button
            onclick={() => exportList(current)}
            title="Save in the music folder. Unavailable tracks are skipped."
          >
            Export M3U8
          </button>
          <button onclick={() => remove(current)}>Delete</button>
        </div>
      </div>
    </div>
    <input
      type="search"
      placeholder="Filter tracks"
      aria-label="Filter tracks"
      bind:value={filter}
    />
    {#if !songs.length}<p>Add tracks using + Playlist on a track, album or the player.</p>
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
                disabled={i === 0 || busy}
                aria-label={"Move " + song.title + " up"}
                onclick={() => move(song.id, shown[i - 1].id)}
              >
                ↑
              </button>
              <button
                disabled={i === shown.length - 1 || busy}
                aria-label={"Move " + song.title + " down"}
                onclick={() => move(song.id, shown[i + 1].id)}
              >
                ↓
              </button>
              <button disabled={busy} onclick={() => change({ remove: song.id })}>Remove</button>
            </div>
          </li>
        {/each}
      </ol>
    {/if}
  {:else if !loading}<p>Playlist unavailable.</p>{/if}
{/if}

<style>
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
  input[type="search"] {
    width: 100%;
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
