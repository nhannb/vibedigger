<script lang="ts">
  import { picker } from "../lib/playlists.svelte.ts";
  import { forget, play, player, preview, stop, toggle } from "../lib/player.svelte.ts";
  import { fill } from "../lib/queue.ts";
  import { call, get, send, type AlbumDetail, type Song } from "../lib/api.ts";
  import Cover from "../lib/Cover.svelte";
  import Deleted from "../lib/Deleted.svelte";
  import Find from "../lib/Find.svelte";
  import { count, kind, length, number, quality, year } from "../lib/format.ts";
  import Icon from "../lib/Icon.svelte";
  import Torrents from "../lib/Torrents.svelte";
  import { trail } from "../lib/trail.svelte.ts";

  interface Props {
    id: number;
    version: number;
    canDownload: boolean;
    hasTorrents: boolean;
  }
  let { id, version, canDownload, hasTorrents }: Props = $props();

  let album = $state.raw<AlbumDetail>();
  let error = $state("");
  let reading = $state(false);
  /** The track that is being looked for. */
  let finding = $state<number>();
  let started = $state("");
  /** The album whose torrents are shown. */
  let browsing = $state<number>();
  /** The path of the file that another copy is being looked for. */
  let replacing = $state<string>();
  let deleted = $state.raw<{ title: string; recycled: number | null }>();

  async function remove(song: Song) {
    if (song.file_id === null) return;
    deleted = undefined;
    started = "";
    const file = song.file_id;
    try {
      const { recycled } = await call<{ recycled: number | null }>("DELETE", `files/${file}`);
      forget(file);
      deleted = { title: song.title, recycled };
      error = "";
      await load();
    } catch (reason) {
      error = (reason as Error).message;
    }
  }

  /** One row can be one of several files of a song. */
  const keyOf = (song: Song) => song.path ?? song.track_id;

  /** The file that plays for a row. A missing song has none. */
  function fileOf(song: Song) {
    // The song on another edition is the same, unless that is not sure.
    const other = song.elsewhere?.unsure === false ? song.elsewhere.file_id : null;
    return song.missing ? null : (song.file_id ?? other);
  }

  /** The row is in the player: its song in the queue, or its clip. */
  function chosen(song: Song) {
    if (player.preview) return player.preview.key === `clip${song.track_id}`;
    const current = player.queue.songs[player.queue.at];
    return current?.track === song.track_id && current.file === fileOf(song);
  }
  const action = (song: Song) =>
    !chosen(song) ? "Play" : player.preview ? "Stop" : player.playing ? "Pause" : "Play";

  function chooseSong(song: Song, index: number) {
    if (chosen(song)) {
      if (player.preview) stop();
      else toggle();
      return;
    }
    if (!album) return;
    if (fileOf(song) === null) {
      preview({
        key: `clip${song.track_id}`,
        title: song.title,
        url: `/api/tracks/${song.track_id}/clip`,
        own: false,
      });
      return;
    }
    const listed = album.songs.map((s) => ({
      track: s.track_id,
      title: s.title,
      artist: s.artist,
      album: album!.title,
      albumId: album!.id,
      artistId: album!.artist_id,
      file: fileOf(s),
      elsewhere: s.file_id === null || undefined,
    }));
    play(fill(listed, index));
  }

  $effect(() => {
    // Not when only the version changes.
    void id;
    return () => {
      finding = undefined;
      replacing = undefined;
      deleted = undefined;
    };
  });

  async function load() {
    try {
      album = await get<AlbumDetail>(`albums/${id}`);
      error = "";
    } catch (reason) {
      error = (reason as Error).message;
    }
  }

  async function readSongs() {
    reading = true;
    try {
      await send("POST", `albums/${id}/songs`);
      await load();
    } catch (reason) {
      error = (reason as Error).message;
    }
    reading = false;
  }

  async function choose(method: "PUT" | "DELETE", edition: number) {
    try {
      await send(method, `albums/${edition}/target`);
      await load();
    } catch (reason) {
      error = (reason as Error).message;
    }
  }

  async function complete() {
    try {
      const { songs } = await call<{ songs: number }>("POST", `albums/${id}/complete`);
      started =
        songs === 0 ? "There is nothing to get." : `Getting ${count(songs, "song")}, one by one.`;
    } catch (reason) {
      error = (reason as Error).message;
    }
  }

  $effect(() => {
    void version;
    void load().then(() => {
      if (album?.needs_songs && !reading) void readSongs();
    });
  });

  $effect(() => {
    if (!album) return;
    trail.items = [
      { text: "Albums", href: "#/library/albums" },
      { text: album.artist, href: `#/artist/${album.artist_id}` },
      { text: album.title },
    ];
  });
  $effect(() => () => void (trail.items = []));

  const manyDiscs = $derived(new Set(album?.songs.map((song) => song.disc)).size > 1);
  const manyArtists = $derived(album?.songs.some((song) => song.artist !== album?.artist));
  /** A song counts once, however many files or rows it has. */
  const ids = (songs: Song[]) => new Set(songs.map((song) => song.track_id));
  const isAbsent = (song: Song) => song.path === null && song.elsewhere?.unsure !== false;
  const total = $derived(ids(album?.songs ?? []).size);
  const owned = $derived(ids(album?.songs.filter((song) => !isAbsent(song)) ?? []).size);
  /** Songs with a file that can be read. */
  const here = $derived(
    ids(album?.songs.filter((song) => song.path !== null && !song.missing) ?? []),
  );
  /** Songs whose files are all gone. */
  const gone = $derived(
    [...ids(album?.songs.filter((song) => song.missing) ?? [])].filter((id) => !here.has(id))
      .length,
  );
  const elsewhere = $derived(owned - here.size - gone);
  /** Missing songs that "Get missing songs" would fetch. */
  const toGet = $derived(
    ids(album?.songs.filter((song) => isAbsent(song) && !song.deleted) ?? []).size,
  );

  const coverage = $derived.by(() => {
    if (here.size === total) return `All ${count(total, "song")} here`;
    if (elsewhere === 0 && gone === 0) return `${number(owned)} of ${count(total, "song")} here`;
    return [
      `${number(here.size)} here`,
      elsewhere > 0 && `${number(elsewhere)} elsewhere`,
      total > owned && `${number(total - owned)} missing`,
      gone > 0 && `${count(gone, "file")} gone`,
    ]
      .filter(Boolean)
      .join(", ");
  });
</script>

{#if album}
  <div class="top">
    <div class="cover">
      <Cover
        url={album.cover_url ?? `/api/albums/${id}/cover`}
        title={album.title}
        share={total > 0 ? owned / total : 0}
      />
    </div>
    <div class="about">
      <p class="kicker">
        {kind(album)}{album.release_date ? ` / ${year(album.release_date)}` : ""}
      </p>
      <h1>{album.title}</h1>
      {#if here.size}<button onclick={() => (picker.item = { album: id })}>
          <Icon name="addList" /> Add album to playlist
        </button>{/if}
      <p class="facts">
        <a href="#/artist/{album.artist_id}">{album.artist}</a>
        {#if total > 0}· {coverage}{/if}
      </p>
      {#if total > 0}
        <!-- The line above says the same in words. -->
        <div class={["bar", owned === total && "complete"]} aria-hidden="true">
          <span style:width="{(here.size / total) * 100}%"></span>
          <span class="elsewhere" style:width="{(elsewhere / total) * 100}%"></span>
        </div>
        {#if started}
          <p role="status">{started} <a href="#/downloads">Show downloads</a></p>
        {/if}
        {#if canDownload && toGet > 0}
          <p class="get">
            {#if !started}
              <button type="button" class="primary" onclick={complete}>
                <Icon name="downloads" /> Get missing songs
              </button>
            {/if}
            {#if hasTorrents}
              <button type="button" onclick={() => (browsing = id)}>Find torrents</button>
            {/if}
          </p>
        {/if}
      {/if}
    </div>
  </div>

  {#if browsing === id}
    {#key id}
      <Torrents album={id} picked={load} close={() => (browsing = undefined)} />
    {/key}
  {/if}

  {#if album.editions.length > 1}
    <h2>Editions</h2>
    <p class="quiet">
      Only one edition is completed, so that no song is downloaded twice. The most complete one is
      chosen unless you pick another.
    </p>
    <div class="scroll">
      <table>
        <thead>
          <tr><th>Edition</th><th>Year</th><th class="number">Songs</th><th>To complete</th></tr>
        </thead>
        <tbody>
          {#each album.editions as edition (edition.id)}
            <tr>
              <td>
                {#if edition.id === album.id}
                  <strong>{edition.title}</strong>
                {:else}
                  <a href="#/album/{edition.id}">{edition.title}</a>
                {/if}
                <span class="quiet">
                  {edition.source ? `Listed by ${edition.source}` : "Only in your folder"}
                </span>
              </td>
              <td>{year(edition.release_date)}</td>
              <td class="number">{edition.songs ?? ""}</td>
              <td>
                {#if edition.is_locked}
                  Your choice
                  <button type="button" onclick={() => choose("DELETE", edition.id)}>Undo</button>
                {:else if edition.is_target}
                  Chosen for you
                {:else}
                  <button type="button" onclick={() => choose("PUT", edition.id)}>Pick</button>
                {/if}
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}

  <h2>
    Songs {#if total > 0}<span class="quiet">{number(total)}</span>{/if}
  </h2>
  {#if deleted}
    <Deleted
      title={deleted.title}
      recycled={deleted.recycled}
      restored={() => {
        deleted = undefined;
        void load();
      }}
    />
  {/if}

  {#if reading}<p class="status" role="status">Reading the songs of this release…</p>{/if}
  {#if album.songs.length > 0}
    <table class="songs">
      <thead>
        <tr>
          <th class="number">#</th>
          <th>Title</th>
          <th class="number">Time</th>
          <th>Quality</th>
          <th class="state">Status</th>
          <th><span class="hidden">Actions</span></th>
        </tr>
      </thead>
      <tbody>
        {#each album.songs as song, index (keyOf(song))}
          <tr class={{ absent: isAbsent(song) || song.missing }}>
            <td class="number index">
              {manyDiscs ? `${song.disc}-${song.number ?? "?"}` : song.number}
            </td>
            <td class="title">
              <div>
                <button
                  type="button"
                  class="play"
                  aria-label="{action(song)} {song.title}"
                  onclick={() => chooseSong(song, index)}
                >
                  <svg viewBox="0 0 10 10" aria-hidden="true">
                    <path
                      d={action(song) === "Stop"
                        ? "M1.5 1.5h7v7h-7z"
                        : action(song) === "Pause"
                          ? "M2 1h2v8H2zM6 1h2v8H6z"
                          : "M2 .5v9L9.5 5z"}
                    />
                  </svg>
                </button>
                <span>
                  <b>{song.title}</b>
                  {#if manyArtists}<span class="quiet">{song.artist}</span>{/if}
                </span>
              </div>
            </td>
            <td class="number time">{length(song.duration_ms)}</td>
            <td class="quality">
              {#if song.elsewhere}
                {song.elsewhere.unsure ? "Maybe on" : "On"}
                <a href="#/album/{song.elsewhere.album_id}">{song.elsewhere.album}</a>
              {:else if song.path === null}
                <span class="gap">{song.deleted ? "Deleted" : "Missing"}</span>
              {:else}
                {quality(song)}
              {/if}
            </td>
            <td class="state">
              {#if song.missing}
                <span class="gap">File gone</span>
              {:else if song.path !== null}
                <span class="ok">✓ Owned</span>
              {:else if song.elsewhere?.unsure === false}
                <span class="ok">Elsewhere</span>
              {:else if canDownload}
                <button
                  type="button"
                  aria-label="Find {song.title}"
                  disabled={finding === song.track_id}
                  onclick={() => {
                    replacing = undefined;
                    finding = song.track_id;
                  }}
                >
                  Find
                </button>
              {:else}
                <span class="gap">Not here</span>
              {/if}
            </td>
            <td class="actions">
              {#if song.file_id && !song.missing}<button
                  class="icon-action"
                  title="Add to playlist"
                  aria-label="Add {song.title} to playlist"
                  onclick={() => (picker.item = { track: song.track_id })}
                >
                  <Icon name="addList" />
                </button>{/if}
              {#if song.path !== null}
                {#if canDownload && !song.missing}
                  <button
                    type="button"
                    class="icon-action"
                    title="Replace file"
                    aria-label="Replace {song.title}"
                    disabled={replacing === song.path}
                    onclick={() => {
                      finding = undefined;
                      replacing = song.path ?? undefined;
                    }}
                  >
                    <Icon name="replace" />
                  </button>
                {/if}
                <button
                  type="button"
                  class="icon-action"
                  title="Move to recycle bin"
                  aria-label="Delete {song.title}"
                  onclick={() => remove(song)}
                >
                  <Icon name="trash" />
                </button>
              {/if}
            </td>
          </tr>
          {#if replacing !== undefined && replacing === song.path && song.file_id !== null}
            <tr class="find">
              <td colspan="6">
                <Find
                  track={song.track_id}
                  title={song.title}
                  file={song.file_id}
                  arrived={() => {
                    replacing = undefined;
                    void load();
                  }}
                  close={() => (replacing = undefined)}
                />
              </td>
            </tr>
          {/if}
          {#if finding === song.track_id && song.path === null}
            <tr class="find">
              <td colspan="6">
                <Find
                  track={song.track_id}
                  title={song.title}
                  arrived={load}
                  close={() => (finding = undefined)}
                />
              </td>
            </tr>
          {/if}
        {/each}
      </tbody>
    </table>
  {:else if !reading && !error}
    <p class="quiet">The songs of this release are not known.</p>
  {/if}
{/if}
{#if error}<p role="alert">{error}</p>{/if}

<style>
  .top {
    align-items: center;
    margin: 0.5rem 0 2.5rem;
  }
  .cover {
    width: 14.5rem;
    box-shadow: 0 5px 14px #0003;
  }
  .about {
    flex: 1 1 18rem;
  }
  .about p {
    margin: 0.5rem 0;
  }
  .about h1 {
    margin: 0.5rem 0;
  }
  .get {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
  }
  .facts {
    color: var(--quiet);
  }
  .facts a {
    color: inherit;
  }
  .bar {
    display: flex;
    max-width: 20rem;
    height: 0.25rem;
    margin: 0.5rem 0 1.25rem;
    overflow: hidden;
    color: var(--gap);
    background: var(--line);
    border-radius: 3px;
  }
  .bar.complete {
    color: var(--ok);
  }
  .bar span {
    background: currentColor;
  }
  .bar .elsewhere {
    opacity: 0.45;
  }
  h2 {
    margin: 2rem 0 0.9rem;
  }
  .songs td {
    vertical-align: middle;
  }
  .index,
  .time {
    font: 0.75rem var(--mono);
    color: var(--quiet);
  }
  .title > div {
    display: flex;
    align-items: center;
    gap: 0.6rem;
  }
  .title b {
    display: block;
    font-weight: 600;
  }
  .title .quiet {
    font-size: 0.85rem;
  }
  th.state,
  td.state {
    text-align: right;
    white-space: nowrap;
  }
  td.actions {
    text-align: right;
    white-space: nowrap;
  }

  .quality a {
    font-weight: 400;
    text-decoration: underline;
  }
  .absent {
    background: var(--wash);
  }
  .gap {
    color: var(--gap);
  }
  .ok {
    color: var(--ok);
  }
  .play {
    flex: none;
    border: 0;
    min-height: 0;
    padding: 0.5rem;
    margin-left: -0.5rem;
    color: var(--quiet);
  }
  .play:hover,
  .play[aria-label^="Stop"],
  .play[aria-label^="Pause"] {
    color: var(--accent-text);
  }
  .play svg {
    width: 0.8rem;
    height: 0.8rem;
    fill: currentColor;
  }
  .find:hover {
    background: none;
  }
  @media (max-width: 47.5rem) {
    .cover {
      width: 9.5rem;
    }
    .about {
      flex-basis: 100%;
    }
    .top {
      gap: 1rem;
    }
    /* Each song becomes a small block */
    .songs,
    .songs tbody,
    .songs td {
      display: block;
    }
    .songs thead {
      display: none;
    }
    .songs tr {
      display: grid;
      grid-template-columns: 2.25rem minmax(0, 1fr) auto;
      align-items: center;
      padding: 0.5rem 0.25rem;
      border-bottom: 1px solid var(--line);
    }
    .songs td {
      height: auto;
      padding: 0.1rem 0.25rem;
      border: 0;
      text-align: left;
    }
    .songs .index {
      grid-area: 1 / 1;
    }
    .songs .title {
      grid-area: 1 / 2;
    }
    .songs .time {
      grid-area: 2 / 1;
      font-size: 0.65rem;
    }
    .songs .quality {
      grid-area: 2 / 2;
      font-size: 0.85rem;
    }
    .songs .state {
      grid-area: 1 / 3 / 3 / 4;
    }
    .songs .actions {
      grid-area: 3 / 2 / 4 / 4;
    }
    .songs .actions:empty {
      display: none;
    }
    .actions button {
      min-height: 2.75rem;
    }
    .songs .find td {
      grid-column: 1 / -1;
    }
    .play {
      min-width: 2.75rem;
    }
  }
</style>
