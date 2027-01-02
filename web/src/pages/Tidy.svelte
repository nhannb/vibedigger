<!-- The library tasks. Each shows what it would change before it does it. -->
<script lang="ts">
  import {
    call,
    get,
    send,
    type Change,
    type LyricsCount,
    type Page,
    type Plan,
    type Task,
  } from "../lib/api.ts";

  import CheckFiles from "../lib/CheckFiles.svelte";
  const checking = $derived(route.argument === "check");
  import History from "../lib/History.svelte";
  import { ago, count, number } from "../lib/format.ts";
  import { address, route } from "../lib/route.svelte.ts";

  const tasks: Record<Task, { name: string; about: string }> = {
    merge: {
      name: "Merge editions",
      about:
        "Moves songs from other editions and singles to the edition that is being completed, and gives them its tags.",
    },
    duplicates: {
      name: "Surplus copies",
      about:
        "Finds songs that you have more than once, with the same length, and keeps the best file. The others go to the recycle bin. A copy on another release is not ticked, because that release would then have a gap.",
    },
    retag: {
      name: "Correct tags",
      about:
        "Compares the tags with what the providers list. Corrected tags cannot be undone. Albums that no provider lists are left alone.",
    },
    rename: {
      name: "Rename files",
      about:
        "Names files after the template in the settings. The files of one album folder are ticked together. Lyrics move along, and so do pictures when every song leaves a folder. Other files stay where they are.",
    },
    lyrics: {
      name: "Lyrics",
      about:
        "Finds songs without a lyrics file and looks for the lyrics, one song after the other. Lyrics that are there are never replaced. Songs that nobody knew are listed again after 90 days.",
    },
  };
  const task = $derived((route.argument in tasks ? route.argument : "merge") as Task);

  let plans = $state.raw<Plan[]>();
  let changes = $state.raw<Page<Change>>();
  let lyrics = $state.raw<LyricsCount>();
  let error = $state("");
  let timer: ReturnType<typeof setTimeout>;

  const plan = $derived(plans?.find((one) => one.task === task));
  const canTick = $derived(!!plan && plan.chosen < plan.changes - plan.blocked);
  const isBusy = $derived(plan?.state === "making" || plan?.state === "applying");
  async function load(task: Task, page: number) {
    clearTimeout(timer);
    try {
      const answer = await get<Plan[]>("tidy");
      const plan = answer.find((one) => one.task === task);
      const rows =
        plan && plan.state !== "making" && plan.changes > 0
          ? await get<Page<Change>>(`plans/${plan.id}?page=${page}`)
          : undefined;
      const count = task === "lyrics" ? await get<LyricsCount>("lyrics") : undefined;
      if (task !== currentTask() || page !== route.at) return;
      [plans, changes, lyrics, error] = [answer, rows, count, ""];
      if (plan?.state === "making" || plan?.state === "applying") {
        clearTimeout(timer);
        timer = setTimeout(() => void load(task, page), 1_000);
      } else if (count && count.waiting > 0) {
        timer = setTimeout(() => void load(task, page), 5_000);
      }
    } catch (reason) {
      error = (reason as Error).message;
    }
  }
  const currentTask = () => task;

  /** Whether to say that an upgrade turned the automatic tasks off. */
  let isToldOff = $state(false);
  $effect(() => {
    void get<{ automatic_off: boolean }>("upgrade-notice").then(
      (answer) => (isToldOff = answer.automatic_off),
      // The tasks below say what is wrong.
      () => {},
    );
  });
  async function closeNotice() {
    try {
      await send("DELETE", "upgrade-notice");
      isToldOff = false;
    } catch (reason) {
      error = (reason as Error).message;
    }
  }
  $effect(() => {
    changes = undefined;
    if (!checking) void load(task, route.at);
    return () => clearTimeout(timer);
  });

  async function run(action: Promise<unknown>) {
    let problem = "";
    try {
      await action;
    } catch (reason) {
      problem = (reason as Error).message;
    }
    await load(task, route.at);
    if (problem) error = problem;
  }

  const make = () => run(call("POST", `tidy/${task}`));
  const act = (id: number, action: "apply" | "undo") => run(send("POST", `plans/${id}/${action}`));
  const choose = (id: number, chosen: boolean, changes: number[] = []) =>
    run(send("PUT", `plans/${id}/chosen`, { chosen, changes }));

  const pages = $derived(changes ? Math.ceil(changes.total / changes.page_size) : 0);
  const showsBoxes = $derived(plan?.state === "ready");
</script>

<p class="kicker">Manage / Library tasks</p>
<h1>Library care</h1>
{#if isToldOff}
  <p class="notice" role="status">
    An upgrade turned off the automatic tasks Merge editions, Surplus copies, Correct tags and
    Rename files. You can turn them on again in <a href="#/settings">Settings</a>.
    <button type="button" onclick={closeNotice}>Got it</button>
  </p>
{/if}
<nav class="tabs" aria-label="Tasks">
  {#each Object.entries(tasks) as [key, one] (key)}
    <a href="#/tidy/{key}" aria-current={!checking && key === task ? "page" : undefined}>
      {one.name}
    </a>
  {/each}
  <a href="#/tidy/check" aria-current={checking ? "page" : undefined}>Damaged files</a>
</nav>
{#if checking}<CheckFiles />{:else}
  {#if plans}
    <details>
      <summary>History</summary>
      <History {plans} {tasks} undo={(id) => act(id, "undo")} />
    </details>
  {/if}
  <p class="quiet">{tasks[task].about}</p>
  {#if error}<p role="alert">{error}</p>{/if}

  {#if plans}
    <p role="status">
      {#if !plan}
        Nothing changes until you have seen the list.
      {:else if plan.state === "making"}
        Looking through the library…
      {:else if plan.state === "applying"}
        Changed {number(plan.done)} of {count(plan.chosen, "file")}…
      {:else if plan.state === "ready" && plan.changes === 0}
        There was nothing to change {ago(plan.created_at)}.
      {:else if plan.state === "ready"}
        {count(plan.changes, "change")} found {ago(plan.created_at)}, {number(plan.chosen)} ticked.
      {:else if task === "lyrics"}
        Put {count(plan.done, "song")} on the list {ago(plan.applied_at ?? plan.created_at)}.
        {#if plan.skipped > 0}Left {number(plan.skipped)} alone.{/if}
      {:else if plan.state === "undone"}
        The files are back where they were.
      {:else}
        Changed {count(plan.done, "file")}
        {ago(plan.applied_at ?? plan.created_at)}.
        {#if plan.skipped > 0}Left {number(plan.skipped)} alone.{/if}
      {/if}
      {#if plan?.note}{plan.note}.{/if}
    </p>
    <p class="actions">
      {#if plan?.state === "ready" && plan.changes > 0}
        <button
          type="button"
          class="primary"
          disabled={plan.chosen === 0}
          onclick={() => plan && act(plan.id, "apply")}
        >
          {task === "lyrics"
            ? `Look for ${count(plan.chosen, "song")}`
            : `Make ${count(plan.chosen, "change")}`}
        </button>
        <button type="button" onclick={() => plan && choose(plan.id, canTick)}>
          {canTick ? "Tick all" : "Untick all"}
        </button>
      {/if}
      <button
        type="button"
        class={{ primary: !(plan?.state === "ready" && plan.changes > 0) }}
        disabled={isBusy}
        onclick={make}
      >
        {plan ? "Look again" : "See what would change"}
      </button>
    </p>
  {/if}

  {#if lyrics && lyrics.waiting + lyrics.found + lyrics.instrumental + lyrics.none > 0}
    <p>
      {count(lyrics.found, "song")} with lyrics, {number(lyrics.instrumental)} without words,
      {number(lyrics.none)} not found, {number(lyrics.waiting)} waiting.
      {#if lyrics.stuck}
        <span role="note">
          The service did not answer, or the music folder cannot be written to. It tries again soon,
          and the log says why.
        </span>
      {/if}
    </p>
  {/if}

  {#if plan && changes}
    <div class="scroll">
      <table class="stack">
        <thead>
          <tr>
            {#if showsBoxes}<th></th>{/if}
            <th>File</th>
            <th>Change</th>
          </tr>
        </thead>
        <tbody>
          {#each changes.items as change (change.id)}
            <tr>
              {#if showsBoxes}
                <td>
                  <input
                    type="checkbox"
                    aria-label="Change {change.path}"
                    checked={change.chosen}
                    disabled={change.blocked}
                    onchange={(event) =>
                      plan && choose(plan.id, event.currentTarget.checked, [change.id])}
                  />
                </td>
              {/if}
              <td class="path">{change.path}</td>
              <td class="path">
                {#if change.to}{change.to}<br />{/if}
                {#each change.tags as [name, is, should] (name)}
                  <span class="tag">
                    <span class="quiet">{name}:</span>
                    <del>{is || "nothing"}</del>
                    {should}
                  </span>
                {/each}
                {#if change.note}{change.note}.<br />{/if}
                {#if change.keeps}<span class="quiet">{change.keeps}</span>{/if}
                {#if change.state === "skipped"}
                  <span role="note">Left alone: {change.error}.</span>
                {:else if task === "lyrics"}
                  <span class="quiet">
                    {change.state === "done" ? "On the list." : "No lyrics yet."}
                  </span>
                {:else if change.state === "done" && plan.state !== "undone"}
                  <span class="quiet">Done.</span>
                {:else if plan.state === "done"}
                  <span class="quiet">Not ticked.</span>
                {/if}
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
    {#if pages > 1}
      <nav class="pages" aria-label="Pages">
        {#if route.at > 0}<a href={address("", route.at - 1)}>Previous</a>{/if}
        <span class="quiet">Page {number(route.at + 1)} of {number(pages)}</span>
        {#if route.at + 1 < pages}<a href={address("", route.at + 1)}>Next</a>{/if}
      </nav>
    {/if}
  {/if}
{/if}

<style>
  details {
    margin-block: 1rem;
  }
  summary {
    cursor: pointer;
    font-weight: 600;
  }
  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
  }
  .tag {
    display: block;
  }
  del {
    color: var(--quiet);
  }
</style>
