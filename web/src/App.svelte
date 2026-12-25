<script lang="ts">
  import { get, startScan, type Library, type Problem } from "./lib/api.ts";
  import { follow, route } from "./lib/route.svelte.ts";
  import Status from "./lib/Status.svelte";
  import { savedTheme, useTheme } from "./lib/theme.ts";
  import Album from "./pages/Album.svelte";
  import Albums from "./pages/Albums.svelte";
  import Artist from "./pages/Artist.svelte";
  import Artists from "./pages/Artists.svelte";
  import Discover from "./pages/Discover.svelte";
  import Downloads from "./pages/Downloads.svelte";
  import Files from "./pages/Files.svelte";
  import Import from "./pages/Import.svelte";
  import Search from "./pages/Search.svelte";
  import Settings from "./pages/Settings.svelte";
  import Tidy from "./pages/Tidy.svelte";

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
    void refresh();
    return () => clearTimeout(timer);
  });

  async function scanNow() {
    await startScan(false);
    await refresh();
  }

  const links = {
    artists: "Artists",
    albums: "Albums",
    discover: "Discover",
    search: "Add music",
    import: "Import",
    downloads: "Downloads",
    tidy: "Tidy up",
    settings: "Settings",
  };
  const isProblem = (name: string): name is Problem =>
    ["missing", "unreadable", "untagged"].includes(name);
</script>

<svelte:window onhashchange={follow} />

<div class="shell">
  <header>
    <a class="name" href="#/artists">vibedigger</a>
    <nav>
      {#each Object.entries(links) as [page, text] (page)}
        <a href="#/{page}" aria-current={page.startsWith(route.page) ? "page" : undefined}>
          {text}
        </a>
      {/each}
    </nav>
    <label class="theme">
      Theme
      <select bind:value={theme} onchange={() => useTheme(theme)}>
        <option value="green">Green</option>
        <option value="ng">NG+</option>
      </select>
    </label>
    <button type="button" onclick={scanNow} disabled={library?.scan.running}>Scan now</button>
  </header>

  <div class="content">
    {#if unreachable}
      <p class="status" role="status">The app is not answering.</p>
    {:else}
      <Status {library} {refresh} />
    {/if}

    <main>
      {#if route.page === "artists"}
        <Artists {version} />
      {:else if route.page === "albums"}
        <Albums {version} />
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
          />
        {/key}
      {:else if route.page === "files" && isProblem(route.argument)}
        <Files problem={route.argument} {version} />
      {:else if route.page === "discover"}
        <Discover />
      {:else if route.page === "search"}
        <Search />
      {:else if route.page === "import"}
        <Import />
      {:else if route.page === "downloads"}
        <Downloads />
      {:else if route.page === "tidy"}
        <Tidy />
      {:else if route.page === "settings"}
        <Settings {library} />
      {:else}
        <p>This page does not exist.</p>
      {/if}
    </main>
  </div>
</div>
