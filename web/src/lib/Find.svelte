<!-- Finding one song: the search, the files to pick from, and the transfer. -->
<script lang="ts">
  import { call, get, send, type DownloadDetail, type Offer } from "./api.ts";
  import { fileName, length, megabytes, sound } from "./format.ts";
  import { isRunning, progress } from "./progress.ts";

  interface Props {
    track: number;
    title: string;
    /** The library file to put another copy in place of. */
    file?: number;
    /** The song has arrived. */
    arrived: () => void;
    close: () => void;
  }
  let { track, title, file, arrived, close }: Props = $props();

  let download = $state.raw<DownloadDetail>();
  let error = $state("");
  let showRefused = $state(false);
  let timer: ReturnType<typeof setTimeout>;
  let isGone = false;

  async function follow(id: number) {
    clearTimeout(timer);
    try {
      const answer = await get<DownloadDetail>(`downloads/${id}`);
      if (isGone) return;
      download = answer;
      error = "";
      if (download.state === "done") arrived();
    } catch (reason) {
      error = (reason as Error).message;
    }
    if (!isGone && download && isRunning(download)) {
      timer = setTimeout(() => void follow(id), 1_500);
    }
  }

  async function run(action: () => Promise<unknown>) {
    try {
      await action();
      error = "";
    } catch (reason) {
      error = (reason as Error).message;
    }
  }

  const search = () =>
    run(async () => {
      const path = file === undefined ? `tracks/${track}/search` : `files/${file}/replace`;
      await follow((await call<{ id: number }>("POST", path)).id);
    });
  const pick = (id: number, place: number) =>
    run(async () => {
      await send("POST", `downloads/${id}/pick`, { place });
      await follow(id);
    });
  const cancel = (id: number) =>
    run(async () => {
      await send("DELETE", `downloads/${id}`);
      close();
    });
  const keepLooking = (id: number) =>
    run(async () => {
      if (download?.state === "choosing") await send("DELETE", `downloads/${id}`);
      await send("POST", `tracks/${track}/want`);
      close();
    });

  $effect(() => {
    void search();
    return () => {
      isGone = true;
      clearTimeout(timer);
    };
  });

  const good = $derived(download?.candidates.filter((offer) => !offer.refusal).length ?? 0);
  const refused = $derived((download?.candidates.length ?? 0) - good);
  const shown = $derived(showRefused ? download?.candidates : download?.candidates.slice(0, good));
  const speed = (offer: Offer) =>
    offer.has_free_slot ? `${megabytes(offer.speed)}/s` : `${offer.queue} waiting`;
</script>

<section aria-label="{file === undefined ? 'Find' : 'Replace'} {title}">
  {#if error}<p role="alert">{error}</p>{/if}
  {#if download?.state === "choosing"}
    <p role="status">
      {good === 0 ? "None of the files that were found fits." : `Pick a file for “${title}”.`}
    </p>
    {#if shown && shown.length > 0}
      <div class="scroll">
        <table>
          <thead>
            <tr>
              <th>File</th>
              <th>Quality</th>
              <th class="number">Length</th>
              <th class="number">Size</th>
              <th>Speed</th>
              <th></th>
            </tr>
          </thead>
          <tbody>
            {#each shown as offer, place (`${offer.user}/${offer.path}`)}
              <tr>
                <td class="path" title={offer.path}>
                  {fileName(offer.path)}
                  <span class="quiet">from {offer.user}</span>
                  {#if offer.refusal}<br /><span class="quiet">{offer.refusal}</span>{/if}
                </td>
                <td>{sound(offer.quality)}</td>
                <td class="number">
                  {length(offer.seconds === null ? null : offer.seconds * 1000)}
                </td>
                <td class="number">{megabytes(offer.size)}</td>
                <td>{speed(offer)}</td>
                <td>
                  <button
                    type="button"
                    disabled={offer.is_locked}
                    onclick={() => download && pick(download.id, place)}
                  >
                    {offer.refusal ? "Get anyway" : "Get"}
                  </button>
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}
    <p class="actions">
      {#if refused > 0}
        <button type="button" onclick={() => (showRefused = !showRefused)}>
          {showRefused ? "Hide" : "Show"} the {refused} that do not fit
        </button>
      {/if}
      <!-- A song that you have is not wanted. -->
      {#if file === undefined}
        <button type="button" onclick={() => download && keepLooking(download.id)}>
          Get the best one, and keep looking until there is one
        </button>
      {/if}
      <button type="button" onclick={() => download && cancel(download.id)}>Close</button>
    </p>
  {:else if download}
    <p role="status">
      {progress(download)}{download.error ? `. ${download.error}` : ""}
    </p>
    <p class="actions">
      {#if isRunning(download)}
        <button type="button" onclick={() => download && cancel(download.id)}>Cancel</button>
      {:else}
        {#if download.state !== "done"}
          <button type="button" onclick={search}>Search again</button>
        {/if}
        <button type="button" onclick={close}>Close</button>
      {/if}
    </p>
  {:else if !error}
    <p role="status">Searching…</p>
  {:else}
    <p class="actions"><button type="button" onclick={close}>Close</button></p>
  {/if}
</section>

<style>
  section {
    padding: 0.25rem 0 0.5rem;
    color: var(--text);
  }
  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
    margin-bottom: 0;
  }
</style>
