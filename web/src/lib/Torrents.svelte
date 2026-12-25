<!-- The torrents that a search for an album finds, to pick one by hand. -->
<script lang="ts">
  import { call, get, type TorrentOffer } from "./api.ts";
  import { count, megabytes } from "./format.ts";

  interface Props {
    album: number;
    /** Songs now wait for the torrent. */
    picked: () => void;
    close: () => void;
  }
  let { album, picked, close }: Props = $props();

  let offers = $state.raw<TorrentOffer[]>();
  let error = $state("");
  let done = $state("");
  let busy = $state(false);
  let showRefused = $state(false);

  async function search() {
    offers = undefined;
    error = "";
    done = "";
    try {
      offers = (await get<{ offers: TorrentOffer[] }>(`albums/${album}/torrents`)).offers;
    } catch (reason) {
      error = (reason as Error).message;
    }
  }

  async function pick(offer: TorrentOffer) {
    busy = true;
    error = "";
    try {
      const answer = await call<{ songs: number; busy: number }>(
        "POST",
        `albums/${album}/torrents`,
        { offer: offer.id },
      );
      const left =
        answer.busy > 0 ? ` ${count(answer.busy, "song")} already on the way, and left alone.` : "";
      done =
        answer.songs > 0
          ? `Getting ${count(answer.songs, "song")} from “${offer.title}”.${left}`
          : `There is nothing to get.${left}`;
      picked();
    } catch (reason) {
      error = (reason as Error).message;
    }
    busy = false;
  }

  $effect(() => void search());

  const good = $derived(offers?.filter((offer) => !offer.refusal).length ?? 0);
  const refused = $derived((offers?.length ?? 0) - good);
  const shown = $derived(showRefused ? offers : offers?.slice(0, good));
</script>

<section aria-label="Torrents">
  <h2>Torrents</h2>
  {#if error}<p role="alert">{error}</p>{/if}
  {#if done}
    <p role="status">{done} <a href="#/downloads">Show downloads</a></p>
  {:else if offers}
    <p role="status">
      {offers.length === 0
        ? "No torrent was found."
        : good === 0
          ? "None of the torrents that were found fits."
          : "Pick one. It is used for the missing songs, and each file is still checked."}
    </p>
    {#if shown && shown.length > 0}
      <div class="scroll">
        <table class="torrents">
          <thead>
            <tr>
              <th>Title</th>
              <th>Format</th>
              <th class="number">Size</th>
              <th class="number">Seeders</th>
              <th></th>
            </tr>
          </thead>
          <tbody>
            {#each shown as offer (offer.id)}
              <tr>
                <td class="path">
                  {offer.title}
                  <span class="quiet">from {offer.indexer}</span>
                  {#if offer.refusal}<br /><span class="quiet">{offer.refusal}</span>{/if}
                </td>
                <td>{offer.quality ?? "Format not stated"}</td>
                <td class="number size">{megabytes(offer.size)}</td>
                <td class="number seeders">{offer.seeders ?? "?"}</td>
                <td>
                  <button type="button" disabled={busy} onclick={() => pick(offer)}>
                    {offer.refusal ? "Get anyway" : "Get"}
                  </button>
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}
  {:else if !error}
    <p role="status">Searching…</p>
  {/if}
  <p class="actions">
    {#if refused > 0 && !done}
      <button type="button" onclick={() => (showRefused = !showRefused)}>
        {showRefused ? "Hide" : "Show"} the {refused} that {refused === 1 ? "does" : "do"} not fit
      </button>
    {/if}
    {#if error && !done}
      <button type="button" onclick={search}>Search again</button>
    {/if}
    <button type="button" onclick={close}>Close</button>
  </p>
</section>

<style>
  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
  }
  @media (max-width: 47.5rem) {
    /* Each torrent becomes a small block, with its button in view */
    .torrents,
    .torrents tbody,
    .torrents td {
      display: block;
    }
    .torrents thead {
      display: none;
    }
    .torrents tr {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      gap: 0 1rem;
      padding: 0.5rem 0.25rem;
      border-bottom: 1px solid var(--line);
    }
    .torrents td {
      height: auto;
      padding: 0.15rem 0.25rem;
      border: 0;
    }
    .torrents td.path {
      flex-basis: 100%;
    }
    .torrents .seeders::after {
      content: " seeders";
    }
    .torrents td:last-child {
      margin-left: auto;
    }
  }
</style>
