<!-- An artist, with everything they released and how much of it is here. -->
<script lang="ts">
  import { addArtist, get, send, type ArtistDetail, type Card } from "../lib/api.ts";
  import Cover from "../lib/Cover.svelte";
  import { ago, count, number, year } from "../lib/format.ts";
  import Match from "../lib/Match.svelte";

  let { id, version }: { id: number; version: number } = $props();

  let artist = $state.raw<ArtistDetail>();
  let error = $state("");
  let show = $state<"all" | "missing" | "here">("all");
  let withOthers = $state(false);
  let wholeText = $state(false);
  let imageFailed = $state(false);
  let timer: ReturnType<typeof setTimeout>;
  let isGone = false;

  async function load() {
    clearTimeout(timer);
    try {
      artist = await get<ArtistDetail>(`artists/${id}`);
      error = "";
    } catch (reason) {
      error = (reason as Error).message;
    }
    clearTimeout(timer);
    if (artist?.reading && !isGone) timer = setTimeout(load, 1_500);
  }

  async function act(method: "POST" | "PUT", path: string, body?: unknown) {
    try {
      await send(method, `artists/${id}/${path}`, body);
      await load();
    } catch (reason) {
      error = (reason as Error).message;
    }
  }

  async function openSimilar(one: ArtistDetail["similar"][number]) {
    try {
      location.hash = `#/artist/${one.id ?? (await addArtist(one))}`;
    } catch (reason) {
      error = (reason as Error).message;
    }
  }

  $effect(() => {
    void version;
    void load();
  });
  $effect(() => {
    // Reads the releases if the list is old.
    void act("POST", "releases");
    return () => {
      isGone = true;
      clearTimeout(timer);
    };
  });

  const isOther = (card: Card) => card.also.length > 0 || card.kind === "compilation";
  const isComplete = (card: Card) => card.songs !== null && card.owned >= card.songs;
  /** Every song is here, though some are on another album. */
  const isCovered = (card: Card) =>
    card.songs !== null && card.owned + card.elsewhere >= card.songs;
  const share = (card: Card) =>
    card.owned === 0 ? 0 : card.songs ? Math.min(1, card.owned / card.songs) : 1;

  /** Nearly everything is from here, so only the rest says who lists it. */
  const base = $derived(artist?.sources.find((source) => source.is_base)?.name);
  const others = $derived(artist?.albums.filter(isOther).length ?? 0);
  const shown = $derived(
    (artist?.albums ?? []).filter(
      (card) =>
        // What is in the folder is never hidden with the rest.
        (withOthers || !isOther(card) || card.owned > 0) &&
        (show === "all" || (show === "here" ? card.owned > 0 : !isCovered(card))),
    ),
  );
  const groups = $derived(
    [
      { title: "Albums", cards: shown.filter((c) => c.kind === "album" && !isOther(c)) },
      { title: "EPs", cards: shown.filter((c) => c.kind === "ep" && !isOther(c)) },
      { title: "Singles", cards: shown.filter((c) => c.kind === "single" && !isOther(c)) },
      { title: "Live, compilations and remixes", cards: shown.filter(isOther) },
    ].filter((group) => group.cards.length > 0),
  );

  function songs(card: Card) {
    if (card.songs === null) return card.owned > 0 ? `${count(card.owned, "song")} here` : "";
    if (isComplete(card)) return "Complete";
    if (isCovered(card) && card.owned === 0) return "Owned on other albums";
    if (card.owned > 0) return `${number(card.owned)} of ${count(card.songs, "song")}`;
    return `Missing, ${count(card.songs, "song")}`;
  }
</script>

{#if artist}
  <div class="top">
    {#if artist.image_url && !imageFailed}
      <img
        src={artist.image_url}
        alt=""
        referrerpolicy="no-referrer"
        onerror={() => (imageFailed = true)}
      />
    {/if}
    <div>
      <h1>{artist.name}</h1>
      {#if artist.genres.length > 0}
        <ul class="genres">
          {#each artist.genres as genre (genre)}<li>{genre}</li>{/each}
        </ul>
      {/if}
      <p>
        <button
          type="button"
          class="follow"
          aria-pressed={artist.followed}
          onclick={() => act("PUT", "followed", { followed: !artist?.followed })}
        >
          {artist.followed ? "Following" : "Follow"}
        </button>
        <button
          type="button"
          disabled={artist.reading}
          onclick={() => act("POST", "releases?even_if_fresh=true")}
        >
          Check for releases
        </button>
      </p>
      <p class="status" role="status">
        {#if artist.reading}
          Reading what this artist released…
        {:else if artist.checked_at}
          Releases checked {ago(artist.checked_at)}.
        {:else}
          Releases have not been read yet.
        {/if}
        {#if artist.followed}New releases are looked for every day.{/if}
      </p>
      {#if artist.error}
        <p class="status">Not everything could be read. {artist.error}.</p>
      {/if}
    </div>
  </div>

  {#if artist.about}
    <div class={["about", wholeText && "open"]}>
      <p id="about">{artist.about.text}</p>
      <button
        type="button"
        aria-expanded={wholeText}
        aria-controls="about"
        onclick={() => (wholeText = !wholeText)}
      >
        {wholeText ? "Show less" : "Show more"}
      </button>
      <span class="quiet">
        From <a href={artist.about.url} target="_blank" rel="noreferrer">{artist.about.source}</a>
      </span>
    </div>
  {/if}

  <div class="filters">
    <label>
      Show
      <select bind:value={show}>
        <option value="all">everything</option>
        <option value="missing">what misses songs</option>
        <option value="here">what is here</option>
      </select>
    </label>
    {#if others > 0}
      <label>
        <input type="checkbox" bind:checked={withOthers} />
        Live, compilations and remixes ({number(others)})
      </label>
    {/if}
  </div>

  {#each groups as group (group.title)}
    <h2>{group.title} <span class="quiet">{number(group.cards.length)}</span></h2>
    <ul class="cards">
      {#each group.cards as card (card.id)}
        <li>
          <a href="#/album/{card.id}">
            <Cover url={card.cover_url} title={card.title} share={share(card)} />
            <span class="title">{card.title}</span>
          </a>
          <p class={["meta", isComplete(card) && "complete"]}>
            {[year(card.release_date), songs(card)].filter(Boolean).join(", ")}
          </p>
          {#if card.elsewhere > 0 && !(isCovered(card) && card.owned === 0)}
            <p class="quiet">{count(card.elsewhere, "song")} on other albums</p>
          {/if}
          {#if card.edition}<p class="quiet">Counted for “{card.edition}”</p>{/if}
          {#if card.source !== base}
            <p class="quiet">
              {card.source ? `Listed by ${card.source}` : "Only in your folder"}
            </p>
          {/if}
        </li>
      {/each}
    </ul>
  {:else}
    <p class="quiet">
      {artist.albums.length > 0 ? "Nothing matches this filter." : "No releases are known yet."}
    </p>
  {/each}

  {#if artist.similar.length > 0}
    <h2>Similar artists</h2>
    <ul class="similar">
      {#each artist.similar as one (one.mbid ?? one.name)}
        <li><button type="button" onclick={() => openSimilar(one)}>{one.name}</button></li>
      {/each}
    </ul>
  {/if}

  {#if artist.sources.length > 0}
    <details>
      <summary>Wrong artist or missing albums?</summary>
      <p>
        These services say what the artist released. If one of them shows somebody else, pick the
        right artist.
      </p>
      <ul class="sources">
        {#each artist.sources as source (source.id)}
          <Match {artist} {source} changed={load} />
        {/each}
      </ul>
    </details>
  {/if}
{/if}
{#if error}<p role="alert">{error}</p>{/if}

<style>
  .top {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 1.5rem;
    margin-top: 0.5rem;
    padding: 1.5rem;
    background: var(--surface);
    border: 1px solid var(--line);
    border-radius: var(--radius);
  }
  .top img {
    width: 11rem;
    height: 11rem;
    object-fit: cover;
    border-radius: var(--radius);
  }
  .top > div {
    flex: 1 1 18rem;
  }
  .top p {
    margin: 0.5rem 0 0;
  }
  h1 {
    font-size: 2.4rem;
    line-height: 1.1;
    margin: 0;
  }
  h2 {
    font-size: 1.1rem;
    margin: 2.25rem 0 0.9rem;
  }
  h2 span {
    font-weight: 400;
    margin-left: 0.35rem;
  }
  .genres {
    display: flex;
    flex-wrap: wrap;
    gap: 0.4rem;
    list-style: none;
    margin: 0.75rem 0 0;
    padding: 0;
  }
  .genres li {
    padding: 0.05rem 0.6rem;
    font-size: 0.8rem;
    color: var(--quiet);
    background: var(--raised);
    border-radius: var(--radius);
  }
  .follow {
    color: var(--on-accent);
    background: var(--accent-fill);
    border-color: var(--accent-fill);
  }
  .follow:hover:not(:disabled) {
    background: var(--accent-fill-hover);
  }
  .follow[aria-pressed="true"] {
    color: var(--accent-text);
    background: transparent;
  }
  .about {
    max-width: 44rem;
    margin-top: 1.25rem;
  }
  .about p {
    white-space: pre-line;
    margin: 0 0 0.5rem;
  }
  .about:not(.open) p {
    display: -webkit-box;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 3;
    line-clamp: 3;
    overflow: hidden;
  }
  .about button {
    margin-right: 0.5rem;
    font-size: 0.85rem;
  }
  .similar {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
    list-style: none;
    padding: 0;
  }
  .filters {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.5rem 1.5rem;
    margin-top: 1.5rem;
    padding-top: 1.25rem;
    border-top: 1px solid var(--line);
  }
  .cards {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(10rem, 1fr));
    gap: 1.5rem 1.1rem;
    list-style: none;
    padding: 0;
  }
  .cards li {
    content-visibility: auto;
    contain-intrinsic-size: auto 17rem;
    font-size: 0.85rem;
    /* content-visibility clips at the edge, so leave room for the focus ring */
    padding: 4px;
    margin: -4px;
  }
  .cards a {
    color: inherit;
    text-decoration: none;
  }
  .cards a:hover .title {
    color: var(--accent-text);
  }
  .title {
    display: block;
    margin-top: 0.6rem;
    font-size: 0.95rem;
    font-weight: 600;
    line-height: 1.3;
    overflow-wrap: anywhere;
  }
  .cards p {
    margin: 0.1rem 0 0;
  }
  .meta {
    color: var(--quiet);
  }
  .meta.complete {
    color: var(--ok);
  }
  details {
    margin-top: 2.5rem;
  }
  summary {
    cursor: pointer;
    color: var(--quiet);
  }
  .sources {
    list-style: none;
    padding: 0;
  }
</style>
