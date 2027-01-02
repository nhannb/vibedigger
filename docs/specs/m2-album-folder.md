# M2: One album, one folder

## Goal

An album keeps one folder and one set of album tags, whatever the services say later. Plex shows one album
for each folder.

## Current code

- `library/sheet.rs::Sheet::path` builds each file's path from `album.title` and `album.release_date`.
  `catalogue::update` overwrites both from the provider, so a new song can get a new folder.
- `catalogue::choose_targets` / `target` picks the edition to complete. Only `edition_locked` holds it.
- `library/index.rs::find_or_add_album` files by artist and title. The artist is the album artist tag, else
  the track artist, so a compilation without an album artist becomes one album per artist.
- `library/tidy.rs::plan_merges` moves only songs that the chosen edition also lists and lacks.
- `sheet::fill_in` removes MusicBrainz release IDs from imported files. The database stores no release ID
  (a MusicBrainz `album.source_id` is a release **group**), and `Sheet::differences` never compares one.
- `jobs/tidy.rs::run_automatic` applies plans that were turned on in Settings after every scan.

## Requirements

Folder and edition:

- **M2-R1** When an album's first file arrives, by scan, download or import, the album stores its folder
  (table `album_folder`, `album.folder_id`). A folder named like "CD 2" or "Disc 2" stores its parent. With
  a `{disc}` field in a folder part of the template, the part above it is stored. When a folder is first
  stored, it must not be the music root and all its songs must belong to this album or its family. A song
  of another album that arrives later does not remove the stored folder. Library care reports it, and
  Correct tags leaves that file alone.
- **M2-R2** A new file of an album goes into the stored folder: downloads, torrents, quarantine and import
  folder alike. If the album has none and its files lie in several folders that R1 allows, the one with the
  most of them is used. An album without files borrows the folder of the album in its family with the most
  files, else uses the template. Albums marked "keep copies" never borrow a family folder.
- **M2-R22** A file that enters a stored folder gets the album title, album artist, year and MusicBrainz
  release ID (or none) of the files there, not those of the live album row. The folder stores these four
  values, so a borrowed folder brings its tags along. A folder without them, as after the upgrade, takes
  what most of its files say before the next file enters. An accepted Correct tags, Merge or Switch changes
  them. So does a scan, when all the album's files in the folder agree on a new value, as after a retag
  elsewhere. Correct tags offers a service's new values for a whole folder at once.
- **M2-R3** No metadata refresh, rescan or edition change alters a stored folder. Only an accepted Rename
  changes it, for all files of the album at once. Rename builds the folder name from the stored values of
  M2-R22, so a service's new year alone moves nothing. Where the files have no year, it keeps the year that
  the folder name already has. A Rename plan ticks or unticks a whole folder, and Undo restores the stored
  folder.
  Rename never moves a file into a folder that another album holds, comparing names as a case-insensitive,
  Unicode-normalising disk would. A new file whose template folder is held gets a number on the folder
  name. A template without `{album}` in a folder part has no album folders, and is not checked.
- **M2-R4** If the user moves all files of an album to one other folder, the next scan stores that folder.
- **M2-R5** Once an album in a family has files, it stays the edition to complete, unless the user switches.
  Order: user lock; then the **listed** member with the most files; an unlisted member only if the family
  has no listed one, since missing songs are found from a listed release; then today's rule.
- **M2-R6** The album page says "A fuller edition exists" when today's rule would pick an edition with more
  songs. **Switch** shows a preview for the whole album: songs, tags, and which songs become extras. The
  folder stays. Accepting it locks the new edition. It can be undone.

Filing:

- **M2-R7** Files without an album artist that share a folder and album title, with at least three main
  artists, or two with the compilation flag, are filed as one album by Various Artists.
- **M2-R8** Disc folders and a "(Disc N)" or "(CD N)" title suffix mean one album with disc numbers.
- **M2-R9** Regional and complete edition words ("Japanese Edition", "UK Version", "Complete Edition")
  join a family. The words live in `src/library/`, not in `rules/editions.rs`, whose `family_key` is
  checked against recorded answers.
- **M2-R10** R7 to R9 apply only to files that are not yet in the library. Existing albums that they would
  regroup are offered in the Merge preview, and are not regrouped by the upgrade.
- **M2-R24** A changed file keeps its track and album unless its own title, album or album artist tag names
  neither what is stored for the track and album nor the folder's values of M2-R22. Tags are compared by the
  existing title and name keys (`song_key`, `name_key`), and an absent tag never counts as a difference. If
  the file moves to another track, its playlist entries move with it (M2-R23).

Merge and tags:

- **M2-R11** Merge editions moves the **whole** album into the chosen folder: every file of the other
  editions, including songs that the chosen edition does not list (extras). An extra keeps its disc and
  number unless another song holds them; then it follows the last song. It also gathers files of one album
  that lie in several folders. Lyrics and folder pictures move along (M2-R25). Albums marked "keep copies"
  stay.
- **M2-R23** Playlist entries follow the file and keep their position. If the kept song is already in that
  playlist, the two entries merge into the kept one. The run records the old entries. Undo restores only the
  entries that the run changed and that were not edited since. `index::remove_empty`,
  `catalogue::store_songs`, `catalogue::store_releases` and `people::resolve_overlaps` keep a track, and its
  album, that a playlist, an undoable run or the recycle bin refers to. A track that is kept only for a
  playlist, and that no service lists, does not count as a missing song.
- **M2-R25** Rename and Merge take a folder's pictures along when all its songs leave for one folder. Each
  picture is a change of kind `picture`, and Undo puts it back.
- **M2-R12** A target path that is occupied leaves that change unticked, with a note. It gets no "(2)".
- **M2-R13** After Merge, Switch or Correct tags, all files in one folder have the same album, album artist,
  year and MusicBrainz release ID, or all have no release ID. Correct tags reports and fixes these,
  including a release ID that only some files have. It also covers albums that no provider lists, using the
  stored album. Folders that are not stored, and another album's files in a stored one (M2-R1), are left out.
- **M2-R14** One release ID is never written into two folders. It is a value of the folder (M2-R22), so
  editions that share a borrowed folder share it. It is set from the chosen release when known, else from
  the files when all that have one agree. It is unique. A clash leaves the second folder without an ID,
  and the preview removes it from its files.
- **M2-R15** Tag changes record the old values, including removed IDs, and can be undone.

Safety of the upgrade:

- **M2-R16** The upgrade turns off automatic Merge, Surplus copies, Correct tags and Rename. Library care
  says so once, and so does the changelog. Lyrics stays as set. Automatic Rename, if turned on again, never
  changes a stored folder. Every later PR that widens what an automatic task changes adds a migration entry
  that turns that task off again.
- **M2-R17** Before applying new migrations to an existing database, the program copies it to
  `backups/before-schema-<from>-to-<to>.db`. Each upgrade attempt writes a fresh copy under a temporary
  name, and replaces the copy of that name only when the new one is complete. A new database gets no copy.
  The daily clean-up does not remove these copies. If copying fails, no migration runs.
- **M2-R18** No plan made before the upgrade can be applied. The migration takes plans in `making`, `ready`
  and `applying` (`tidy::recover` would turn the last into `ready`). A plan with a move that is `done` or
  `planned` becomes `done`, its remaining changes `skipped`, so that it can be undone. Every other one is
  deleted: its `plan_change` rows explicitly, since foreign keys are off during migrations, and
  `file_op.batch` is cleared for it, since a new plan can get its number. The entry runs
  `foreign_key_check()`.

After files move:

- **M2-R19** A new Library care task moves folders that hold only pictures (and hidden system files) into
  the recycle bin, after a preview. A folder with any other file, or that is stored, is not listed.
  `plan_change.kind` and `recycled.kind` are `song` or `picture`. A picture change has `file_id` 0 and no
  track. A picture's move has no `file_id`, and finishing it, also after a crash, writes the `recycled` row
  from the move. Restore only moves a picture back and never indexes it as a song.
- **M2-R20** Plex is asked to rescan both the old and new folders. Only after Plex reports that this scan
  ended, the program lists Plex's tracks without a file. It asks Plex to drop them only if every one of
  them is a file that this run moved or recycled, the last library scan succeeded and no file is known as
  missing. Otherwise it lists them to the user and sends nothing. The new `MediaServer` methods are
  confirmed against Plex's documentation and tested against a stand-in.
- **M2-R21** After that, the run shows how many Plex albums each changed folder has, and names those that
  do not have exactly one.

## Acceptance

| Case | Given | When | Then | Level |
| --- | --- | --- | --- | --- |
| A1 | owned songs of "Harbour Lights" (1998) | the provider now says 1999 and one song downloads | it lands in the 1998 folder, with the year and release ID of its neighbours | integration |
| A2 | the same, and a deluxe edition appears | refresh and rescan | every path is unchanged, the edition is unchanged, the notice shows | integration |
| A3 | a folder with three artists, one title, no album artist | scan | one album by Various Artists | integration |
| A4 | "CD 1" and "CD 2" folders | scan | one album with two discs | integration |
| A5 | two editions in two folders, one unique song in the old one | Merge, apply, then Undo | one folder with all songs; then the old paths and tags | integration |
| A6 | one file with a release ID, one without | Correct tags, apply | same tags in both | integration |
| A7 | two editions carrying one release ID | Correct tags, apply | the ID is on one edition only | integration |
| A8 | ready, applying and half-made plans, all automatic tasks on, old schema | upgrade, scan, new preview | no file changed; the new plan holds no old change | integration |
| A9 | databases at `user_version` 18, 19 and 20 with artists, songs, files and playlists | open | all migrate; a backup exists | unit (`db`) |
| A10 | a folder with only `cover.jpg`, one with a booklet | clean-up, apply, restore | only the first is moved, and it comes back | integration |
| A11 | a missing file in the library | a Merge is applied | Plex gets rescans but no drop request | integration |
| A12 | the target name is taken | Merge preview | the change is unticked with a reason | integration |
| A13 | songs of two editions in one playlist | Merge, scan with a changed file, Undo | entries follow, then are as before | integration |
| A14 | a playlist song in a compilation filed per artist | its genre tag changes, scan | same track, still in the playlist | integration |
| A15 | a "Singles" folder shared by two albums | download for one, Correct tags | template path; other files untouched | integration |
| A16 | an album without files whose sister's folder says 1998 | one of its songs downloads | that folder and its tags | integration |
| A17 | a backup from one migration | a second migration, same app version; a retry after a failure | both start; a fresh, complete copy each time | unit (`db`) |
| A18 | automatic Merge turned on again after PR 1 | upgrade to PR 5, scan | Merge is off, no file moved | integration |
| A19 | a folder that cannot be read | Merge is applied | Plex gets rescans but no drop request | integration |
| A20 | a crash after a picture moved, before the database | start, Restore | it is in the bin, comes back, is no song | integration |
| A21 | an album folder with a booklet image | Rename, then Undo | the image goes and comes back | integration |
| A22 | another album's file is put into a stored folder | scan, download, Correct tags | same folder, same tags; the file is reported and unchanged | integration |
| A23 | a Merge was applied | the service drops the old edition, refresh, Undo | files, album and playlist entries are back | integration |

## Out of scope

Duplicate detection across artists (M1). Renaming folders that are merely out of date. Rating and play
count transfer in Plex: try one artist first and compare. Jellyfin and Navidrome.

## Memory

Plans stay in `plan_change` and are read in batches of `BATCH` (200), one album at a time. Limits in the
README. `measure.py` must still make and read 100,000 rename changes within 100 MB.

## Migration

Entry 20 is empty (README). Each entry arrives with the PR that needs it. None writes a music file.

- **021** (PR 1): a hook that applies M2-R16 and M2-R18.
- **022** (PR 2): table `album_folder` (unique path, the four values of M2-R22, release ID unique where
  set), `album.folder_id`, `plan_change.kind`, `recycled.kind`, and `plan_change.is_blocked`, `folder_id`,
  `folder_from` and `folder_to` (to tick a folder as one and to hold back what cannot be made). The hook
  stores the path only where all present files of an album lie in one folder that M2-R1 allows, and stores
  none if the template has no folder per album. Split albums get it from Merge. It turns automatic Correct
  tags off again, and stops the plans made before it as 021 does (M2-R18).
- **023** (PR 3): table `plan_playlist` for M2-R23, and a hook that turns automatic Merge off again.
- **024** (PR 4): the same for Correct tags.
- **025** (PR 5): a hook that turns automatic Merge off again.
- **026** (PR 7): rebuilds `plan` so that `task` allows `folders`, keeping all rows and their changes.

## Rollback

Undo runs in Library care first. Then stop the program, restore the copy of M2-R17, and start the older
release. Tags changed by new downloads stay.

## PRs (each base `main`, in this order)

1. Backup before migration, empty entry 20, old plans and automatic tasks (R16–R18).
2. Stored folder, its tags and kept edition (R1–R5, R22, R12 and R25 for Rename).
3. Filing by folder and edition words, changed files, playlists (R7–R10, R23, R24).
4. Same tags and release ID, with undo (R13–R15).
5. Whole-album Merge (R11, R12, R25).
6. Switch edition (R6).
7. Picture-only folders (R19).
8. Plex rescan, drop and count (R20, R21).
