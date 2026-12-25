<!-- Asks whether an artist is one of those here with the same name. -->
<script lang="ts">
  import type { SameName } from "./api.ts";
  import { count } from "./format.ts";

  interface Props {
    name: string;
    artists: SameName[];
    /** Called with the artist it is, or with null for somebody else. */
    choose: (id: number | null) => void;
    cancel?: () => void;
  }
  let { name, artists, choose, cancel }: Props = $props();

  let box: HTMLElement;
  $effect(() => box.focus());

  const about = (one: SameName) =>
    [
      one.albums > 0 ? `${count(one.albums, "album")} here` : "nothing here yet",
      one.followed ? "followed" : "",
      one.is_matched ? "so far somebody else at this service" : "",
    ]
      .filter(Boolean)
      .join(", ");
</script>

<section class="ask" tabindex="-1" bind:this={box} aria-label="Which {name}?">
  <p>
    You already have {artists.length === 1 ? "an artist" : `${artists.length} artists`} called {name}.
    Is this the same one?
  </p>
  <ul>
    {#each artists as one (one.id)}
      <li>
        <button type="button" onclick={() => choose(one.id)}>Yes, the same {one.name}</button>
        <span class="quiet">
          <a href="#/artist/{one.id}" target="_blank">Their page</a>: {about(one)}
        </span>
      </li>
    {/each}
    <li><button type="button" onclick={() => choose(null)}>No, somebody else</button></li>
    {#if cancel}<li><button type="button" onclick={cancel}>Cancel</button></li>{/if}
  </ul>
</section>

<style>
  .ask {
    margin: 1rem 0;
    padding: 0.25rem 1.25rem 1rem;
    border: 1px solid var(--accent);
    border-radius: var(--radius);
  }
  ul {
    display: grid;
    gap: 0.6rem;
    list-style: none;
    margin: 0;
    padding: 0;
  }
  li > .quiet {
    margin-left: 0.5rem;
    font-size: 0.9rem;
  }
</style>
