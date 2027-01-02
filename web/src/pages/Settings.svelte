<!-- What the user can choose, in four groups. One Save bar for all but the connections. -->
<script lang="ts">
  import { tick } from "svelte";
  import { get, send, type Library, type Preferences } from "../lib/api.ts";
  import { changes } from "../lib/changes.ts";
  import Connections from "../lib/Connections.svelte";
  import { unsaved } from "../lib/leaving.svelte.ts";

  let { library }: { library: Library | undefined } = $props();

  const groups = ["Downloads", "Library", "Automation", "Connections"] as const;
  let group = $state<(typeof groups)[number]>("Downloads");
  let preferences = $state<Preferences>();
  /** As the server has them. */
  let saved = $state.raw<Preferences>();
  let message = $state("");
  let busy = $state(false);
  const count = $derived(saved && preferences ? changes(saved, preferences).length : 0);

  /** The connections are read once they are looked at, and then keep what is typed. */
  let seen = $state(false);
  let typed = $state(false);

  $effect(() => {
    get<Preferences>("preferences")
      .then((answer) => {
        saved = answer;
        preferences = structuredClone(answer);
      })
      .catch((reason: Error) => (message = reason.message));
  });

  async function save(event: Event) {
    event.preventDefault();
    if (!preferences || !count || busy) return;
    busy = true;
    const sent = $state.snapshot(preferences);
    try {
      await send("PUT", "preferences", sent);
      saved = sent;
      message = "Saved.";
    } catch (reason) {
      message = (reason as Error).message;
    }
    busy = false;
  }

  function discard() {
    preferences = structuredClone(saved);
    message = "Changes discarded.";
  }

  /** The move that waits for an answer. */
  let leave: (() => void) | undefined;
  let question = $state<HTMLDialogElement>();
  let stay = $state<HTMLButtonElement>();
  async function ask(go: () => void) {
    leave = go;
    await tick();
    question?.showModal();
    stay?.focus();
  }
  const dirty = $derived(count > 0 || typed);
  $effect(() => {
    if (!dirty) return;
    unsaved.ask = ask;
    return () => (unsaved.ask = undefined);
  });

  /** Swaps a quality with its neighbour. The line stays below the same number of them. */
  function move(place: number, by: number) {
    if (!preferences) return;
    const [one] = preferences.targets.splice(place, 1);
    preferences.targets.splice(place + by, 0, one);
  }
  function remove(place: number) {
    if (!preferences) return;
    preferences.targets.splice(place, 1);
    if (preferences.good_enough >= place && preferences.good_enough > 0) {
      preferences.good_enough -= 1;
    }
  }

  /** Each task, and what turning it on will change. */
  const tasks = {
    rename: [
      "Rename files after the template",
      "Renames and moves your files to match the template under Library. Lyrics move along.",
    ],
    retag: [
      "Correct tags",
      "Rewrites the tags of your files to match what the providers list. This cannot be undone.",
    ],
    duplicates: [
      "Recycle surplus copies of a song",
      "Keeps the best file of a song that you have more than once. The others go to the recycle bin for 30 days.",
    ],
    merge: [
      "Move songs to the edition that is being completed",
      "Moves songs from other editions and singles to that edition, and gives them its tags.",
    ],
    lyrics: [
      "Fetch missing lyrics",
      "Adds a lyrics file beside each song that has none. Lyrics that are there are never replaced.",
    ],
  };
</script>

<svelte:window onbeforeunload={(event) => dirty && event.preventDefault()} />

<p class="kicker">Manage / Preferences</p>
<h1>Settings</h1>
<div class="settings">
  <nav class="tabs groups" aria-label="Settings groups">
    {#each groups as name (name)}
      <button
        type="button"
        aria-pressed={group === name}
        onclick={() => ((group = name), (seen ||= name === "Connections"), (message = ""))}
      >
        {name}
      </button>
    {/each}
  </nav>
  <div>
    {#if seen}
      <div hidden={group !== "Connections"}><Connections bind:dirty={typed} /></div>
    {/if}
    {#if preferences}
      <form onsubmit={save}>
        {#if group === "Downloads"}
          <h2>Download checks</h2>
          <section class="checks" aria-label="Download checks">
            <div class="verify">
              <label>
                Verification<select bind:value={preferences.verification}>
                  <option value="balanced">Balanced</option><option value="strict">
                    Strict
                  </option><option value="permissive">Permissive</option>
                </select>
              </label>
              <p class="quiet">
                {preferences.verification === "balanced"
                  ? "Try alternatives and hold uncertain files for review."
                  : preferences.verification === "strict"
                    ? "Only accept verified recordings."
                    : "Allow unverified new tracks into the library."}
              </p>
            </div>
            {#if library && !library.can_identify}
              <p role="status">
                Fingerprint identification is off. {preferences.verification === "permissive"
                  ? "New downloads can enter your library unverified."
                  : "New downloads will wait in Quarantine."}
              </p>
            {/if}

            <div class="limits">
              <label>
                Track limit<span>
                  <input type="number" min="1" required bind:value={preferences.max_mb} />MB
                </span>
              </label>
              <label>
                Lossless<span>
                  <input
                    type="number"
                    min="1"
                    required
                    bind:value={preferences.lossless_mb_min}
                  />MB/min
                </span>
              </label>
              <label>
                Lossy<span>
                  <input
                    type="number"
                    min="1"
                    required
                    bind:value={preferences.lossy_mb_min}
                  />MB/min
                </span>
              </label>
            </div>
            <p class="quiet">
              Automatic downloads use the lower limit. Only the track limit applies when duration is
              unknown.
            </p>
          </section>
          <h2>Quality order</h2>
          <p class="quiet">
            The best comes first. Formats that are not on the list are not downloaded. Files that
            are at least “good enough” are never replaced.
          </p>
          <div class="scroll">
            <table>
              <thead><tr><th>Quality</th><th>Good enough</th><th></th></tr></thead>
              <tbody>
                {#each preferences.targets as target, place (target.label)}
                  <tr>
                    <td>{target.label}</td>
                    <td>
                      <input
                        type="radio"
                        name="good-enough"
                        aria-label="{target.label} is good enough"
                        value={place}
                        bind:group={preferences.good_enough}
                      />
                    </td>
                    <td class="actions">
                      <button
                        type="button"
                        aria-label="Move {target.label} up"
                        disabled={place === 0}
                        onclick={() => move(place, -1)}
                      >
                        ↑
                      </button>
                      <button
                        type="button"
                        aria-label="Move {target.label} down"
                        disabled={place === preferences.targets.length - 1}
                        onclick={() => move(place, 1)}
                      >
                        ↓
                      </button>
                      <button
                        type="button"
                        disabled={preferences.targets.length === 1}
                        onclick={() => remove(place)}
                      >
                        Remove
                      </button>
                    </td>
                  </tr>
                {/each}
              </tbody>
            </table>
          </div>
          <h2>Torrents</h2>
          <p>
            <label>
              <input type="checkbox" bind:checked={preferences.links} />
              Link files into the library instead of copying them
            </label>
          </p>
          <p class="quiet">
            A linked file takes no extra space while its torrent is shared. A file that needs other
            tags or a cover is copied first, so the torrent’s own file never changes. So is every
            file if the library is on another disk.
          </p>
          <p>
            <label>
              <input type="checkbox" bind:checked={preferences.whole_albums} />
              Include extra files from the torrent up to the maximum file size
            </label>
          </p>
          <p class="quiet">
            Only the songs you want go into the library. Private trackers may need this.
          </p>
          <p>
            <label>
              Remove a torrent at this ratio
              <input type="number" min="0" step="any" bind:value={preferences.seed_ratio} />
            </label>
          </p>
          <p>
            <label>
              Or after this many hours
              <input type="number" min="0" step="1" bind:value={preferences.seed_hours} />
            </label>
          </p>
          <p class="quiet">
            Whichever comes first. An empty field sets no limit; with both empty, torrents are kept.
          </p>
        {:else if group === "Library"}
          <h2>File names</h2>
          <p>
            <label>
              Template
              <input type="text" bind:value={preferences.template} spellcheck="false" />
            </label>
          </p>
          <p class="quiet">
            You can use {"{artist}"}, {"{album}"}, {"{year}"}, {"{disc}"}, {"{track}"} and {"{title}"}.
            New downloads get this name. For files that you have, open “Library care”.
          </p>

          <h2>Extra tags</h2>
          <p>
            <label>
              <input type="checkbox" bind:checked={preferences.replaygain} />
              Write how loud each new song is (ReplayGain, per song)
            </label>
          </p>
          <p>
            <label>
              <input type="checkbox" bind:checked={preferences.genres} />
              Write the artist’s genres to new songs that have none
            </label>
          </p>
          <p class="quiet">
            A torrent’s file is copied first, so it takes space twice while the torrent is shared.
          </p>

          <h2>Lyrics</h2>
          <p>
            <label>
              <input type="checkbox" bind:checked={preferences.lyrics} />
              Look for the lyrics of new songs
            </label>
          </p>
          <p class="quiet">
            They are saved beside the song. Lyrics that are there already are never replaced. For
            songs that you have, open “Library care”.
          </p>

          <h2>Imports</h2>
          <p>
            <label>
              Preferred medium
              <input
                type="text"
                bind:value={preferences.preferred_media}
                placeholder="CD or Vinyl"
              />
            </label>
          </p>
          <p>
            <label>
              Preferred country
              <input type="text" bind:value={preferences.preferred_country} placeholder="Japan" />
            </label>
          </p>
          <p class="quiet">
            Of pressings that fit your files, these come first. Only Discogs says which is which,
            and it needs a token in the settings file.
          </p>
        {:else if group === "Automation"}
          <h2>Without asking</h2>
          <p class="quiet">
            These run on their own after each scan. While they are off, “Library care” shows what
            they would do.
          </p>
          {#each Object.entries(tasks) as [task, [name, about]] (task)}
            <p>
              <label>
                <input
                  type="checkbox"
                  aria-describedby="about-{task}"
                  bind:checked={preferences.automatic[task as keyof typeof tasks]}
                />
                {name}
              </label>
            </p>
            <p class="quiet" id="about-{task}">{about}</p>
          {/each}
          <h2>Better files</h2>
          <p>
            <label>
              <input type="checkbox" bind:checked={preferences.upgrade} />
              Look for better files of songs that are not good enough yet
            </label>
          </p>
          {#if library && !library.can_identify}
            <p class="quiet">
              This does nothing until slskd and AcoustID are set up: a file is only replaced when
              its sound proves that the new one is the same song.
            </p>
          {:else}
            <p class="quiet">
              The old file goes to the recycle bin. Plex may treat a file of another format as a new
              song, which would lose its rating and play count.
            </p>
          {/if}
        {/if}
        {#if count}
          <div class="savebar" role="group" aria-label="Unsaved changes">
            <span>{count === 1 ? "1 unsaved change" : `${count} unsaved changes`}</span>
            <button type="button" disabled={busy} onclick={discard}>Discard</button>
            <button type="submit" class="primary" disabled={busy}>Save</button>
          </div>
        {/if}
      </form>
    {:else if message && group !== "Connections"}
      <p role="alert">{message}</p>
    {/if}
    <p role="status">{preferences ? message : ""}</p>
  </div>
</div>

<dialog class="playlist-dialog" bind:this={question} aria-labelledby="leave-heading">
  <form method="dialog">
    <header><h2 id="leave-heading">Leave without saving?</h2></header>
    <p>Your changes to the settings have not been saved.</p>
    <footer>
      <button bind:this={stay}>Stay</button>
      <button type="button" class="primary" onclick={() => (question?.close(), leave?.())}>
        Leave
      </button>
    </footer>
  </form>
</dialog>

<style>
  .settings {
    display: grid;
    grid-template-columns: 11rem minmax(0, 1fr);
    gap: 2rem;
    align-items: start;
  }
  .groups {
    flex-direction: column;
    align-items: stretch;
  }
  .groups button {
    justify-content: flex-start;
    text-align: left;
  }
  h2:first-child {
    margin-top: 0;
  }
  /* Above the player, which covers the bottom of the page. */
  .savebar {
    position: sticky;
    bottom: calc(var(--player-height, 0px) + 0.5rem);
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: flex-end;
    gap: 0.6rem;
    max-width: 40rem;
    padding: 0.6rem 0.8rem;
    border: 1px solid var(--line-strong);
    border-radius: var(--radius);
    background: var(--raised);
  }
  .savebar span {
    margin-right: auto;
  }
  /* A focused field is not left under the bar. */
  :global(html:has(.savebar)) {
    scroll-padding-bottom: calc(var(--player-height, 0px) + 5rem);
  }
  @media (max-width: 47.5rem) {
    .settings {
      grid-template-columns: minmax(0, 1fr);
      gap: 1rem;
    }
    .groups {
      flex-direction: row;
      flex-wrap: wrap;
    }
  }
  .checks {
    max-width: 40rem;
  }
  .checks label {
    display: grid;
    gap: 0.4rem;
    font-weight: 600;
    min-width: 0;
  }
  .verify,
  .limits {
    display: grid;
    gap: 1rem;
    align-items: end;
  }
  .verify {
    grid-template-columns: 1fr 2fr;
    padding: 0.5rem 0 1rem;
    border-bottom: 1px solid var(--line);
  }
  .verify p {
    margin: 0;
  }
  .limits {
    grid-template-columns: repeat(3, 1fr);
    margin-top: 1rem;
  }
  .limits span {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    color: var(--quiet);
    font-size: 0.85rem;
    font-weight: 400;
  }
  .limits input,
  .verify select {
    width: 100%;
    box-sizing: border-box;
    min-width: 0;
    font-size: 1rem;
    color: var(--text);
    font-weight: 400;
  }
  @media (max-width: 36rem) {
    .limits,
    .verify {
      grid-template-columns: 1fr;
      gap: 0.6rem;
    }
    .checks label {
      grid-template-columns: 1fr 1.35fr;
      align-items: center;
    }
    .limits input {
      width: 5.5rem;
    }
  }

  h2 {
    margin: 2rem 0 0.5rem;
  }
  form p {
    margin: 0.6rem 0;
  }
  .scroll {
    max-width: 40rem;
  }
  input[type="text"] {
    width: min(34rem, 100%);
    box-sizing: border-box;
    display: block;
    margin-top: 0.35rem;
  }
  .actions {
    text-align: right;
    white-space: nowrap;
  }
</style>
