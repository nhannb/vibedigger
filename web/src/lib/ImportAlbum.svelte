<!-- One album in the import folder: what it is, and what an import would do. -->
<script lang="ts">
  import {
    call,
    get,
    send,
    type Found,
    type FoundAlbum,
    type ImportDetail,
    type ImportFile,
    type ImportStep,
  } from "./api.ts";
  import Cover from "./Cover.svelte";
  import { count, fileName, kind, length, sound, year } from "./format.ts";
  import { isRunning } from "./progress.ts";
  import SameName from "./SameName.svelte";

  type Album = Omit<FoundAlbum, "known">;
  let { id }: { id: number } = $props();

  let album = $state.raw<ImportDetail>();
  let error = $state("");
  let isBusy = $state(false);
  /** What the user ticked or unticked, against what is ticked at first. */
  let ticks = $state<Record<number, boolean>>({});
  let choosesArtist = $state(false);
  let text = $state("");
  let found = $state.raw<Found>();
  let timer: ReturnType<typeof setTimeout>;
  let isGone = false;

  async function load() {
    clearTimeout(timer);
    try {
      album = await get<ImportDetail>(`imports/${id}`);
      error = "";
    } catch (reason) {
      // After the last file was imported there is nothing left to show.
      if (album) location.hash = "#/import";
      else error = (reason as Error).message;
      return;
    }
    clearTimeout(timer);
    const isWorking = album.files_in_folder.some(isActive) || album.looking;
    if (isWorking && !isGone) timer = setTimeout(() => void load(), 1_500);
  }
  $effect(() => {
    void load();
    return () => {
      isGone = true;
      clearTimeout(timer);
    };
  });

  async function act(action: () => Promise<unknown>) {
    let problem = "";
    isBusy = true;
    try {
      await action();
    } catch (reason) {
      problem = (reason as Error).message;
    }
    await load();
    isBusy = false;
    if (problem) error = problem;
  }

  const isActive = (file: ImportFile) => file.state !== null && isRunning({ state: file.state });
  const steps = $derived(new Map(album?.plan?.files.map((step) => [step.file, step])));
  const rows = $derived(
    (album?.files_in_folder ?? []).map((file) => ({ file, step: steps.get(file.id) })),
  );
  const release = $derived(album?.release ?? null);
  const namesakes = $derived([
    ...(album?.plan?.artist ? [album.plan.artist] : []),
    ...(album?.plan?.namesakes ?? []),
  ]);
  /** What replaces a file, or may be a second copy, is up to the user. */
  const isTicked = (file: ImportFile, step: ImportStep | undefined) =>
    step !== undefined &&
    !isActive(file) &&
    (ticks[file.id] ?? (!step.existing && !step.elsewhere && file.state !== "quarantined"));
  const chosen = $derived(
    rows.flatMap(({ file, step }) => (step && isTicked(file, step) ? [step] : [])),
  );
  const replacing = $derived(chosen.filter((step) => step.existing).length);

  const choose = (one: Album) =>
    act(async () => {
      await send("PUT", `imports/${id}/release`, {
        source: one.release.source,
        id: one.release.id,
      });
      [ticks, found, text] = [{}, undefined, ""];
    });
  const setSong = (file: ImportFile, song: string) =>
    act(async () => {
      await send("PUT", `imports/${id}/files/${file.id}`, { song: song ? Number(song) : null });
      delete ticks[file.id];
    });
  const setArtist = (artist: number | null) =>
    act(async () => {
      await send("PUT", `imports/${id}/artist`, { id: artist });
      [ticks, choosesArtist] = [{}, false];
    });
  const start = () =>
    act(async () => {
      const files = chosen.map((step) => ({
        file: step.file,
        song: step.song,
        replaces: step.existing?.id ?? null,
      }));
      const { source, id: release_id } = release!.release;
      await call("POST", `imports/${id}/start`, { source, id: release_id, files });
      ticks = {};
    });

  async function search(event: SubmitEvent, source?: string) {
    event.preventDefault();
    await searchAt(source);
  }
  async function searchAt(source?: string) {
    if (!text.trim()) return;
    isBusy = true;
    try {
      found = await get<Found>(
        `search?${new URLSearchParams({ text, ...(source && { source }) })}`,
      );
      error = "";
    } catch (reason) {
      error = (reason as Error).message;
    }
    isBusy = false;
  }

  const about = (one: Album) =>
    [
      one.artist,
      kind(one.release),
      year(one.release.date),
      one.release.tracks ? count(one.release.tracks, "song") : "",
      `from ${album?.services.find(({ id }) => id === one.release.source)?.name}`,
    ]
      .filter(Boolean)
      .join(", ");
  const hasDiscs = $derived(album?.songs.some((song) => song.disc > 1) ?? false);
  const songName = (song: ImportDetail["songs"][number]) =>
    `${hasDiscs ? `${song.disc}-` : ""}${song.number}. ${song.title} ${length(song.duration_ms)}`;
</script>

{#snippet choices(albums: Album[])}
  <ul class="choices">
    {#each albums as one (`${one.release.source} ${one.release.id}`)}
      <li>
        <button type="button" disabled={isBusy} onclick={() => choose(one)}>
          {one.release.title}
        </button>
        <span class="quiet">{about(one)}</span>
      </li>
    {/each}
  </ul>
{/snippet}

<p><a href="#/import">All albums in the folder</a></p>
{#if album}
  <div class="top">
    {#if release}
      <div class="cover">
        <Cover url={release.release.cover_url} title={release.release.title} share={0} />
      </div>
    {/if}
    <div class="what">
      <p class="quiet">
        In the folder: {album.title}{album.artist ? ` by ${album.artist}` : ""}, {count(
          album.files,
          "file",
        )}
      </p>
      <h1>{release ? release.release.title : "Which album is this?"}</h1>
      {#if release}
        <p>{about(release)}</p>
      {:else if album.error}
        <p>Did not answer: {album.error}. Search below, or look again later.</p>
      {:else if album.looked}
        <p>No service has an album that fits these files. Search for it below.</p>
      {:else}
        <p role="status">Asking the services which album it is…</p>
      {/if}
      {#if album.plan && !album.plan.is_undecided}
        <p class="quiet">
          {#if album.plan.artist}
            It goes to <a href="#/artist/{album.plan.artist.id}">{album.plan.artist.name}</a>, who
            is in your library.
          {:else}
            {release?.artist} is new in your library.
          {/if}
          {#if namesakes.length > 0 && !album.plan.artist?.is_matched}
            <button type="button" onclick={() => (choosesArtist = true)}>Another artist</button>
          {/if}
        </p>
      {/if}
    </div>
  </div>

  {#if album.plan && (album.plan.is_undecided || choosesArtist)}
    <SameName
      name={release?.artist ?? ""}
      artists={namesakes}
      choose={(artist) => setArtist(artist)}
      cancel={album.plan.is_undecided ? undefined : () => (choosesArtist = false)}
    />
  {/if}

  <details open={!release && album.looked}>
    <summary>{release ? "Not this album?" : "Find the album"}</summary>
    {#if album.others.length > 0}{@render choices(album.others)}{/if}
    <form onsubmit={(event) => search(event)}>
      <input type="search" aria-label="Artist and album" bind:value={text} />
      <button type="submit" disabled={isBusy || !text.trim()}>Search</button>
    </form>
    {#if found}
      <p class="quiet" role="status">
        {found.albums.length > 0 ? `Found at ${found.source?.name}.` : "No album was found."}
        {#if found.trouble.length > 0}Did not answer: {found.trouble.join("; ")}.{/if}
        {#each found.others as other (other.id)}
          <button type="button" disabled={isBusy} onclick={() => searchAt(other.id)}>
            Search {other.name}
          </button>
        {/each}
      </p>
      {@render choices(found.albums)}
    {/if}
  </details>

  {#if error}<p role="alert">{error}</p>{/if}

  <div class="scroll">
    <table>
      <thead>
        <tr>
          {#if release}<th class="tick"></th>{/if}
          <th>File</th>
          {#if release}<th>Song</th><th>What happens</th>{/if}
        </tr>
      </thead>
      <tbody>
        {#each rows as { file, step } (file.id)}
          <tr>
            {#if release}
              <td class="tick">
                <input
                  type="checkbox"
                  aria-label="Import {fileName(file.path)}"
                  disabled={!step || isActive(file) || isBusy}
                  checked={isTicked(file, step)}
                  onchange={(event) => (ticks[file.id] = event.currentTarget.checked)}
                />
              </td>
            {/if}
            <td class="path">
              {fileName(file.path)}<br />
              <span class="quiet">
                {file.format ? sound(file) : ""}
                {length(file.duration_ms)}
              </span>
              {#if file.read_error}<span role="note">
                  It cannot be read: {file.read_error}
                </span>{/if}
            </td>
            {#if release}
              <td>
                <select
                  aria-label="Song of {fileName(file.path)}"
                  disabled={isBusy || isActive(file) || file.read_error !== null}
                  value={file.song === null ? "" : String(file.song)}
                  onchange={(event) => setSong(file, event.currentTarget.value)}
                >
                  <option value="">Leave it out</option>
                  {#each album.songs as song, at (at)}
                    <option value={String(at)}>{songName(song)}</option>
                  {/each}
                </select>
              </td>
              <td class="path">
                {#if isActive(file)}
                  <span role="status">
                    {file.state === "queued"
                      ? "Waiting for its check"
                      : file.state === "checking"
                        ? "Checking the file"
                        : "Moving it into the library"}
                  </span>
                {:else if step}
                  {step.path}
                  {#if step.existing}
                    <br /><strong>
                      {isTicked(file, step) ? "Replaces" : "Tick it to replace"} the file you have:
                      {step.existing.format ? sound(step.existing) : step.existing.path}
                    </strong>
                  {:else if step.elsewhere}
                    <br /><span class="quiet">
                      You {step.elsewhere.unsure ? "may have" : "have"} it on
                      <a href="#/album/{step.elsewhere.album_id}">{step.elsewhere.album}</a>.
                    </span>
                  {/if}
                {:else}
                  <span class="quiet">Stays in the folder</span>
                {/if}
                {#if file.state === "quarantined"}
                  <br /><span role="note">
                    Did not pass its check: {file.error}. It is in the
                    <a href="#/downloads/quarantine">quarantine</a>, and the original is still here.
                  </span>
                {:else if file.state === "failed"}
                  <br /><span role="note">Not imported: {file.error}.</span>
                {/if}
              </td>
            {/if}
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
  {#if release && !album.plan?.is_undecided}
    <p class="start">
      <button type="button" class="go" disabled={isBusy || chosen.length === 0} onclick={start}>
        Import {count(chosen.length, "file")}{replacing > 0 ? `, replacing ${replacing}` : ""}
      </button>
      <span class="quiet">
        Each file is checked first.
        {#if replacing > 0}Replaced files go to the recycle bin for 30 days.{/if}
      </span>
    </p>
  {/if}
{:else if error}
  <p role="alert">{error}</p>
{:else}
  <p role="status">Asking the app…</p>
{/if}

<style>
  .cover {
    width: 9rem;
  }
  .what {
    flex: 1 1 18rem;
  }
  .what p {
    margin: 0.4rem 0 0;
  }
  .what p button {
    margin-left: 0.5rem;
    font-size: 0.85rem;
  }
  h1 {
    margin: 0.25rem 0 0;
  }
  details {
    margin: 1.25rem 0;
  }
  summary {
    cursor: pointer;
  }
  .choices {
    display: grid;
    gap: 0.5rem;
    list-style: none;
    margin: 1rem 0;
    padding: 0;
  }
  .choices .quiet {
    margin-left: 0.4rem;
    font-size: 0.9rem;
  }
  form {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
    margin-top: 1rem;
  }
  form input[type="search"] {
    margin: 0;
  }
  .tick {
    min-width: 0;
    width: 1rem;
  }
  select {
    width: 100%;
    min-width: 11rem;
    max-width: 18rem;
  }
  .start {
    margin-top: 1.25rem;
  }
  .go {
    margin-right: 0.75rem;
    color: var(--on-accent);
    background: var(--accent-fill);
    border-color: var(--accent-fill);
  }
  .go:hover:not(:disabled) {
    background: var(--accent-fill-hover);
  }
</style>
