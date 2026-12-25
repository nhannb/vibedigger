<!-- Files that need the user's attention. -->
<script lang="ts">
  import type { Problem, ProblemFile } from "../lib/api.ts";
  import List from "../lib/List.svelte";

  let { problem, version }: { problem: Problem; version: number } = $props();

  const titles: Record<Problem, string> = {
    missing: "Missing files",
    unreadable: "Files that are damaged or cannot be read",
    untagged: "Files without a title or artist tag",
  };
</script>

<p class="kicker">Library / Needs attention</p>
<h1>{titles[problem]}</h1>
<List source="files?problem={problem}" empty="None." {version}>
  {#snippet head()}
    <th>File</th>
    {#if problem === "unreadable"}<th>Reason</th>{/if}
  {/snippet}
  {#snippet row(file: ProblemFile)}
    <td class="path">{file.path}</td>
    {#if problem === "unreadable"}<td>{file.reason}</td>{/if}
  {/snippet}
</List>
