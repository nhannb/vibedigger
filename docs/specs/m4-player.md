# M4: A real player

## Goal

An album plays from start to end, with covers, a queue and the controls of a phone or keyboard.

## Current code

- `lib/Player.svelte` is one `<audio controls>` with a title, Next for playlists, Add to playlist and Stop.
- `lib/player.svelte.ts` holds one `current` item with a `next()` function. Nothing survives a reload.
- `pages/Album.svelte::play` sets no `next`, so an album stops after one song. Missing songs play a clip
  from `/api/tracks/{id}/clip`. `Downloads.svelte` plays quarantined files.
- Audio comes from `GET /api/files/{id}/audio`, which supports ranges.

## Requirements

- **M4-R1** Own controls over one `<audio>` element: cover, title, artist and album as links, previous,
  play/pause, next, seek with elapsed and total time, volume. Previous restarts a song after its first 3 s.
- **M4-R2** Only additive API fields: `album_id` and `artist_id` on playlist songs (`web/playlists.rs`), and
  `artist_id` and `file_id` on track results, with an `id` filter for one track (`web/library.rs`). Covers
  come from `/api/albums/{id}/cover`.
- **M4-R3** Play on an album, a playlist or a track list fills the queue from that point, in order. Shuffle
  fills it in random order. Missing songs are left out of the queue.
- **M4-R4** A queue panel lists the songs, marks the playing one, jumps on click, removes and reorders with
  buttons usable by keyboard, and clears. Escape closes it, except from a text field or a dialog, which
  keep the key for themselves.
- **M4-R5** Queue, position in it, time and volume survive a reload, kept in the browser. After a reload it
  is paused. Unreadable stored data is dropped.
- **M4-R6** Media Session gives title, artist, album and cover to the lock screen, and handles play, pause,
  previous, next and seek. Without the API the player works as before.
- **M4-R7** A file that the browser cannot play, or that is gone, is skipped with a message naming it.
  Playback stops when the server cannot be reached, after three failures in a row, or when every song in
  the queue fails, and stays at the first song that failed. No conversion on the server and no audio
  library.
- **M4-R8** Under 760 px the player is a slim bar that opens a Now playing view. The view closes with
  Escape and returns focus. Controls are at least 44 px high. The bar does not cover page content.
- **M4-R9** A clip or quarantine preview plays as a single item and does not overwrite the stored queue.
- **M4-R10** All three themes work, with variables only. `DESIGN.md` changes in the same commit.
- **M4-R11** Every control has a name for screen readers. Song changes are announced politely.

## Acceptance

The repository has no web test runner. Queue logic lives in plain `.ts` files and is tested with Node's
built-in runner (`node --test`, no new dependency), run in CI. The rest is a manual checklist in the PR.

| Case | Given | When | Then | Level |
| --- | --- | --- | --- | --- |
| A1 | "Harbour Lights" with three local songs | Play on song 2 | 2 and 3 play, previous goes to 1 | web unit |
| A2 | a queue at song 2 | reload | same queue and song, paused | web unit, manual |
| A3 | damaged stored data | load | empty queue, no error | web unit |
| A4 | a song that fails to load | playback | message, next song | web unit, manual |
| A5 | all songs fail | playback | stops once | web unit |
| A6 | a phone | lock the screen | cover and controls work | manual |
| A7 | 375 px wide, keyboard only | open and close Now playing | focus returns | manual |
| A8 | playlist songs and track search | API | the ids are present | integration |

## Out of scope

Gapless playback, crossfade, ReplayGain in the browser, transcoding, play counts, casting, a queue shared
between devices.

## Memory

The server's limits do not change: playing streams the file. The browser keeps ids and short texts, and at
most 1,000 songs in the queue.

## Migration

None.

## Rollback

Revert. Stored browser data is ignored by the old player.

## PRs (each base `main`)

1. API fields and web test runner (R2, A8).
2. Queue logic and storage (R3, R5, R7, R9).
3. Player controls and queue panel (R1, R4, R10, R11).
4. Phone view and Media Session (R6, R8).

Before merge, check the player and queue against
[mockup-playlist-and-player.png](mockups/mockup-playlist-and-player.png).
