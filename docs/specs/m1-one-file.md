# M1: One song, one file

## Goal

Each recording has one file, unless the user asks for copies. Uncertain cases go to the user.

## Current code

- `catalogue::link_songs` and `home::elsewhere` compare only within one artist.
- `rules/songs.rs::same_recording` treats a shared ISRC or recording ID as the same song, whatever the
  lengths. Such tracks then count as owned.
- `jobs/downloads.rs::import` reads `has_file` again but acts on it only for import-folder files. It looks
  at one track, not the song. `moves::free_place` adds "(2)".
- `downloads::insert` and the index `download_active` allow one active download per track.
- `tidy::surplus` compares lengths, skips longer differences silently, and leaves copies on two albums
  unticked. Uncertain pairs share no `song_id`, so they never appear.
- `DownloadJob::examine` discards the AcoustID recording IDs. `verify_library` (`scan --verify`) looks up
  every unchecked file.
- `album.allow_copies` exists, but no page or route sets it.

## Requirements

Matching:

- **M1-R1** A new module in `src/library/` answers same, different or uncertain for two songs, with the
  evidence. `rules/songs.rs` and its tests stay. `link_songs`, downloads and Library care use the module.
- **M1-R2** An ISRC or recording ID means "same" only if both lengths are known and differ by at most 3 s.
  Otherwise the pair is uncertain.
- **M1-R3** Without a shared ID, "same" needs the same title key, performing artist (the track credit, not
  the album artist), guests and a length within 3 s, as today. The same title and length by another
  performer is at most uncertain.
- **M1-R4** Live, remix, acoustic, instrumental and re-recorded titles stay different from the plain title
  unless a fingerprint proves otherwise.
- **M1-R5** Candidates are found across all artists by ISRC, then recording ID, then title key and length,
  each through an index. The library is not loaded into memory. Stored `song_id` stays per artist.

Admission:

- **M1-R6** A download is not started for a song that is owned under M1-R5. Upgrade and Replace, which name
  the file that they replace, are allowed. Albums marked "keep copies" are exempt. An uncertain match is
  treated as today: completing an album leaves it out, the user can still ask for the song, and a file that
  arrives is imported and listed in the review.
- **M1-R7** Ownership is asked again immediately before a file is moved into the library, under one lock
  held for the check and the move. Import-folder imports do the same. Restore, Undo and applying plans take
  the lock but skip the ownership check, because the user asked for them. The occupied-path check still
  applies to them. An owned song goes to Quarantine with the owned file named. Nothing is deleted, and the
  download does not try another file.
- **M1-R17** A song that goes to Quarantine because it is owned (R7) or its name is occupied (R9) leaves
  the wanted list, so it is not downloaded and looked up again. **Import anyway** skips the ownership check
  but never the occupied-path check: on an occupied path it is refused with the reason, and the file stays.
- **M1-R8** At most one active download per song. A second request joins the first.
- **M1-R9** An occupied path never gets "(2)". A download or import goes to Quarantine with the reason. The
  import preview and the Rename plan mark the conflict and leave it unticked. Replacing a file with one of
  the same name works as today.

Fingerprints and review:

- **M1-R10** The AcoustID recording ID of each checked download is stored with its file, with the time of
  the check. A file with a stored check is not sent again, also after it moves, is retagged, is recycled or
  is restored. A request that got no answer is not a stored check. The check is cleared when the audio
  changes: a changed file whose format, sample rate, bit depth or length differs. Tags the app writes never
  clear it.
- **M1-R11** All AcoustID requests follow S-R4. The client holds one request in flight, starts at most 3 per
  second, and backs off on a rate-limit answer.
- **M1-R12** `scan --verify` decodes files and no longer sends them to AcoustID. A look-up of existing music
  happens only when the user starts it for the pair shown in the review.
- **M1-R13** Only uncertain pairs are fingerprinted, with ffmpeg in raw chromaprint form, and compared in
  the program with no request. One fingerprint runs at a time. The pair's result is stored and not computed
  again unless a file changes. A failed or weak comparison stays uncertain.
- **M1-R14** Library care gets a **Duplicates** review: both files side by side with path, quality, length,
  the evidence and a player, and **Keep this one** and **Keep both**. "Keep both" is remembered. "Keep this
  one" recycles the other, as a run that can be undone. Playlist entries follow M2-R23.
- **M1-R15** A copy is ticked in advance only if an ID and the length agree, or the fingerprint proves it.
  A copy on another release says which release would then have a gap. Automatic Surplus copies applies only
  ticked changes on the same track, as today; copies on two releases need the user.
- **M1-R16** The album page has a **Keep copies** switch that sets `allow_copies`. Turning it off deletes
  nothing.

## Acceptance

| Case | Given | When | Then | Level |
| --- | --- | --- | --- | --- |
| A1 | "Night Ferry" on an album, a single and a Various Artists compilation | all three are completed | one file | integration (`tests/downloads.rs`) |
| A2 | two downloads of one song on two tracks finishing together | both import | one file, one quarantined | integration |
| A3 | shared ISRC, 266 s and 144 s | compared | uncertain, not owned, unticked | unit |
| A4 | "Night Ferry (Live)" and "Night Ferry" | compared | different | unit |
| A5 | the target path holds another file | import | Quarantine; no "(2)" anywhere | integration |
| A6 | an uncertain pair, same audio re-encoded | Duplicates review | proved, and no request reached the stand-in | integration |
| A7 | a checked file | retag, recycle, restore, check | no second request | integration |
| A8 | a stand-in answering "busy" | two look-ups | never two in flight; the next waits | integration |
| A9 | `scan --verify` with AcoustID keys | runs | the stand-in sees nothing | integration |
| A10 | Keep this one, then Undo | in Library care | the recycled file is back | integration |
| A11 | a request log with keys set | any look-up fails | no key in the log | unit |
| A12 | both songs of a pair are in one playlist | Keep this one, then Undo | one entry, then both as before | integration |
| A13 | a wanted song that is quarantined as owned | the wanted job runs | no new download | integration |
| A14 | that file in Quarantine | Import anyway | imported, not quarantined again | integration |
| A15 | a quarantined file whose name is occupied | Import anyway | refused; both files unchanged | integration |
| A16 | a Restore and a download of one song, Restore first | both run | the download goes to Quarantine | integration |
| A18 | the same, download first, under another name | both run | Restore brings the file back; the pair is in Duplicates (PR 6) | integration |
| A17 | a checked file replaced by a recording of another length | scan, check | the stored check is gone; one request | integration |

## Out of scope

Looking up the whole library. Removing copies without a preview. Judging which of two different masters
sounds better. A song that a compilation then lacks in Plex: use Keep copies.

## Memory

One fingerprint at a time. Candidates come from indexed queries, in batches of 200. Only IDs, a verdict and
a score are stored, not fingerprints.

## Migration

Each entry arrives with its PR. None writes a music file or starts a download. Hooks follow S-R8.

- **027** (PR 1): a hook that relinks songs with M1-R2, with a frozen copy of the queries, and turns
  automatic Surplus copies off again (M2-R16). Entry 019 gets its own frozen copy in the same PR.
- **028** (PR 2): `track.title_key`, filled by its hook, and indexes on it and on `isrc` and
  `recording_mbid` without regard to case.
- **029** (PR 4): `acoustid_recording` and `acoustid_checked_at` on `file`, `download`, `quarantine` and
  `recycled`. Moves carry them along.
- **030** (PR 5): table `song_pair` (two file IDs, their size and time, verdict, evidence, user choice).
- **031** (PR 6): a hook that turns automatic Surplus copies off again.

## Rollback

Undo Duplicates runs first, then restore the copy of M2-R17.

## PRs (each base `main`, in this order)

1. Matching module and length rule (R1–R4).
2. Lookup across artists and admission checks (R5–R8, R17).
3. No "(2)" (R9).
4. AcoustID storage and limits (R10–R12).
5. Local fingerprint comparison (R13).
6. Duplicates review (R14, R15).
7. Keep copies switch (R16).
