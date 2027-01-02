# M5: Settings and playlists

## Goal

A new user can connect slskd and pick a quality without the guide. Settings and Playlists work at phone
width with a keyboard only.

## Current code

- `pages/Settings.svelte` has the tabs Quality, Library, Torrents and Connections. Save is at the bottom and
  nothing shows unsaved changes. Automatic tasks are at the end of Library.
- `lib/Connections.svelte` saves each service. The answer says whether it responds
  (`connections.rs::answer_of`), but there is no way to test without saving. Plex and AcoustID are set in
  the settings file only.
- `preferences.rs` holds an ordered `targets` list, `good_enough` and three size limits.
- `pages/Playlists.svelte` rows have no cover, do not mark the playing song, and show a handle, up, down
  and remove.

## Requirements

Settings:

- **M5-R1** Four groups: Downloads (quality, verification, limits, torrent options), Library (names, tags,
  lyrics, import wishes), Automation (automatic tasks and "look for better files"), Connections.
- **M5-R2** Three quality presets, named with the targets of `rules/quality.rs::default_targets`. Balanced and
  Small keep today's size limits (100 MB per file, lossless 15 and lossy 3 MB per minute). Best has its
  own, because 24-bit 192 kHz stereo is 69 MB per minute uncompressed: 500 MB per file, lossless 50 and
  lossy 3 MB per minute. Best's card text shows these limits.
  - **Best:** the four `FLAC 24-bit, …` targets, `FLAC 16-bit`, `MP3 320`. Good enough: `FLAC 24-bit,
    44.1 kHz`, so any 24-bit FLAC.
  - **Balanced:** exactly `Preferences::default()` (good enough: `FLAC 16-bit`). Its card describes that.
  - **Small:** `MP3 320`, `MP3 256`. Good enough: `MP3 320`.

  A preset sets `targets`, `good_enough` and the limits. The ordered list and limits are under **Custom**.
  Values that match no preset show as Custom and are not changed by opening the page.
- **M5-R3** A Save bar appears only when something changed, with **Save** and **Discard**. Leaving the page
  with changes asks first. Nothing is saved by moving between groups.
- **M5-R4** Each connection shows its state: not set up, set up, or the problem that `GET /api/connections`
  reports. A saved key shows only as set. AcoustID shows only whether its keys are set.
  `GET /api/connections` therefore also returns `plex` and `acoustid`, two booleans which only say whether
  each is set up and never expose a key or an address.
- **M5-R5** A **Test** button per editable service, and one for Plex, uses a new
  `POST /api/connections/{service}/test`. For an editable service it checks the values in the form, under
  the rule of saving: a saved secret is never sent to a new address. For Plex it makes a read-only request
  with the configured settings. It changes nothing and answers with the text of `answer_of`. AcoustID has
  no Test.
- **M5-R6** Turning on an automatic task says what it will change.

Playlists:

- **M5-R7** Compact rows with a cover from `/api/albums/{id}/cover`, title, artist and length. The playing
  song is marked by text or icon, not by color alone.
- **M5-R8** Drag to reorder. Move up, Move down and Remove are in one menu per row that works by keyboard
  and closes with Escape, returning focus.
- **M5-R9** Play, Shuffle and Add songs stay visible. Rename, Duplicate, Export, Delete and Plex sync are in
  one menu. The sync state stays visible when sync is on. How sync behaves does not change.
- **M5-R10** Both pages work at 375 px with a keyboard only, in all three themes. `DESIGN.md` changes in the
  same commit. `docs/user-guide.md` no longer says that there are no playlists.

## Acceptance

| Case | Given | When | Then | Level |
| --- | --- | --- | --- | --- |
| A1 | saved default preferences | open Downloads | Balanced is selected, no Save bar | web unit |
| A2 | a reordered list | open | Custom; saving without changes is not offered | web unit |
| A3 | pick Small, then Discard | Downloads | the stored values are shown and unchanged | web unit |
| A4 | changed, then navigate away | leave | a question; cancel stays | manual |
| A5 | a stand-in slskd | Test | its answer, and settings unchanged | integration |
| A6 | no password and open to others | Test | refused | integration |
| A10 | a saved key, a new address in the form, no key | Test | refused; no request carries the key | integration |
| A11 | Plex configured, a stand-in | Test | its answer from a read-only request | integration |
| A7 | a new install | connect slskd and pick a preset | done without the guide | manual |
| A8 | a playlist, keyboard only at 375 px | reorder and remove | works; focus stays on the row | manual |
| A9 | a song of the list is playing | view | it is marked | manual |

Web unit tests use the runner from M4.

## Out of scope

Editing Plex or AcoustID keys in the app. New settings. Smart playlists, import of playlist files, two-way
sync.

## Memory

No new server state. Rows load images lazily.

## Migration

None. Presets are not stored; they are recognised from the values.

## Rollback

Revert. Preferences keep the same shape.

## PRs (each base `main`)

1. Groups, Save bar and Discard (R1, R3, R6).
2. Quality presets (R2).
3. Connection state and Test (R4, R5).
4. Playlist rows and menus (R7–R9).
5. Guide and design text (R10).

M5 starts after M4, whose queue marks the playing song. Before merge, check PRs 1–4 against
[mockup-settings.png](mockups/mockup-settings.png) and
[mockup-playlist-and-player.png](mockups/mockup-playlist-and-player.png). Where they differ, this spec wins:
there is no **Add key** for AcoustID, and "Look for better files" is in Automation.
