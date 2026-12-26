<!-- A cover that is grey where songs are missing. Colour rises with each song. -->
<script lang="ts">
  import { thumbnail } from "./thumbnail.ts";

  interface Props {
    url: string | null;
    title: string;
    /** From 0 to 1. Without it the cover says nothing about what is here. */
    share?: number;
  }
  let { url, title, share }: Props = $props();

  let failed = $state<string>();
  const src = $derived(url ? thumbnail(url) : null);
</script>

<span class={["cover", share === undefined && "plain"]} style:--share={share ?? 0}>
  {#if src && url !== failed}
    <img
      class={share === undefined || share === 1 ? undefined : "grey"}
      {src}
      alt=""
      decoding="async"
      loading="lazy"
      referrerpolicy="no-referrer"
      onerror={() => (failed = url ?? undefined)}
    />
    {#if share && share < 1}
      <img
        class="owned"
        {src}
        alt=""
        decoding="async"
        loading="lazy"
        referrerpolicy="no-referrer"
      />
    {/if}
  {:else}
    <span class="blank" aria-hidden="true">{title}</span>
  {/if}
</span>

<style>
  .cover {
    display: block;
    position: relative;
    aspect-ratio: 1;
    overflow: hidden;
    background: var(--raised);
    border: 1px solid var(--line);
    border-radius: var(--radius);
  }
  img {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
  .grey {
    filter: grayscale(1) contrast(0.7);
    opacity: 0.55;
  }
  .owned {
    clip-path: inset(calc(100% * (1 - var(--share))) 0 0 0);
  }
  /* A typeset sleeve in place of missing art */
  .plain .blank {
    display: flex;
    align-items: flex-end;
    background: var(--raised);
    color: var(--text);
  }
  .blank {
    position: absolute;
    inset: 0;
    padding: 0.75rem;
    overflow: hidden;
    overflow-wrap: anywhere;
    font-size: 1.1rem;
    line-height: 1.2;
    letter-spacing: -0.03em;
    font-weight: 700;
    color: var(--quiet);
    background: linear-gradient(
      to top,
      color-mix(in srgb, var(--accent) 35%, var(--line)) calc(100% * var(--share)),
      var(--line) 0
    );
  }
</style>
