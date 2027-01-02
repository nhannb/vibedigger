# Design of the web pages

The web pages present a music collection like a printed record catalog. The cover art supplies the
color. The text must be clear enough to tell two similar releases apart. The design is called Record
Index.

## Principles

1. Identify an artist or a release by its picture, title, and year.
2. State in words how much of a release is in the library. Count songs that are confirmed on another
   release, link to that release, and keep uncertain matches separate.
3. Offer one main action on a page, at the smallest useful scope.
4. Never state more than the data shows. A release with an unknown number of songs is not complete and
   has no progress bar.

## Themes

Show the running version in muted text above the theme selector in the sidebar on every page.

The layout is the same in every theme. Only the colors change. The **Theme** menu has three themes,
and each browser remembers its choice.

| Theme | Appearance | Stored as |
| --- | --- | --- |
| Dark (default) | Black and charcoal with bright green | `green` |
| Light | Ink on off-white with vermilion | `paper` |
| NG+ | Cream or warm charcoal with ember orange, following the system | `ng` |

The colors are CSS variables in `web/src/app.css`. Use the variables. Do not write a color into a
page. The artist disc and the tab icon (`web/public/favicon.svg`) are the exceptions, because they
look the same in every theme. The tab icon is the record mark from the menu with wider rings, so it
reads at 16 px on light and dark tabs.

| Variable | Use |
| --- | --- |
| `--paper`, `--sidebar`, `--surface`, `--raised` | Backgrounds: page, navigation, controls, hover |
| `--text`, `--quiet` | Main and secondary text |
| `--line`, `--line-strong` | Dividers and control borders |
| `--accent-fill`, `--on-accent` | The main button and its label |
| `--accent-text` | Links and highlighted words |
| `--ok` | Confirmed ownership |
| `--gap`, `--wash` | Missing songs, as amber text and row background |
| `--danger` | Errors only |

Missing songs are amber, not red. A library with many gaps must not look like a page of errors.

## Type

- Use the system sans-serif font for text.
- Use the bundled JetBrains Mono for small labels, dates, durations, and counts in data rows.
- Page titles are large, heavy, and tightly spaced. Small uppercase labels can head a page or a column.
- Do not load fonts or other assets from another server.

## Layout

- Navigation is a rail on the left. Below 760 px it becomes a menu that closes with Escape and returns
  focus to its button.
- Keep breadcrumbs and links to library problems above the page. The desktop rail is 16rem wide.
- Library and playlist search fields center a leading magnifier beside the text. Library tabs and the view switch share a wrapping row.
- Preview rows emphasize the record title, with artist and year in secondary text.
- A scan that runs or failed is shown above the page content, with its recovery action.
- Controls on a phone are at least 44 px high.
- Artwork is square with 5 px corners. Surfaces are flat. Rows have thin dividers.

## Sign in

When a password is set, show a centered record sleeve with a grooved disc above it. Use the
browser’s saved theme. Ask only for the shared password, with a **Show** or **Hide** button and
errors beside the field. Open the requested page after sign-in. Keep **Sign out** in the rail.

## Artwork

- Show artists as round portraits and releases as square covers.
- If an artist has no picture, show their initials on a grooved disc.
- When catalogue art is absent, use the album’s cover address. The server answers it with the folder’s
  cover or folder picture, the front cover inside a song, or another edition’s artwork.
- If a release has no cover, show its title on a plain sleeve.
- Add music shows full-color album cards with the library grid and metadata style.
- Keep titles and links outside the image.
- On an artist page, an album page, and Discover, a cover is gray where songs are missing. Color rises
  with each song in the library. On the **Albums** page, covers are in full color, because the list does
  not say whether a release is complete.
- Use only artwork that the app has stored. A list must not request data for each card.
- Use small images for cards and portraits, and a single image for complete covers.
- Load images lazily and send no referrer.

## Library

Use one Library destination with All, Artists, Albums and Tracks views. Keep the query when
switching views, and start the selected view at its first page. The tabs show matching totals.
All previews up to three artists, three albums and five tracks. Hide empty sections, and offer
View all when the preview omits results. Album searches match title or artist. Track searches
match title, artist or album. Artist and album artwork use compact rows in the overview.

### Artists and albums

- Both pages open as a grid and can change to a table. Each page remembers its view.
- A grid has five items per row on a wide screen and two on a phone.
- Albums shows the edition with the most distinct local tracks per family. Other editions remain available on the album page.
- An album card has two links: one to the album and one to its artist.
- Search, page numbers, and the address of the page work the same in both views.

### Tracks

Show help for artist:, album: and year: filters in the Tracks view. Support quoted filter values,
year ranges and inequalities. Pair each track with its cover, emphasize the song title and keep the artist, album link and year secondary.

## Add music

Add music opens Find music directly. Use tabs for catalogue search and Import files, with
separate addresses for browser history. Keep search results and the draft while switching tabs.
Review individual imports on their own page before moving files.

## Playlists

Show a grid of playlists with artwork from the first four distinct albums, track counts and duration.
Open a playlist to filter, play, shuffle, rename, duplicate, export or delete it. Reorder with the drag
handle or arrow buttons. Add local tracks from Tracks, an album or the player. A track appears once
per playlist. M3U8 paths are relative to the music folder. Skip unavailable songs during playback
and export, and keep them visible in the list.

Use themed modal forms for playlist names and deletion. Keep failed edits in the open form.
Keep Play and Add tracks labeled. Use named icon buttons for shuffle, playlist management
and track actions. Show a compact duration beside the track count. Put sync details behind
How sync works. The picker has searchable artwork rows, inline creation and a confirmation.

Each playlist has its own one-way sync switch, off by default. Show the configured server name,
pending changes, last success or error, and a retry button. Disabling sync preserves the remote copy.

## Discover

- Cache unambiguous artist portraits even when only some recommendations are available. Start with three suggested artists and the reason for each. The others open on request.
- Show large pictures only if at least one of the three has a stored picture. Otherwise use rows with a
  small disc.
- Show one "Because you listen to" group at a time. Each arrow names the artist that it moves to.
- Say what a click does before the user chooses an artist.
- Keep new releases from followed artists together, with their dates and song counts.

## Settings

Quality is a choice of cards: **Best**, **Balanced**, **Small** and **Custom**, each saying what it
gets. The picked card has an accent border beside its radio button. Values that match no preset show as
Custom. The ordered list and three aligned size limits show only under Custom. Keep each unit with its
input and stack the fields on phones. The verification mode and its description follow.

- Settings has four groups: **Downloads** (quality, verification, limits, torrents), **Library** (names,
  tags, lyrics, imports), **Automation** (tasks that run on their own, better files) and
  **Connections**. They are a list beside the page, and wrapping tabs above it where the page is too narrow
  for both.
- A Save bar shows only while something differs from what is saved, above the player, with the number
  of changes, **Discard** and **Save**, and why a Save did nothing. Moving between groups saves nothing and loses nothing. Each
  connection keeps its own **Save**. Leaving the page with changes asks first.
- Each automatic task says below it what it changes.
- Quality defaults to Balanced verification and limits of 100 MB per track, 15 MB per lossless minute and 3 MB per lossy minute. Show a warning when fingerprint identification is off. Show verification reasons in Downloads and allow listening in Quarantine.
- Show a saved key or password only as set, never its value.
- Put fields that few people change behind **More**.

## Behavior

- Manage → Library care → Damaged files shows progress for the single background file check.
- Keep the labels of busy buttons and announce progress to screen readers.
- Leave half a rem between adjacent tabs, including wrapped rows.
- Keep filters, buttons, and links usable by keyboard, with a visible focus outline.
- Library care places expandable History above the task preview.
- After an upgrade turns automatic tasks off, Library care says so above the tabs, with a link to
  Settings, until the user closes the note.
- Show errors on the page, never only behind a closed section.
- Show the ten newest undoable runs. Only the newest offers Undo.
- Show a progress bar only when the total size is known. Give its value in words as well.
- A song that is here has **Replace** and **Delete**, as labeled icons beside Add to playlist. **Delete** does not
  ask first: the file goes to the recycle bin and the page offers **Undo**.
- One player stays fixed at the viewport bottom across pages until the listener clears the queue.
  From left to right: cover, title, artist and album links; shuffle, previous, play or pause and next above
  the seek bar with elapsed and total time; the queue button with the number of songs to come, and
  volume. Previous starts a song again after its first 3 seconds.
  Next and Previous leave a paused player paused. Shuffle mixes the songs to come,
  and turning it off restores their order. It is colored while on, also after Shuffle on a playlist. A message of the player stands above it.
- The queue panel opens above the player, marks the playing song, and jumps, moves, removes or
  clears. Tab goes from its button into it. Escape closes it and returns focus to its button,
  unless a field or a dialog has the focus. When the last song goes, the page takes the focus. Song changes are announced politely.
- Below 760 px the player is a slim bar with the cover, title, artist, play or pause and next. The
  cover and names open Now playing, which fills the screen with every control and the queue. Escape
  or Close leaves it and returns focus to the bar, and so does the browser's Back. The page behind it
  does not scroll, and it stays open when the phone is turned.
- The lock screen and media keys show the title, artist, album and cover, and play, pause, go back
  and on, and seek, where the browser can.
- Play on an album, a playlist or a track list queues that list from the clicked song, and it plays on
  across pages. Missing songs are left out. The browser keeps the queue and the position, and after a
  reload the player is paused.
- A song that cannot play is skipped with a message that names it. Playback stops where it was when the
  server cannot be reached or three songs in a row fail. A clip or a file in quarantine
  plays alone and leaves the queue as it was.
