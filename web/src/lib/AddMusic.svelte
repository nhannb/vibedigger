<script lang="ts">
  import Icon from "./Icon.svelte";

  let dialog: HTMLDialogElement;

  export function open() {
    dialog.showModal();
  }
</script>

<dialog bind:this={dialog} aria-labelledby="add-music-title">
  <div class="heading">
    <h2 id="add-music-title">Add music</h2>
    <button type="button" class="icon-action" aria-label="Close" onclick={() => dialog.close()}>
      <Icon name="close" />
    </button>
  </div>
  <a href="#/search" onclick={() => dialog.close()}>
    <Icon name="magnify" />
    <span><strong>Find music</strong><small>Search for artists and albums to add.</small></span>
    <span aria-hidden="true">›</span>
  </a>
  <a href="#/import" onclick={() => dialog.close()}>
    <Icon name="import" />
    <span><strong>Import files</strong><small>Review audio in your import folder.</small></span>
    <span aria-hidden="true">›</span>
  </a>
</dialog>

<style>
  dialog {
    width: min(34rem, calc(100% - 2rem));
    background: var(--paper);
    color: var(--text);
    border: 1px solid var(--line);
    border-radius: var(--radius);
    padding: 1.5rem;
  }
  dialog::backdrop {
    background: rgb(0 0 0 / 65%);
  }
  .heading {
    display: flex;
    justify-content: space-between;
    align-items: center;
    margin-bottom: 1rem;
  }
  h2 {
    margin: 0;
  }
  a {
    display: grid;
    grid-template-columns: auto 1fr auto;
    gap: 1rem;
    align-items: center;
    padding: 1rem;
    color: var(--text);
    background: var(--raised);
    text-decoration: none;
  }
  a + a {
    border-top: 1px solid var(--line);
  }
  a:hover strong {
    text-decoration: underline;
  }
  small {
    display: block;
    color: var(--quiet);
  }
</style>
