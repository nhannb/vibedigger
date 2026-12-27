<!-- An artist, with everything they released and how much of it is here. -->
<script lang="ts">
  import { thumbnail } from "../lib/thumbnail.ts";
  import { addArtist, get, send, type ArtistDetail, type Card } from "../lib/api.ts";
  import Cover from "../lib/Cover.svelte";
  import { ago, count, number, year } from "../lib/format.ts";
  import Icon from "../lib/Icon.svelte";
  import Match from "../lib/Match.svelte";
  import { trail } from "../lib/trail.svelte.ts";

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
    if (artist)
      trail.items = [{ text: "Artists", href: "#/library/artists" }, { text: artist.name }];
  });
  $effect(() => {
    // Reads the releases if the list is old.
    void act("POST", "releases");
    return () => {
      isGone = true;
      clearTimeout(timer);
      trail.items = [];
    };
  });

  const image = $derived(artist?.image_url && !imageFailed ? artist.image_url : null);
  const isOther = (card: Card) => card.also.length > 0 || card.kind === "compilation";
  const isComplete = (card: Card) => card.songs !== null && card.owned >= card.songs;
  /** Every song is here, though some are on another album. */
  const isCovered = (card: Card) =>
    card.songs !== null && card.owned + card.elsewhere >= card.songs;
  const part = (card: Card, songs: number) =>
    card.songs ? Math.min(1, songs / card.songs) : songs > 0 ? 1 : 0;
  const filters = { all: "All", missing: "Missing songs", here: "In library" } as const;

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
    if (card.elsewhere > 0) {
      if (card.owned === 0 && isCovered(card)) return "All on other albums";
      const rest = card.songs - card.owned - card.elsewhere;
      const here = `${number(card.owned)} here, ${number(card.elsewhere)} elsewhere`;
      return rest > 0 ? `${here}, ${number(rest)} missing` : here;
    }
    if (card.owned > 0) return `${number(card.owned)} of ${count(card.songs, "song")}`;
    return `${number(card.songs)} missing`;
  }
</script>

{#if artist}
  <div class="hero">
    {#if image}
      <img
        src={thumbnail(image)}
        alt=""
        referrerpolicy="no-referrer"
        onerror={() => (imageFailed = true)}
      />
    {/if}
    <div>
      <p class="kicker">
        Artist{artist.genres.length > 0 ? ` / ${artist.genres.join(" · ")}` : ""}
      </p>
      <h1>{artist.name}</h1>
      <p class="facts" role="status">
        {#if artist.albums.length > 0}{count(artist.albums.length, "release")} ·{/if}
        {#if artist.reading}
          Reading what this artist released…
        {:else if artist.checked_at}
          Releases checked {ago(artist.checked_at)}.
        {:else}
          Releases have not been read yet.
        {/if}
        {#if artist.followed}New releases are looked for every day.{/if}
      </p>
      <p class="buttons">
        <button
          type="button"
          class="follow"
          aria-pressed={artist.followed}
          onclick={() => act("PUT", "followed", { followed: !artist?.followed })}
        >
          {#if artist.followed}<Icon name="check" />{/if}
          {artist.followed ? "Following" : "Follow"}
        </button>
        <button
          type="button"
          disabled={artist.reading}
          onclick={() => act("POST", "releases?even_if_fresh=true")}
        >
          <Icon name="scan" />
          Check for releases
        </button>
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
    <div class="tabs" role="group" aria-label="Show">
      {#each Object.entries(filters) as [value, text] (value)}
        <button
          type="button"
          aria-pressed={show === value}
          onclick={() => (show = value as typeof show)}
        >
          {text}
        </button>
      {/each}
    </div>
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
            <Cover
              url={card.cover_url ?? `/api/albums/${card.id}/cover`}
              title={card.title}
              share={part(card, card.owned)}
            />
            <span class="title">{card.title}</span>
          </a>
          <p class={["meta", isComplete(card) && "complete", !isCovered(card) && "gap"]}>
            <span class="year">{year(card.release_date)}</span>
            <span>{isComplete(card) ? "✓ " : ""}{songs(card)}</span>
          </p>
          {#if card.songs !== null}
            <!-- The line above says the same in words. -->
            <div class={["bar", isCovered(card) && "complete"]} aria-hidden="true">
              <span style:width="{part(card, card.owned) * 100}%"></span>
              <span class="elsewhere" style:width="{part(card, card.elsewhere) * 100}%"></span>
            </div>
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
  .hero {
    position: relative;
    display: flex;
    min-height: 16rem;
    overflow: hidden;
    background: var(--raised);
    border-radius: var(--radius);
  }
  .hero img {
    position: absolute;
    top: 0;
    right: 0;
    width: 55%;
    height: 100%;
    object-fit: cover;
    object-position: 50% 30%;
    mask-image: linear-gradient(to right, transparent, #000 60%);
  }
  .hero > div {
    position: relative;
    align-self: center;
    box-sizing: border-box;
    max-width: 62%;
    padding: 2rem 2.4rem;
  }
  .hero h1 {
    margin: 0.5rem 0;
  }
  .hero p {
    margin: 0.5rem 0 0;
  }
  .facts {
    color: var(--quiet);
  }
  .hero .buttons {
    display: flex;
    flex-wrap: wrap;
    gap: 0.75rem;
    margin-top: 1.5rem;
  }
  h2 {
    margin: 2.25rem 0 1rem;
  }
  .follow,
  .follow:hover:not(:disabled) {
    color: var(--on-accent);
    background: var(--accent-fill);
    border-color: var(--accent-fill);
  }
  .follow[aria-pressed="true"] {
    color: var(--paper);
    background: var(--text);
    border-color: var(--text);
  }
  .about {
    max-width: 44rem;
    margin-top: 1.5rem;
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
    justify-content: space-between;
    gap: 0.5rem 1.5rem;
    margin-top: 1.75rem;
  }
  .filters .tabs {
    margin: 0;
  }
  .meta {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    gap: 0 0.5rem;
    color: var(--quiet);
  }
  .meta > span:last-child {
    margin-left: auto;
  }
  .year {
    font-family: var(--mono);
    color: var(--quiet);
  }
  .meta.gap {
    color: var(--gap);
  }
  .meta.complete {
    color: var(--ok);
  }
  .bar {
    display: flex;
    height: 0.25rem;
    margin-top: 0.5rem;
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
  @media (max-width: 47.5rem) {
    .hero {
      flex-direction: column;
    }
    .hero img {
      position: static;
      order: 2;
      width: 100%;
      height: 12rem;
      mask-image: linear-gradient(transparent, #000 45%);
    }
    .hero > div {
      align-self: stretch;
      max-width: none;
      padding: 1.25rem 1rem 0.75rem;
    }
  }
</style>
