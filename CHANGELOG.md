# Changelog

## [Unreleased]

- Show an album's `folder.jpg`, `cover.png` or `folder.png`, and the cover inside its song files,
  when it has no online cover.
- `vibedigger preview` ends with a summary of counts that show whether albums and songs are
  consistent, such as albums in several folders and songs owned twice.
- Each album keeps its folder. New downloads and imports go into it, with the album title, album
  artist, year and MusicBrainz release ID of the files that are there, not what the services say by
  then. The upgrade stores the folder of each album whose files are all in one folder of its own, and
  changes no file.
- A folder that another album has is never shared by chance: a new album that the template would put
  there gets a number on its folder, and **Rename files** leaves its files unticked.
- The upgrade turns automatic **Correct tags** off, and drops lists that were not applied yet.
- An edition that you have files of stays the one to complete, unless you choose another.
- **Rename files** ticks the files of one album folder together, takes the folder's pictures along
  when all its songs leave, and no longer adds `(2)` to a taken name. Such a file is left unticked.
  When it runs on its own, it renames inside a stored folder and never moves it.
- The upgrade turns off the automatic library tasks Merge editions, Surplus copies, Correct tags and
  Rename files, so that nothing changes your files by itself. Library care says so once. Lyrics stays
  as you set it. Turn the others on again in Settings.
- Lists that a library task made before the upgrade can no longer be applied. Runs that moved files
  stay in History, and can be undone.
- Before an upgrade changes the database, vibedigger copies it to the `backups` folder. If the copy
  fails, the upgrade does not start.
- Play an album, playlist or track list from any song, with a queue to reorder, its own controls and
  covers. The queue and position stay after a reload.
- Use a Now playing view on a phone, and the lock screen and media keys.

## [0.4.2]

- Browse artists, albums and tracks from one Library search, with aligned artwork,
  quieter album links and a remembered grid or list view.
- Open Add music directly and switch between Find music and Import files without losing a search.
- Create, rename, copy and delete playlists in themed dialogs.
- Widen the sidebar and align navigation, search fields and controls across themes.
- Group featured credits under the lead artist and improve matching across releases.
- Verify indexed audio during a one-shot scan.

## [0.4.1]

- Load suggested artist portraits even when some recommendations fail.
- Show the running version in the sidebar on every page.
- Align download limits with their units and clarify verification modes.
- Simplify playlist controls, track actions and sync status. Search playlists by name and
  create a playlist directly in the picker.

## [0.4.0]

- Create and play playlists, export M3U8 and opt individual lists into one-way Plex sync.
- Keep playback controls at the bottom and show the running version on the homepage.
- Search tracks with inline filters, load suggested artist portraits in the background and
  find damaged files in Library care.
- Review uncertain downloads in Quarantine, see fingerprint results and configure size limits.
  Balanced verification is the default. Without fingerprint keys, new downloads need review.

## [0.3.0]

This release improves music library browsing, playback, maintenance, and metadata reliability.

### Added

- Local music search by title, artist, album, or year.
- Persistent compact music player across pages.
- Dedicated Manage page for library maintenance and damaged file checks.

### Changed

- Group album editions and display the most complete edition.
- Recover missing album artwork and preserve guest artist credits.
- Simplify library navigation and unify maintenance history.
- Display the ten most recent maintenance runs, with newest-first undo.
- Align album card designs across Library and Add Music.
- Reduce unnecessary image processing on library pages.
- Improve tab spacing and visual consistency.

### Fixed

- Prevent conflicting release identifiers from following imported tracks into Plex.
- Wait for music folders to settle before requesting Plex library scans.
- Correct candidate enumeration during download cleanup.

[0.3.0]: https://github.com/nhannb/vibedigger/pull/50