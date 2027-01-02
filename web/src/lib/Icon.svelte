<!-- The line drawings of the navigation and the main buttons. -->
<script lang="ts" module>
  const paths = {
    addList: "M3 5h16M3 10h11M3 15h7M17 13v8m-4-4h8",
    play: "M6 4l13 8-13 8Z",
    shuffle:
      "M3 6h2c6 0 7 12 13 12h3m-3-3 3 3-3 3M3 18h2c2 0 3-1 5-4m4-5c1-2 3-3 5-3h2m-3-3 3 3-3 3",
    edit: "M4 16 16 4a2.8 2.8 0 0 1 4 4L8 20l-5 1 1-5ZM14 6l4 4",
    copy: "M8 8h12v13H8ZM4 16H3V3h12v1",
    trash: "M3 6h18M9 6V3h6v3M5 6l1 15h12l1-15M10 10v7m4-7v7",
    replace: "M4 9a8 8 0 0 1 14-2l2 2m0-5v5h-5M20 15a8 8 0 0 1-14 2l-2-2m0 5v-5h5",
    close: "M6 6l12 12M6 18 18 6",
    up: "M6 15l6-6 6 6",
    down: "M6 9l6 6 6-6",
    magnify: "M17 10a7 7 0 1 1-14 0 7 7 0 0 1 14 0Zm-2 5 6 6",
    next: "M5 5l11 7-11 7ZM19 5v14",
    previous: "M19 5 8 12l11 7ZM5 5v14",
    pause: "M8 5v14M16 5v14",
    volume: "M4 9h4l5-4v14l-5-4H4Zm12.5 0a4.500 4.500 0 0 1 0 6",
    muted: "M4 9h4l5-4v14l-5-4H4Zm12 0 5 6m0-6-5 6",
    queue: "M3 6h18M3 12h18M3 18h12",
    stop: "M5 5h14v14H5Z",
    artists:
      "M12 12a4 4 0 1 0 0-8 4 4 0 0 0 0 8ZM4.5 20c.8-3.6 3.8-5.5 7.500-5.500s6.700 1.900 7.500 5.500",
    playlists: "M3 5h17M3 10h10M3 15h7M19 18V10l3-1M19 18a3 3 0 1 1-6 0 3 3 0 1 1 6 0",
    library: "M4 4v16M9 4v16M14 4v16M18 5l3 14",
    tracks: "M9 17V6l11-2v11M9 17a3 3 0 1 1-6 0 3 3 0 1 1 6 0M20 15a3 3 0 1 1-6 0 3 3 0 1 1 6 0",
    albums: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18Zm0 6.5a2.5 2.5 0 1 0 0 5 2.5 2.5 0 0 0 0-5Z",
    discover: "M12 3l2.2 6.8L21 12l-6.8 2.2L12 21l-2.2-6.8L3 12l6.8-2.2Z",
    search: "M12 5v14M5 12h14",
    import: "M3 6.5h6l2 2.5h10v10H3Z",
    downloads: "M12 4v11m-4.5-4.5L12 15l4.5-4.5M4 20h16",
    tidy: "M4 20 15 9m-2-2 4 4M6 3v4M4 5h4m11 9v4m-2-2h4",
    settings: "M4 7h16M4 12h16M4 17h16M9 5v4m6 1v4m-7 1v4",
    scan: "M5 9a7.500 7.500 0 1 1-.5 4M4 4v5h5",
    check: "M5 12.500 10 17.500 19.500 7",
    menu: "M4 7h16M4 12h16M4 17h16",
    grid: "M4 4h6v6H4Zm10 0h6v6h-6ZM4 14h6v6H4Zm10 0h6v6h-6Z",
    list: "M9 6h11M9 12h11M9 18h11M4 6h.01M4 12h.01M4 18h.01",
  };
  export type IconName = keyof typeof paths;
</script>

<script lang="ts">
  let { name }: { name: IconName } = $props();
</script>

<svg viewBox="0 0 24 24" aria-hidden="true"><path d={paths[name]} /></svg>

<style>
  svg {
    width: 1.2rem;
    height: 1.2rem;
    flex: none;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.6;
    stroke-linecap: round;
    stroke-linejoin: round;
    vertical-align: middle;
  }
</style>
