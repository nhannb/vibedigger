<!-- An artist's picture, or their initials on a grooved disc where there is none. -->
<script lang="ts">
  import { thumbnail } from "./thumbnail.ts";

  interface Props {
    url: string | null | undefined;
    name: string;
  }
  let { url, name }: Props = $props();

  let failed = $state<string>();
  /** By character, so that no letter of any script is cut in half. */
  const initials = $derived(
    name
      .split(/\s+/)
      .filter(Boolean)
      .slice(0, 2)
      .map((word) => Array.from(word)[0])
      .join("")
      .toUpperCase(),
  );
</script>

<span class="portrait" aria-hidden="true">
  {#if url && url !== failed}
    <img
      src={thumbnail(url)}
      alt=""
      decoding="async"
      loading="lazy"
      referrerpolicy="no-referrer"
      onerror={() => (failed = url ?? undefined)}
    />
  {:else}
    <span>{initials}</span>
  {/if}
</span>

<style>
  .portrait {
    display: block;
    container-type: inline-size;
    aspect-ratio: var(--shape, 1);
    overflow: hidden;
    border-radius: var(--round, 50%);
    background: repeating-radial-gradient(circle, #24403f 0 3px, #2a4746 3px 4px);
  }
  img,
  .portrait > span {
    display: block;
    width: 100%;
    height: 100%;
  }
  img {
    object-fit: cover;
    object-position: 50% 30%;
  }
  .portrait > span {
    display: grid;
    place-items: center;
    color: #ffe09a;
    font: 700 min(22cqi, 3rem) var(--mono);
  }
</style>
