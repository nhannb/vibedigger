<!-- What is being fetched, what failed its check, and what was replaced. -->
<script lang="ts">
  import { player } from "../lib/player.svelte.ts";
  import { get, send, type Download, type Page, type PutAside } from "../lib/api.ts";
  import { ago, fileName, megabytes, number } from "../lib/format.ts";
  import { isRunning, progress } from "../lib/progress.ts";
  import { address, route } from "../lib/route.svelte.ts";

  const lists = {
    "": { path: "downloads", name: "Downloads", empty: "Nothing was downloaded yet." },
    quarantine: { path: "quarantine", name: "Quarantine", empty: "The quarantine is empty." },
    recycled: { path: "recycled", name: "Recycle bin", empty: "The recycle bin is empty." },
  };
  type Name = keyof typeof lists;
  const name = $derived((route.argument in lists ? route.argument : "") as Name);

  let { quarantined }: { quarantined: number } = $props();

  let downloads = $state.raw<Page<Download>>();
  let aside = $state.raw<Page<PutAside>>();
  let error = $state("");
  let timer: ReturnType<typeof setTimeout>;

  async function load(list: Name, page: number) {
    clearTimeout(timer);
    try {
      const path = `${lists[list].path}?page=${page}`;
      if (list === "") {
        const answer = await get<Page<Download>>(path);
        if (list !== name) return;
        downloads = answer;
        clearTimeout(timer);
        const wait = answer.items.some(isRunning) ? 2_000 : 15_000;
        timer = setTimeout(() => void load(list, page), wait);
      } else {
        const answer = await get<Page<PutAside>>(path);
        if (list !== name) return;
        aside = answer;
      }
      error = "";
    } catch (reason) {
      error = (reason as Error).message;
    }
  }
  $effect(() => {
    aside = undefined;
    void load(name, route.at);
    return () => clearTimeout(timer);
  });

  async function act(method: "POST" | "DELETE", path: string) {
    let problem = "";
    try {
      await send(method, path);
    } catch (reason) {
      problem = (reason as Error).message;
    }
    await load(name, route.at);
    if (problem) error = problem;
  }

  const page = $derived(name === "" ? downloads : aside);
  const pages = $derived(page ? Math.ceil(page.total / page.page_size) : 0);
</script>

<p class="kicker">Manage / Transfers</p>
<h1>{lists[name].name}</h1>
<nav class="tabs" aria-label="Lists">
  {#each Object.entries(lists) as [key, list] (key)}
    <a href="#/downloads{key && `/${key}`}" aria-current={key === name ? "page" : undefined}>
      {list.name}{key === "quarantine" && quarantined > 0 ? ` · ${number(quarantined)}` : ""}
    </a>
  {/each}
</nav>

{#if name === "quarantine"}
  <p class="quiet">
    These files did not pass their check, so they are not in the library. They are deleted after 30
    days.
  </p>
{:else if name === "recycled"}
  <p class="quiet">
    These files were replaced or removed. They can go back to where they were for 30 days.
  </p>
{/if}
{#if error}<p role="alert">{error}</p>{/if}

{#if page?.total === 0}
  <p class="quiet">{lists[name].empty}</p>
{:else if name === "" && downloads}
  <div class="scroll">
    <table class="stack">
      <thead><tr><th>Song</th><th>Progress</th><th class="actions">Activity</th></tr></thead>
      <tbody>
        {#each downloads.items as download (download.id)}
          <tr>
            <td class="song">
              {#if download.album_id !== null}
                <a href="#/album/{download.album_id}">{download.title}</a>
              {:else}
                <b>{download.title}</b>
              {/if}
              <span class="quiet">
                {download.artist}{download.reason === "upgrade" ? ", for a better file" : ""}
              </span>
            </td>
            <td class="path">
              <span
                class={{
                  ok: download.state === "done",
                  bad: download.state === "quarantined",
                }}
              >
                {download.state === "done" ? "✓ " : ""}{progress(download)}
              </span>
              {#if download.state === "transferring" && download.size}
                <progress
                  aria-label="{download.title} downloaded"
                  value={download.done_bytes}
                  max={download.size}
                ></progress>
              {/if}
              {#if download.verify_state}<br />{download.verify_state === "verified"
                  ? "Verified"
                  : "Unverified"} · {download.verify_reason ?? ""}{/if}
              {#if download.error}<br /><span class="quiet">{download.error}</span>{/if}
              {#if download.file && isRunning(download)}
                {#if download.state !== "transferring"}<br />{/if}<span class="quiet">
                  {fileName(download.file)} from {download.is_torrent
                    ? "a torrent at "
                    : ""}{download.user ?? "the import folder"}
                </span>
              {/if}
            </td>
            <td class="actions">
              {#if (isRunning(download) || download.state === "choosing") && download.state !== "importing"}
                <button type="button" onclick={() => act("DELETE", `downloads/${download.id}`)}>
                  Cancel
                </button>
              {:else if !isRunning(download)}
                <span class="quiet">{ago(download.updated_at)}</span>
              {/if}
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
{:else if name !== "" && aside}
  <div class="scroll">
    <table class="stack">
      <thead><tr><th>File</th><th>Reason</th><th class="number">Size</th><th></th></tr></thead>
      <tbody>
        {#each aside.items as file (file.id)}
          <tr>
            <td class="path">
              {file.title || fileName(file.source ?? "")} <span class="quiet">{file.artist}</span>
              <br /><span class="quiet">{file.source}</span>
            </td>
            <td>{file.reason}<br /><span class="quiet">{ago(file.created_at)}</span></td>
            <td class="number">{megabytes(file.size)}</td>
            <td class="actions">
              {#if name === "quarantine"}
                <button
                  type="button"
                  onclick={() =>
                    (player.current = {
                      key: "review" + file.id,
                      title: file.title,
                      url: "/api/quarantine/" + file.id + "/audio",
                      isOwn: true,
                    })}
                >
                  Listen
                </button>
                <button type="button" onclick={() => act("POST", `quarantine/${file.id}/import`)}>
                  Import anyway
                </button>
              {:else}
                <button type="button" onclick={() => act("POST", `recycled/${file.id}/restore`)}>
                  Put back
                </button>
              {/if}
              <button type="button" onclick={() => act("DELETE", `${lists[name].path}/${file.id}`)}>
                Delete for good
              </button>
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
{/if}
{#if pages > 1}
  <nav class="pages" aria-label="Pages">
    {#if route.at > 0}<a href={address("", route.at - 1)}>Previous</a>{/if}
    <span class="quiet">Page {number(route.at + 1)} of {number(pages)}</span>
    {#if route.at + 1 < pages}<a href={address("", route.at + 1)}>Next</a>{/if}
  </nav>
{/if}

<style>
  td {
    vertical-align: middle;
  }
  .song .quiet {
    display: block;
    font-size: 0.85rem;
  }
  progress {
    display: block;
    width: 14rem;
    max-width: 100%;
    margin-top: 0.5rem;
    appearance: none;
    border: 0;
    border-radius: 3px;
    overflow: hidden;
    background: var(--line);
  }
  progress::-webkit-progress-bar {
    background: var(--line);
  }
  progress::-webkit-progress-value {
    background: var(--text);
  }
  progress::-moz-progress-bar {
    background: var(--text);
  }
  .ok {
    color: var(--ok);
  }
  .bad {
    color: var(--danger);
  }
  .actions {
    text-align: right;
    white-space: nowrap;
  }
</style>
