<!-- The runs that moved files, newest first. They are undone in that order. -->
<script lang="ts">
  import { get, type Plan, type Run, type Task } from "./api.ts";
  import { clock, count } from "./format.ts";

  let {
    plans,
    tasks,
    undo,
  }: {
    /** Read again whenever these are. */
    plans: Plan[] | undefined;
    tasks: Record<Task, { name: string }>;
    undo: (id: number) => Promise<void>;
  } = $props();

  let runs = $state.raw<Run[]>([]);
  let error = $state("");
  let isUndoing = $state(false);
  const isBusy = $derived(
    isUndoing || !!plans?.some((one) => one.state === "making" || one.state === "applying"),
  );

  async function load() {
    try {
      [runs, error] = [await get<Run[]>("history"), ""];
    } catch (reason) {
      error = (reason as Error).message;
    }
  }
  $effect(() => {
    void plans;
    void load();
  });

  async function back(id: number) {
    isUndoing = true;
    await undo(id);
    isUndoing = false;
  }
</script>

{#if error}<p role="alert">{error}</p>{/if}
{#if runs.length > 0}
  <h2>History</h2>
  <p class="quiet">Undo starts with the newest run. Runs stay here for 30 days.</p>
  <ul>
    {#each runs as run, at (run.id)}
      <li>
        <span class="quiet time">{clock(run.applied_at)}</span>
        <div>
          <strong>{tasks[run.task].name}</strong> · {count(run.files, "file")}
          <span class="quiet album">
            {run.album || "Music folder"}{run.albums > 1
              ? ` and ${count(run.albums - 1, "other folder")}`
              : ""}
          </span>
        </div>
        <button type="button" disabled={isBusy} onclick={() => back(run.id)}>
          {at === 0 ? "Undo" : `Undo back to ${clock(run.applied_at)}`}
        </button>
      </li>
    {/each}
  </ul>
{/if}

<style>
  ul {
    max-width: 52rem;
    list-style: none;
    padding: 0;
    border-top: 1px solid var(--line);
  }
  li {
    display: grid;
    grid-template-columns: 7rem minmax(0, 1fr) auto;
    gap: 0.25rem 1rem;
    align-items: center;
    padding: 0.75rem 0;
    border-bottom: 1px solid var(--line);
  }
  .time {
    font: 0.8rem var(--mono);
  }
  .album {
    display: block;
    overflow-wrap: anywhere;
  }
  @media (max-width: 47.5rem) {
    li {
      grid-template-columns: minmax(0, 1fr);
    }
    button {
      justify-self: start;
    }
  }
</style>
