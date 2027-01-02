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

- **M2-R1** The album stores its folder (`album.folder`) when its first file arrives, by scan, download or
  import. A folder named like "CD 2" or "Disc 2" stores its parent. With a `{disc}` field in a folder part
  of the template, the part above it is stored.
- **M2-R2** A new file of an album goes into the stored folder: downloads, torrents, quarantine and import
  folder alike. If the album has none, the folder of the album in its family with the most files is used,
  else the template. Albums marked "keep copies" never borrow a family folder.
- **M2-R3** No metadata refresh, rescan or edition change alters a stored folder. Only an accepted Rename
  changes it, for all files of the album at once. A Rename plan ticks or unticks a whole folder, and Undo
  restores the stored folder.
- **M2-R4** If the user moves all files of an album to one other folder, the next scan stores that folder.
- **M2-R5** Once an album in a family has files, it stays the edition to complete, unless the user switches.
  Order: user lock, then the member with the most files, then today's rule.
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
- **M2-R10** R7 to R9 apply to new and changed files. Existing albums that they would regroup are offered
  in the Merge preview, and are not regrouped by the upgrade. Track IDs survive, so playlists keep songs.

Merge and tags:

- **M2-R11** Merge editions moves the **whole** album into the chosen folder: every file of the other
  editions, including songs that the chosen edition does not list (extras). An extra keeps its disc and
  number unless another song holds them; then it follows the last song. It also gathers files of one album
  that lie in several folders. Lyrics and folder pictures move along. Albums marked "keep copies" stay.
- **M2-R12** A target path that is occupied leaves that change unticked, with a note. It gets no "(2)".
- **M2-R13** After Merge, Switch or Correct tags, all files in one folder have the same album, album artist,
  year and MusicBrainz release ID, or all have no release ID. Correct tags reports and fixes these,
  including a release ID that only some files have. It also covers albums that no provider lists, using the
  stored album.
- **M2-R14** One release ID is never written to two editions. `album.release_mbid` is set from the chosen
  release when known, else from the files when all that have one agree. It is unique. A clash leaves the
  second album without an ID, and the preview removes it from its files.
- **M2-R15** Tag changes record the old values, including removed IDs, and can be undone.

Safety of the upgrade:

- **M2-R16** The upgrade turns off automatic Merge, Surplus copies, Correct tags and Rename, and Library
  care says so once. Lyrics stays as set. Automatic Rename, if turned on again, never changes a stored
  folder. A later release that widens what an automatic task changes turns that task off again.
- **M2-R17** Before applying any new migration to an existing database, the program copies it to
  `backups/vibedigger-before-<version>.db`. The daily clean-up (`jobs/backup.rs`) does not remove it. If
  the copy fails, no migration runs.
- **M2-R18** No plan made before the upgrade can be applied. The migration deletes plans in `making` or
  `ready` without finished moves. A plan with finished moves becomes `done`, so that they can be undone,
  and its remaining changes are not applied.

After files move:

- **M2-R19** A new Library care task moves folders that hold only pictures (and hidden system files) into
  the recycle bin, after a preview. A folder with any other file, or that an album stores, is not listed.
  Restore puts the files back without indexing them as songs, which `Kind::Restore` would do today.
- **M2-R20** Plex is asked to rescan both the old and new folders, and then to drop tracks whose files are
  gone (a new `MediaServer` method). The second request is sent only if the last scan succeeded and no file
  is known as missing, so that an offline disk loses nothing. Confirm the Plex endpoints against its
  documentation, and test them against a stand-in.
- **M2-R21** After that, the run shows how many Plex albums each changed folder has, and names those that
  do not have exactly one.

## Acceptance

| Case | Given | When | Then | Level |
| --- | --- | --- | --- | --- |
| A1 | owned songs of "Harbour Lights" (1998) | the provider now says 1999 and one song downloads | it lands in the 1998 folder | integration |
| A2 | the same, and a deluxe edition appears | refresh and rescan | every path is unchanged, the edition is unchanged, the notice shows | integration |
| A3 | a folder with three artists, one title, no album artist | scan | one album by Various Artists | integration |
| A4 | "CD 1" and "CD 2" folders | scan | one album with two discs | integration |
| A5 | two editions in two folders, one unique song in the old one | Merge, apply, then Undo | one folder with all songs; then the old paths and tags | integration |
| A6 | one file with a release ID, one without | Correct tags, apply | same tags in both | integration |
| A7 | two editions carrying one release ID | Correct tags, apply | the ID is on one edition only | integration |
| A8 | a ready Merge plan and all automatic tasks on, old schema | upgrade, scan | no file changed, the plan is gone | integration |
| A9 | a database at `user_version` 19, and one at 20 | open | both migrate; a backup exists | unit (`db`) |
| A10 | a folder with only `cover.jpg`, one with a booklet | clean-up, apply, restore | only the first is moved, and it comes back | integration |
| A11 | a missing file in the library | a Merge is applied | Plex gets rescans but no drop request | integration |
| A12 | the target name is taken | Merge preview | the change is unticked with a reason | integration |

## Out of scope

Duplicate detection across artists (M1). Renaming folders that are merely out of date. Rating and play
count transfer in Plex: try one artist first and compare. Jellyfin and Navidrome.

## Memory

Plans stay in `plan_change` and are read in batches of `BATCH` (200), one album at a time. Limits in the
README. `measure.py` must still make and read 100,000 rename changes within 100 MB.

## Migration

Entry 20 is empty (README). Each entry arrives with the PR that needs it. None writes a music file.

- **021** (PR 1): a hook that applies M2-R16 and M2-R18.
- **022** (PR 2): `album.folder` and its index. The hook fills it only where all present files of an album
  lie in one folder. Split albums keep it empty until Merge is applied.
- **023** (PR 4): `album.release_mbid` with a partial unique index.
- **024** (PR 7): rebuilds `plan` so that `task` allows `folders`, keeping all rows.

## Rollback

Undo runs in Library care first. Then stop the program, restore the backup of M2-R17, and start the older
release. Tags changed by new downloads stay.

## PRs (each base `main`, in this order)

1. Backup before migration, empty entry 20, old plans and automatic tasks (R16–R18).
2. Stored folder and kept edition (R1–R5, R12 for Rename).
3. Filing by folder and edition words (R7–R10).
4. Same tags and release ID, with undo (R13–R15).
5. Whole-album Merge (R11, R12).
6. Switch edition (R6).
7. Picture-only folders (R19).
8. Plex rescan, drop and count (R20, R21).
