# M0: Measure the library

## Goal

`vibedigger preview` prints the counts that show whether albums and songs are consistent, so that the same
check can be repeated after each milestone. It changes nothing.

## Current code

`library/preview.rs::report` opens the database read-only, relinks songs in a temporary table, and prints
one JSON object per artist. Its `local` part covers only albums that no provider lists. It does not look at
folders. `main.rs::run_preview` passes a function that reads a file's tags.

## Requirements

- **M0-R1** After the per-artist lines, the report prints one `summary` object with the counts of M0-R2.
  The existing lines keep their fields.
- **M0-R2** The summary counts, each with a list of the affected albums or files: audio files; album
  folders; files known as missing; songs that have files on two or more albums (an ISRC or recording ID
  **and** lengths within 3 s, or the same title, main artist and length); the subset of these under two
  album artists; files whose name ends in " (N)"; albums with audio in more than one folder (disc folders
  count as one); folders with pictures and no audio; owned albums with no cover address.
- **M0-R3** For each folder whose files disagree in album, album artist, year or MusicBrainz release ID,
  the report lists the tag, each value and the number of files with it. A file without the value counts as
  its own value. It also lists release IDs that appear in more than one folder. A file that cannot be read
  is listed under `unreadable_files` and is in neither list, because nothing is known about its tags.
  With `--no-tags` no music file is opened: the artist lines have no `local` field, and the summary has
  none of these entries. Any other option is refused.
- **M0-R4** With `--plex`, the report also lists, for each folder, the number of Plex albums that its
  tracks belong to, and the Plex tracks whose file does not exist. Only GET requests are made. This needs a
  new read method on `contracts::MediaServer`, implemented in `providers/plex.rs`. Without `--plex`, or
  with no server set up, no request is made.
- **M0-R5** The report works on a database from any released version and never writes to it, as today.
- **M0-R6** Plex answers are read in pages. Memory stays under 100 MB with 100,000 songs.
- **M0-R7** CI fails when `tools/memory/measure.py` is over a limit. Today no CI job runs it.

## Acceptance

| Case | Given | When | Then | Level |
| --- | --- | --- | --- | --- |
| A1 | "Harbour Lights" by The Paper Lanterns, one song in a second folder | preview runs | it is listed under "more than one folder" | integration (`tests/preview.rs`) |
| A2 | one folder where one file has no release ID | preview runs | the folder is listed with both values and counts | integration |
| A3 | two files sharing an ISRC, lengths 266 s and 144 s | preview runs | they are not counted as owned twice | integration |
| A4 | any database, `user_version` 18 or later | preview runs | the file's bytes are unchanged | integration |
| A5 | a stand-in Plex with two albums in one folder and one vanished file | preview `--plex` | both are listed, and the stand-in saw only GETs | integration |
| A6 | no `--plex` | preview runs | the stand-in saw nothing | integration |

## Out of scope

Fixing anything. A web page for the report. Comparing with other media servers.

Finding the cause of albums that Plex splits although their tags agree. M0-R3 and M0-R4 show the
evidence. The cause is proved only when a change makes the split go away.

## Memory

Read files in batches, ordered by path, and keep per folder only the distinct tag values. Do not hold all
paths or tags at once.

## Migration

None.

## Rollback

Revert the PR. Nothing is stored.

## PRs (each base `main`)

1. Counts from the database and folders (R1, R2, R5).
2. Tag disagreement per folder (R3).
3. Plex comparison (R4, R6).
4. Memory check in CI (R7), the one ffmpeg slot in `library/measure.rs` and the check of the app with ffmpeg
   in the built image (S-R7).
