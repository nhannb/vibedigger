<script lang="ts">
  import { tick, untrack } from "svelte";
  import { get, startScan, type Library, type Problem } from "./lib/api.ts";
  import { count, number } from "./lib/format.ts";
  import Icon from "./lib/Icon.svelte";
  import { follow, route } from "./lib/route.svelte.ts";
  import Player from "./lib/Player.svelte";
  import Status from "./lib/Status.svelte";
  import { savedTheme, themes, useTheme } from "./lib/theme.ts";
  import { trail, type Crumb } from "./lib/trail.svelte.ts";
  import AddMusic from "./lib/AddMusic.svelte";
  import LibraryPage from "./pages/Library.svelte";
  import Album from "./pages/Album.svelte";
  import Playlists from "./pages/Playlists.svelte";
  import PlaylistPicker from "./lib/PlaylistPicker.svelte";
  import Artist from "./pages/Artist.svelte";
  import Discover from "./pages/Discover.svelte";
  import Downloads from "./pages/Downloads.svelte";
  import Files from "./pages/Files.svelte";
  import Import from "./pages/Import.svelte";
  import Search from "./pages/Search.svelte";
  import Settings from "./pages/Settings.svelte";

  import Tidy from "./pages/Tidy.svelte";

  let { canSignOut }: { canSignOut: boolean } = $props();
  let logoutFailed = $state(false);
  async function signOut() {
    try {
      const response = await fetch("/api/session", { method: "DELETE" });
      if (response.ok) return location.reload();
    } catch {
      /* Show the same recovery action below. */
    }
    logoutFailed = true;
  }

  let library = $state.raw<Library>();
  let unreachable = $state(false);
  let theme = $state(savedTheme());
  /** Goes up when a scan ends, so that open lists are read again. */
  let version = $state(0);
  let timer: ReturnType<typeof setTimeout>;

  async function refresh() {
    clearTimeout(timer);
    const wasRunning = library?.scan.running;
    try {
      library = await get<Library>("library");
      unreachable = false;
      if (wasRunning && !library.scan.running) version += 1;
    } catch {
      unreachable = true;
    }
    clearTimeout(timer);
    timer = setTimeout(refresh, library?.scan.running ? 1_000 : 30_000);
  }
  $effect(() => {
    // Untracked: refresh reads `library`, which it also writes.
    untrack(() => void refresh());
    return () => clearTimeout(timer);
  });

  async function scanNow() {
    await startScan(false);
    await refresh();
  }

  const groups = [
    { title: "Library", pages: ["library", "playlists", "discover"] },
    { title: "Manage", pages: ["search", "downloads", "tidy", "settings"] },
  ] as const;
  const names = {
    library: "Library",
    artists: "Artists",
    albums: "Albums",
    tracks: "Tracks",
    playlists: "Playlists",
    discover: "Discover",
    search: "Add music",
    import: "Import",
    downloads: "Downloads",

    tidy: "Library care",
    settings: "Settings",
  };
  const problems: Problem[] = ["missing", "unreadable", "untagged"];
  const isProblem = (name: string): name is Problem => (problems as string[]).includes(name);

  /** The list that the page belongs to. */
  const section = $derived(
    route.page === "artist" || route.page === "album"
      ? "library"
      : route.page === "import"
        ? "search"
        : route.page,
  );
  const crumbs = $derived.by((): Crumb[] => {
    if (route.page === "artist" || route.page === "album") {
      return trail.items.length > 0
        ? trail.items
        : [{ text: names[`${route.page}s`], href: `#/${route.page}s` }];
    }
    if (route.page === "library") return [{ text: "Library" }];
    if (route.page === "import")
      return [{ text: "Manage" }, { text: "Add music" }, { text: "Import files" }];
    const group = groups.find((g) => (g.pages as readonly string[]).includes(route.page));
    const name = names[route.page as keyof typeof names];
    return name && group ? [{ text: group.title }, { text: name }] : [];
  });

  let addMusic: ReturnType<typeof AddMusic>;

  async function chooseMusic() {
    closeMenu();
    await tick();
    addMusic.open();
  }

  let main = $state<HTMLElement>();
  let menuOpen = $state(false);
  let menuButton = $state<HTMLButtonElement>();
  let rail = $state<HTMLElement>();

  async function openMenu() {
    menuOpen = true;
    await tick();
    rail?.querySelector<HTMLElement>("nav a, nav button")?.focus();
  }

  function closeMenu() {
    if (!menuOpen) return;
    menuOpen = false;
    menuButton?.focus();
  }

  function navigate() {
    menuOpen = false;
    follow();
  }
</script>

<svelte:window onhashchange={navigate} onkeydown={(e) => e.key === "Escape" && closeMenu()} />

<a class="skip" href="#main" onclick={(e) => (e.preventDefault(), main?.focus())}>
  Skip to the page
</a>
<div class="shell">
  {#if menuOpen}
    <div class="shade" role="presentation" onclick={closeMenu}></div>
  {/if}
  <div id="menu" class={["rail", menuOpen && "open"]} bind:this={rail}>
    <a class="name" href="#/library">vibedigger</a>
    {#each groups as group (group.title)}
      <nav aria-label={group.title}>
        <p class="kicker">{group.title}</p>
        {#each group.pages as page (page)}
          {#if page === "search"}
            <button
              class="add-music"
              type="button"
              aria-haspopup="dialog"
              aria-current={section === page ? "page" : undefined}
              onclick={chooseMusic}
            >
              <Icon name="search" /> Add music
            </button>
          {:else}
            <a href="#/{page}" aria-current={section === page ? "page" : undefined}>
              <Icon name={page} />
              {names[page]}
              {#if page === "downloads" && library && library.downloading > 0}
                <span class="count">
                  {number(library.downloading)}<span class="hidden"> downloading</span>
                </span>
              {/if}
            </a>
          {/if}
        {/each}
      </nav>
    {/each}
    <div class="foot">
      {#if library}
        <p>
          <strong>Library</strong>
          {count(library.artists, "artist")} · {count(library.albums, "album")}<br />
          {count(library.files, "file")}
        </p>
        <small class="quiet">v{library.version}</small>
      {/if}
      <label>
        Theme
        <select bind:value={theme} onchange={() => useTheme(theme)}>
          {#each Object.entries(themes) as [value, text] (value)}
            <option {value}>{text}</option>
          {/each}
        </select>
      </label>
      <button type="button" onclick={scanNow} disabled={library?.scan.running}>
        <Icon name="scan" />
        {library?.scan.running ? "Scanning…" : "Scan now"}
      </button>
      {#if canSignOut}
        <button type="button" onclick={signOut}>Sign out</button>
        {#if logoutFailed}<p role="alert">Could not sign out. Try again.</p>{/if}
      {/if}
    </div>
  </div>

  <div class="content">
    <header>
      <button
        type="button"
        class="menu"
        aria-label="Menu"
        aria-expanded={menuOpen}
        aria-controls="menu"
        bind:this={menuButton}
        onclick={() => (menuOpen ? closeMenu() : openMenu())}
      >
        <Icon name="menu" />
      </button>
      <nav class="crumbs" aria-label="Breadcrumbs">
        <ol>
          {#each crumbs as crumb, i (i)}
            <li aria-current={i === crumbs.length - 1 ? "page" : undefined}>
              {#if crumb.href}<a href={crumb.href}>{crumb.text}</a>{:else}{crumb.text}{/if}
            </li>
          {/each}
        </ol>
      </nav>
      <p class="problems">
        {#if library}
          {#if library.quarantined > 0}
            <a href="#/downloads/quarantine">{number(library.quarantined)} in quarantine</a>
          {/if}
          {#each problems.filter((problem) => library![problem] > 0) as problem (problem)}
            <a href="#/files/{problem}">{number(library[problem])} {problem}</a>
          {/each}
        {/if}
      </p>
    </header>

    {#if unreachable}
      <p class="notice problem" role="status">The app is not answering.</p>
    {:else}
      <Status {library} {refresh} />
    {/if}

    <main id="main" tabindex="-1" bind:this={main}>
      {#if route.page === "library"}
        <LibraryPage {version} />
      {:else if route.page === "playlists"}
        <Playlists {version} />
      {:else if route.page === "artist"}
        {#key route.argument}
          <Artist id={Number(route.argument)} {version} />
        {/key}
      {:else if route.page === "album"}
        {#key route.argument}
          <Album
            id={Number(route.argument)}
            {version}
            canDownload={library?.can_download ?? false}
            hasTorrents={library?.has_torrents ?? false}
          />
        {/key}
      {:else if route.page === "files" && isProblem(route.argument)}
        <Files problem={route.argument} {version} canDownload={library?.can_download ?? false} />
      {:else if route.page === "discover"}
        <Discover />
      {:else if route.page === "search"}
        <Search />
      {:else if route.page === "import"}
        <Import />
      {:else if route.page === "downloads"}
        <Downloads quarantined={library?.quarantined ?? 0} />
      {:else if route.page === "tidy"}
        <Tidy />
      {:else if route.page === "settings"}
        <Settings {library} />
      {:else}
        <p>This page does not exist.</p>
      {/if}
    </main>
    <Player /><PlaylistPicker /><AddMusic bind:this={addMusic} />
  </div>
</div>
