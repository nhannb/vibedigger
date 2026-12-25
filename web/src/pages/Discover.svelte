<!-- New releases of followed artists, and artists that the user may like. -->
<script lang="ts">
  import { addArtist, get, send, type Discovery, type Suggestion } from "../lib/api.ts";
  import Cover from "../lib/Cover.svelte";
  import { ago, count, number } from "../lib/format.ts";
  import Icon from "../lib/Icon.svelte";
  import Portrait from "../lib/Portrait.svelte";

  let found = $state.raw<Discovery>();
  let error = $state("");
  let timer: ReturnType<typeof setTimeout>;
  let isGone = false;

  async function load() {
    clearTimeout(timer);
    try {
      found = await get<Discovery>("discovery");
      error = "";
    } catch (reason) {
      error = (reason as Error).message;
    }
    if (!isGone && found?.running) timer = setTimeout(() => void load(), 2_000);
  }
  $effect(() => {
    void load();
    return () => {
      isGone = true;
      clearTimeout(timer);
    };
  });

  async function lookAgain() {
    try {
      await send("POST", "discovery/refresh");
    } catch (reason) {
      error = (reason as Error).message;
    }
    if (found) found = { ...found, running: true };
    timer = setTimeout(() => void load(), 1_000);
  }

  async function open(one: Suggestion) {
    try {
      location.hash = `#/artist/${await addArtist(one)}`;
    } catch (reason) {
      error = (reason as Error).message;
    }
  }

  const list = new Intl.ListFormat("en");
  const date = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeZone: "UTC" });
  const because = (one: Suggestion) =>
    one.because.length > 0 ? `Because of ${list.format(one.because.map(([name]) => name))}` : "";
  const portrait = (one: Suggestion) => (one.mbid ? found?.portraits[one.mbid] : undefined);

  const songs = (release: Discovery["releases"][number]) => {
    if (release.songs === null) return `${count(release.tracks, "song")} here`;
    if (release.tracks >= release.songs) return count(release.songs, "song");
    return `${number(release.tracks)} of ${count(release.songs, "song")}`;
  };

  const top = $derived(found?.artists.slice(0, 3) ?? []);
  const rest = $derived(found?.artists.slice(3) ?? []);
  /** Large pictures only when there are pictures to show. */
  const hasPortraits = $derived(top.some((one) => portrait(one)));
  let showsAll = $state(false);

  /** Which "because you listen to" group is shown. */
  let turn = $state(0);
  const shelves = $derived(found?.shelves ?? []);
  const at = $derived(shelves.length > 0 ? turn % shelves.length : 0);
  const shelf = $derived(shelves[at]);
  const beside = (step: number) => (at + step + shelves.length) % shelves.length;
</script>

{#snippet person(one: Suggestion)}
  <button type="button" class="person" onclick={() => open(one)}>
    <Portrait url={portrait(one)} name={one.name} />
    <span>
      <b>{one.name}</b>
      <span class="quiet">{because(one)}</span>
    </span>
  </button>
{/snippet}

<div class="head">
  <h1>Discover</h1>
  {#if found}
    <button type="button" disabled={found.running} onclick={lookAgain}>
      <Icon name="scan" />
      {found.running ? "Looking…" : "Look again"}
    </button>
  {/if}
</div>
{#if error}<p role="alert">{error}</p>{/if}
{#if found}
  <p class="quiet" role="status">
    {#if found.checked_at > 0}
      Based on {found.history} · Updated {ago(found.checked_at)}.
      {#if found.error}The last look had trouble. {found.error}.{/if}
    {:else if found.running}
      Looking for artists…
    {/if}
  </p>

  <section>
    <h2>Artists you may like</h2>
    {#if top.length > 0}
      <p class="quiet">Choose an artist to add their page and see what they released.</p>
      <ul class={["top-three", hasPortraits && "wide"]}>
        {#each top as one (one.name)}
          <li>{@render person(one)}</li>
        {/each}
      </ul>
      {#if rest.length > 0}
        {#if showsAll}
          <ul class="more">
            {#each rest as one (one.name)}
              <li>{@render person(one)}</li>
            {/each}
          </ul>
        {/if}
        <button type="button" aria-expanded={showsAll} onclick={() => (showsAll = !showsAll)}>
          {showsAll ? "Show fewer" : `Show ${number(rest.length)} more`}
        </button>
      {/if}
    {:else}
      <p class="quiet">
        {found.running
          ? "Looking for some…"
          : "There are none yet. They need some music to start from."}
      </p>
    {/if}
  </section>

  {#if shelf}
    <section>
      <div class="head">
        <h2 aria-live="polite">Because you listen to <span class="seed">{shelf.seed}</span></h2>
        {#if shelves.length > 1}
          <div class="arrows">
            <button
              type="button"
              aria-label="Show artists like {shelves[beside(-1)].seed}"
              onclick={() => (turn = beside(-1))}
            >
              ←
            </button>
            <button
              type="button"
              aria-label="Show artists like {shelves[beside(1)].seed}"
              onclick={() => (turn = beside(1))}
            >
              →
            </button>
          </div>
        {/if}
      </div>
      <ul class="discs">
        {#each shelf.artists as one (one.name)}
          <li>
            <button type="button" onclick={() => open(one)}>
              <Portrait url={portrait(one)} name={one.name} />
              <b>{one.name}</b>
            </button>
          </li>
        {/each}
      </ul>
    </section>
  {/if}

  <section>
    <h2>New from artists you follow</h2>
    {#if found.releases.length > 0}
      <ul class="cards library">
        {#each found.releases as release (release.id)}
          <li>
            <a href="#/album/{release.id}">
              <Cover
                url={release.cover_url}
                title={release.title}
                share={release.songs ? Math.min(1, release.tracks / release.songs) : 0}
              />
              <span class="title">{release.title}</span>
            </a>
            <p class="sub"><a href="#/artist/{release.artist_id}">{release.artist}</a></p>
            <p class="data">
              {release.release_date
                ? `${date.format(new Date(release.release_date))} · `
                : ""}{songs(release)}
            </p>
          </li>
        {/each}
      </ul>
    {:else}
      <p class="quiet">
        {found.follows
          ? "Nothing came out in the last three months."
          : "Follow an artist on their page, and what they release shows up here."}
      </p>
    {/if}
  </section>
{:else if !error}
  <p role="status">Asking the app…</p>
{/if}

<style>
  .head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 1rem;
  }
  .head h1 {
    margin-bottom: 0.5rem;
  }
  section {
    padding-bottom: 1.5rem;
    border-bottom: 1px solid var(--line);
  }
  section:last-of-type {
    border-bottom: 0;
  }
  h2 {
    margin: 1.75rem 0 0.75rem;
    overflow-wrap: anywhere;
  }
  .head h2 {
    min-width: 0;
  }
  .seed {
    color: var(--accent-text);
  }
  .arrows {
    display: flex;
    gap: 0.5rem;
  }
  .arrows button {
    min-width: 2.75rem;
    min-height: 2.75rem;
  }
  ul {
    list-style: none;
    padding: 0;
  }
  .top-three,
  .more {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(min(15rem, 100%), 1fr));
    gap: 1rem 1.25rem;
  }
  .top-three.wide {
    grid-template-columns: repeat(3, minmax(0, 1fr));
  }
  .person,
  .discs button {
    width: 100%;
    padding: 0;
    border: 0;
    text-align: left;
    overflow-wrap: anywhere;
  }
  button.person:hover,
  .discs button:hover {
    background: transparent;
  }
  .person:hover b,
  .discs button:hover b {
    text-decoration: underline;
  }
  .person {
    display: grid;
    grid-template-columns: 5rem minmax(0, 1fr);
    justify-content: stretch;
    gap: 0.9rem;
    --round: var(--radius);
  }
  .person b {
    display: block;
    font-size: 1.05rem;
  }
  .person .quiet {
    display: block;
    font-weight: 400;
    font-size: 0.85rem;
  }
  .wide .person {
    grid-template-columns: minmax(0, 1fr);
    align-content: start;
    --shape: 3 / 2;
  }
  .discs {
    display: grid;
    grid-template-columns: repeat(5, minmax(0, 1fr));
    gap: 1.5rem 1.25rem;
  }
  .discs button {
    display: flex;
    flex-direction: column;
    justify-content: flex-start;
    height: 100%;
    text-align: center;
  }
  .discs button > :global(.portrait) {
    width: 100%;
    max-width: 12rem;
  }
  @media (max-width: 47.5rem) {
    .top-three,
    .top-three.wide,
    .more {
      grid-template-columns: minmax(0, 1fr);
    }
    .wide .person {
      grid-template-columns: 5rem minmax(0, 1fr);
      align-content: normal;
      --shape: 1;
    }
    .discs {
      grid-template-columns: repeat(3, minmax(0, 1fr));
      gap: 1rem 0.75rem;
    }
  }
</style>
