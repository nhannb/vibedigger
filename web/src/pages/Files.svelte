<!-- Files that need the user's attention. -->
<script lang="ts">
  import { call, type Problem, type ProblemFile } from "../lib/api.ts";
  import Deleted from "../lib/Deleted.svelte";
  import Find from "../lib/Find.svelte";
  import List from "../lib/List.svelte";

  interface Props {
    problem: Problem;
    version: number;
    canDownload: boolean;
  }
  let { problem, version, canDownload }: Props = $props();

  /** Counts what was done here, so that the list is read again. */
  let changed = $state(0);
  let replacing = $state.raw<ProblemFile>();
  let deleted = $state.raw<{ title: string; recycled: number | null }>();
  let error = $state("");

  const name = (file: ProblemFile) => file.title ?? file.path;

  async function remove(file: ProblemFile) {
    deleted = undefined;
    if (replacing?.id === file.id) replacing = undefined;
    try {
      const { recycled } = await call<{ recycled: number | null }>("DELETE", `files/${file.id}`);
      deleted = { title: name(file), recycled };
      error = "";
      changed += 1;
    } catch (reason) {
      error = (reason as Error).message;
    }
  }

  const titles: Record<Problem, string> = {
    missing: "Missing files",
    unreadable: "Files that are damaged or cannot be read",
    untagged: "Files without a title or artist tag",
  };
</script>

<p class="kicker">Library / Needs attention</p>
<h1>{titles[problem]}</h1>
{#if deleted}
  <Deleted
    title={deleted.title}
    recycled={deleted.recycled}
    restored={() => {
      deleted = undefined;
      changed += 1;
    }}
  />
{/if}
{#if error}<p role="alert">{error}</p>{/if}
{#if replacing?.track_id != null}
  <h2>Replace “{name(replacing)}”</h2>
  {#key replacing.id}
    <Find
      track={replacing.track_id}
      title={name(replacing)}
      file={replacing.id}
      arrived={() => {
        replacing = undefined;
        changed += 1;
      }}
      close={() => (replacing = undefined)}
    />
  {/key}
{/if}
<List source="files?problem={problem}" empty="None." version={version + changed}>
  {#snippet head()}
    <th>File</th>
    {#if problem === "unreadable"}
      <th>Reason</th>
      <th><span class="hidden">Actions</span></th>
    {/if}
  {/snippet}
  {#snippet row(file: ProblemFile)}
    <td class="path">{file.path}</td>
    {#if problem === "unreadable"}
      <td>{file.reason}</td>
      <td class="actions">
        {#if canDownload && file.track_id !== null}
          <button
            type="button"
            aria-label="Replace {name(file)}"
            onclick={() => (replacing = file)}
          >
            Replace
          </button>
        {/if}
        <button type="button" aria-label="Delete {name(file)}" onclick={() => remove(file)}>
          Delete
        </button>
      </td>
    {/if}
  {/snippet}
</List>

<style>
  .actions {
    text-align: right;
    white-space: nowrap;
  }
</style>
