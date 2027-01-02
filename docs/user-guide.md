# User guide

This guide explains how to install, configure, and use vibedigger. For background, see
[Concepts](concepts.md).

## What vibedigger does

- Shows which albums and songs of an artist you have, and which you are missing.
- Downloads missing songs one at a time.
- [Checks each file](#how-vibedigger-checks-a-file) before it enters your library.
- Imports your own files, and lists proposed changes before it renames, retags, or removes anything.

It does not play video or stream to mobile apps. The play button on an album page is for checking a
song. Use a media server to listen.

### Opinionated by design

vibedigger makes some choices for you, so that there is less to configure.

- **It does one job.** It completes and tidies a music library. It is not a media server.
- **One copy of each song is enough.** A song that you have on another edition is not downloaded again.
- **The most complete edition wins.** You can pick another on the album page.
- **A download must pass its checks** before it enters your library.
- **You approve changes to your files.** Automatic tasks are off until you turn them on.
- **No plugins and no playlists.** Fewer parts mean less to set up and maintain.

## Compare with beets

[beets](https://github.com/beetbox/beets) is a mature and respected tool for organizing and tagging
music. The two tools do different jobs. This table is based on the beets README and plugin list on
25 December 2026.

| Feature | vibedigger | beets |
| --- | --- | --- |
| How you use it | Web pages | Command line, with a configuration file |
| Downloads missing songs | Yes | No. A plugin lists them. |
| Long history of use with real libraries | No | Yes |
| Uses Discogs for metadata | For imports only, with a token. Not tested with the real service. | Yes, with a plugin |
| Writes genre and ReplayGain tags | Optional, for new songs. Artist genres and per-song gain only. | Yes, with plugins |
| Converts audio files to other formats | No | Yes, with a plugin |
| Manages playlists | No | Yes, with plugins |
| Notifies Jellyfin or Navidrome of new songs | No | Yes, with plugins |
| Can be extended with plugins or scripts | No | Yes |
| Ready to install on ARM processors | No | Yes |

- Use **beets** if accurate tags matter most to you and you are comfortable with a command line.
- Use **vibedigger** if you want to complete your albums from a web page, with little to configure.

## Before you begin

You need:

- An x86-64 computer with Docker and Docker Compose.
- A folder for your data on one disk, for example `/srv/data`.
- A Soulseek account, or Prowlarr and qBittorrent, if you want downloads.

User 1000 must be able to write to the data and configuration folders. To use a different user, set
`user:` in the Compose file.

## Install with Docker Compose

1. Create the music and downloads folders below one folder on one disk, for example
   `/srv/data/music` and `/srv/data/downloads`. If they are on separate mounts, each import copies the
   file instead of moving it, which is slow.
2. Copy [compose.example.yaml](../compose.example.yaml) to `compose.yaml`. It defines slskd,
   vibedigger, Plex, and, optionally, Prowlarr and qBittorrent. Change the folder paths, and remove any
   service that you already run.
3. Create a `.env` file with your passwords and keys. The comments at the top of the Compose file list
   each value.
4. Start the services:

   ```sh
   docker compose up -d
   ```

5. Check the configuration. This command tests the folders, ffmpeg, and each service, and reports
   problems:

   ```sh
   docker compose exec vibedigger vibedigger check
   ```

6. Open port 8077 in a browser. If prompted, enter your vibedigger password.

The `latest` image is built from the newest commit on the `main` branch. To build the image yourself,
run `docker build -t vibedigger .`.

## Security

Use **Sign out** in the menu to end this browser’s session. Sessions expire after seven days or
when the server restarts. Signing in on a 65th browser ends the oldest session.

Set `VIBEDIGGER_PASSWORD` if other people can reach the port. vibedigger shows a warning if no
password is set. The password is sent without encryption. For access from outside your network, use a
reverse proxy with HTTPS.

## Connect the download services

You can set the addresses and keys of slskd, Prowlarr, and qBittorrent in two places:

- In environment variables or the settings file. These values are the defaults. See the
  [settings reference](#settings-reference).
- In **Settings** > **Connections**. A value that you save here replaces the default.

A change on the **Connections** tab applies without a restart. To return to the default for one field,
empty the field and select **Save**. To return to the defaults for one service, select **Use server
settings**.

- If no password is set and vibedigger accepts connections from other computers, you cannot change the
  connections on this page. Set `VIBEDIGGER_PASSWORD`.
- If you change an address, enter the key or password again. vibedigger does not send a saved key to a
  new address.
- vibedigger does not show a saved key or password again. It stores them without encryption in its
  database, and therefore also in the database backups. Protect the data folder.
- Your Soulseek account name and password are settings of slskd, not of vibedigger.

## Covers

For an album without a known online cover, vibedigger looks in this order:

1. `cover.jpg`, `cover.png`, `folder.jpg` or `folder.png` in the album folder, with any use of capital
   letters. For a folder such as `CD1`, also the folder above it. Links and pictures in the top of the
   music folder are not used.
2. The front cover inside one of the song files, up to 5 MB.
3. The online cover of another edition.

Where one folder holds songs of several albums, the cover inside the song files comes before the
folder's picture. If the song files have no cover, vibedigger does not read them again for an hour,
unless one of them changes.

Some covers come from the Cover Art Archive, which answers slowly. vibedigger keeps a copy of each of
these in the `covers` folder in the data folder and does not fetch it again. The folder uses at most
200 MB; the oldest covers are removed first. You can delete the folder at any time. To see a cover that
changed at the Cover Art Archive, delete the folder and clear your browser's cache.

## Backups

vibedigger copies its database to the `backups` folder in the data folder once a day and keeps the last
seven copies. These copies do not include your music.

Before a new release changes the database, vibedigger also copies it to
`backups/before-schema-<from>-to-<to>.db`. These copies are not removed. If the copy fails, for
example because the disk is full, vibedigger does not start and the database stays as it was.

To go back to the older release, first use **Undo** in **Library care** for the files that the new
release moved. Then restore the copy as below and start the older release.

To restore a copy:

1. Stop vibedigger.
2. Delete `vibedigger.db-wal` and `vibedigger.db-shm`.
3. Replace `vibedigger.db` with the copy.
4. Start vibedigger.

## Media servers

vibedigger can notify Plex about new songs. It cannot notify Jellyfin or Navidrome. Both should find
the songs when they scan the same music folder, but this has not been tested.

## Scan your library

vibedigger scans when it starts and then every hour. It reads only new and changed files. It skips
hidden files, linked folders, and the Synology `@eaDir` folder.

If many files are missing, the scan stops. See [Library](concepts.md#library). If you removed the files
on purpose, confirm it with the button on the page.

## Browse artists and albums

Open an artist page to see each release and how many of its songs you have. If the page shows another
artist's albums, open **Wrong artist or missing albums?** at the end of the page and select the correct
artist.

On an album page, the arrow next to a song plays your file, and the songs after it follow. The player
at the bottom has a queue that you can reorder, and it remembers where you were. If you do not have the
song, the arrow plays a preview of about 30 seconds from Deezer, which your browser loads directly from
Deezer. Your files are sent without conversion. All browsers play MP3, FLAC, and AAC. ALAC plays mainly
in Safari.

## Add music

Use **Add music → Find music** to find an artist or album that is not in your library. vibedigger searches Deezer,
then iTunes, then MusicBrainz, and shows the first result. Buttons on the page search the other
services. Select an artist to follow them, or an album to download its songs.

If your library already has an artist with the same name, vibedigger asks whether they are the same
artist.

## Download songs

To use Soulseek, [connect slskd](#connect-the-download-services).

- **Find** shows the shared files for a song, best first, and explains why other files do not qualify.
- **Get missing songs** selects the best file for each song. If a download fails, vibedigger tries the
  next file. If no file qualifies, it searches again after 1, 2, and 4 days, and continues to double
  the interval up to 90 days.

vibedigger [checks each file](#how-vibedigger-checks-a-file) before importing it.

In **Settings**, you can set the order of preferred qualities and turn on upgrades. An upgrade replaces
a file only if the new file is measurably better and AcoustID confirms that it is the same song.

vibedigger stores its working files in `.vibedigger` in the downloads folder.

### Replace or delete a song

Each song that you have has two buttons on its album page. The same buttons are in the list of damaged
files, which opens from the **unreadable** link at the top of a page.

- **Replace** searches Soulseek for another copy and shows what it found. Select a file. It passes the
  same checks as any download. Your file moves to the recycle bin only after the new one is in the
  library, so a search that finds nothing changes nothing. **Replace** needs slskd.
- **Delete** moves the file to the recycle bin. **Undo** brings it back, and so does
  [the recycle bin](#tidy-up-your-library) for 30 days. **Get missing songs** leaves a deleted song
  out. To get it again, select **Find** on its row.

## How vibedigger checks a file

Every download, and every file that you import, is checked before it enters your library. The checks
run in this order. The first check that fails rejects the file.

| Check | The file is rejected if |
| --- | --- |
| Format | It cannot be read, or its contents do not match its file extension. |
| Whole file | ffmpeg cannot decode it, reports many errors, or it ends more than 3 seconds before the length it states. |
| Length | It is more than 3 seconds shorter than the song (5 seconds for songs over 10 minutes), or more than 15 seconds longer. |
| Real lossless | It is a lossless file, such as FLAC, that was made from a lossy file, such as MP3. |
| Song identity | AcoustID shows that it is a different song, or a different version of it. |

### Real lossless

Lossy encoders remove the highest frequencies. vibedigger measures up to three 30-second parts of a
lossless file. It rejects the file only if every measured part has sound between 13 and 15.5 kHz and
almost none above 19.5 kHz. When in doubt, it accepts the file. It skips this check for files shorter
than 8 seconds or with a sample rate below 44.1 kHz.

This check finds clear cases only. It cannot prove that a file is a true lossless copy.

### Song identity

This check needs `acoustid.app_key` and `acoustid.user_key`. Get both at
[acoustid.org](https://acoustid.org). ffmpeg makes a fingerprint from the sound, and AcoustID returns
the recordings that match it. vibedigger compares their titles, artists, and versions (such as live or
remix) with the song that you wanted.

| Result | What happens |
| --- | --- |
| It is the song | The file is imported as verified. |
| Unsure, for example AcoustID does not know the sound or does not respond | The verification setting determines what happens. An uncertain automatic upgrade never replaces your file. |
| It is another song or version | The file is rejected. |

Choose a policy in **Settings → Quality**. **Balanced** puts uncertain downloads in Quarantine
and tries alternatives where available. Without AcoustID keys it stops after the first uncertain
file. **Strict** also blocks manual acceptance of quarantined downloads. **Permissive** allows
unverified new files. Folder imports retain their existing checks. Downloads shows the saved reason.

The default track limit is 100 MB. When duration is available, the lower limit applies between
that maximum and 15 MB per minute for lossless or 3 MB per minute for lossy audio. A manual
**Get anyway** selection can override the limit. Extra torrent files use the absolute limit.

### Rejected files

Open **Downloads → Quarantine** and choose **Listen** to review a file before deciding whether to keep it.

## Download with torrents

If Soulseek has no acceptable file, vibedigger can search for a torrent of the album. [Connect both](#connect-the-download-services)
Prowlarr (search) and qBittorrent (download). If you do not use slskd, torrents are the only
source.

### Pick a torrent yourself

On an album page with missing songs, select **Find torrents**. vibedigger lists each torrent that the
search finds, with its format, size, and number of seeders. Select **Get** to use one for the missing
songs. Torrents that the automatic choice leaves out are listed with the reason, and you can still get
them.

The same file checks apply. A file with a quality that is not on your list is not imported. If the
torrent does not work, or does not have a song, that download fails. vibedigger does not choose another
torrent in its place. It looks for the song again later, in the usual way.

### Automatic choice

- vibedigger selects the best quality on your list, then the most seeders. It downloads only the files
  for the songs that you want, unless you turn on downloading every file in **Settings**. Only the wanted
  songs are added to your library.
- Each file passes the same checks as other downloads. If a file fails, or a torrent receives no data
  for six hours, vibedigger tries another torrent, up to three per song.
- If a file already has the correct tags and cover, vibedigger links it into the library, which uses no
  extra space. Otherwise it copies the file and tags the copy. The shared file does not change. You can
  turn off links in **Settings**.
- By default, vibedigger removes a torrent and its files at a share ratio of 1.0, or 72 hours after the
  last wanted song arrived. You can change both limits in **Settings**. An empty field means no limit.
  If both are empty, the torrent stays until you remove it. The song in your library remains.
- Each torrent gets its own tag, such as `vibedigger-1766650000-12`, and a folder with that name.
  vibedigger does not change torrents without its tags. If you already have a torrent in qBittorrent,
  vibedigger leaves it and selects another.

**Find** shows Soulseek files only. Upgrades also come only from Soulseek.

Links work only if torrents and the library are on the same disk and in one Docker volume, for example
`/srv/data:/data`. With two volumes, every file is copied. If qBittorrent uses a different path for the
same folder, set both values. For example, with `path = "/data"` and `local_path = "/mnt/torrents"`,
the qBittorrent folder `/data/music` is `/mnt/torrents/music` for vibedigger.

## Import your own files

1. Put albums or songs in the import folder (default: `/data/import`). It must not be inside the music
   or downloads folder. On the same volume, files are moved without copying.
2. Open **Add music → Import files**. vibedigger proposes a release for each album from its tags, or from its folder and
   file names. If nothing matches, it proposes nothing. The list shows how sure each match is and marks a
   match below 85% as doubtful.
3. Review the match. You can select another release, search for one, change the song for a file, or
   leave a file out.
4. Review the destination of each file and any copy that you already have. No file has moved yet.
5. Select the files to import. They pass the same checks as downloads.

Note the following:

- A rejected file goes to the quarantine, and the original stays in the import folder.
- An original is removed only after its song is in the library. Other files, such as booklets, stay.
- A song that you already have is not selected. If you select it, the old file moves to the recycle bin.
- Another file with the same name is not replaced. The new file gets the suffix "(2)".
- You cannot import an album that no metadata service lists.
- A file keeps its MusicBrainz release IDs if its tags already name the album and track number that it is
  imported as. vibedigger removes these IDs from downloaded files, because each sharer may have tagged a
  different release.

### Match specific releases with Discogs

To use Discogs for imports, set `discogs.token`. Get a token from
[your Discogs developer settings](https://www.discogs.com/settings/developers).

- A catalog number in your tags finds that exact release.
- In **Settings**, you can set a preferred medium and country.
- Without a catalog number or a preference, vibedigger asks Discogs only if no other service knows the
  album.

Discogs support has not been tested with the real service.

## Extra tags

**Settings** has two options that add tags to each new song. Both are off by default.

| Option | Result |
| --- | --- |
| ReplayGain | Adds loudness information that players can use to even out volume. It is measured per song, not per album, and is not available for Opus files. |
| Genres | Adds the artist's genres from MusicBrainz if the file has no genre. |

Files that are already in your library are not changed.

## Lyrics

After an import, vibedigger looks for lyrics at [LRCLIB](https://lrclib.net) and saves them next to the
song, for example `1-02 Sexy Boy.lrc`. Lyrics without timing are saved as `.txt`. Lyrics are on by
default. You can turn them off in **Settings**.

Lyrics are accepted only if the title, artist, and length match. If LRCLIB does not respond, the song
stays on the list. If LRCLIB has no lyrics, vibedigger asks again after 30 days, at most four times.
Existing lyrics are never overwritten, and they move with their song.

## Tracks and playlists

Search **Library** by artist, album, or track. **All** previews matches by type. Use the
**Artists**, **Albums**, or **Tracks** tab to see more matches without retyping the query.
In **Tracks**, search by title, artist, or album, or combine the query with filters such as
`Marry Me artist:Train album:"Save Me San Francisco" year:2009`. Use `year:2000-2009`
for an inclusive range, or `year:>2009` and `year:<2009` for strict comparisons.

Choose the **Add to playlist** icon on a local track or the player, or **Add album to playlist** on an album.
Open **Playlists** to play, shuffle, rename, duplicate or delete a list. Drag a handle or use the
arrows to reorder tracks. Removing a track from a playlist leaves the music file in place.
Save an exported M3U8 in the root of your music folder so relative paths resolve.

### Sync a playlist to Plex

Open the playlist and turn on **Sync to Plex**. This uses the configured server account and
music path. Each list starts with sync off. A new server playlist is created when every local file
has been indexed. Existing playlists with the same name are left alone. Changes to the title,
tracks and order are sent after edits and library scans. Changes made in Plex can be overwritten.
If a path is missing, check the music folder mapping. The app retries after two minutes.
Turning off sync or deleting the local list leaves its server copy intact. Turning it back on
resumes updates to that copy. Duplicating a local list does not enable sync for the duplicate.

## Album folders

An album keeps the folder that its first files are in, unless that is the music folder itself or
holds songs of another album. Editions of one album can share a folder.

- A new file of the album goes into this folder, whether you download it or import it. It gets the
  album title, album artist, year and MusicBrainz release ID of the files there, even if a service
  has other values by now. An edition without files uses the folder of the edition with the most.
- Only **Rename files** moves the folder. It ticks and unticks the folder's files together. Pictures
  move with them when all songs leave. A file whose new name is taken is left unticked. When
  **Rename files** runs on its own, it never moves a folder.
- Two albums never share a folder by chance. If the name template gives a new album a folder that
  another album has, the new folder gets a number, such as `(2)`. **Rename files** leaves such files
  unticked.
- If you move all files of an album to another folder yourself, the next scan notes the new folder.
- **Correct tags** changes the values for the whole folder at once. It leaves a file of another album
  in the folder as it is.

## Library care

Each task lists its proposed changes and applies only the changes that you keep selected. A file that
changed after the list was made is skipped.

| Task | Result |
| --- | --- |
| Merge editions | Moves songs from other editions and singles to the edition that is being completed. |
| Surplus copies | Recycles all but the best copy of a song. The song lengths must match, not only the tags. |
| Correct tags | Writes the values from the metadata services. This cannot be undone. |
| Rename files | Applies the name template. The default is `{artist}/{year} - {album}/{disc}-{track} {title}`. See [Album folders](#album-folders). |
| Lyrics | Lists songs without lyrics and searches for the selected songs, one or two per second. |

### Undo a run

**History** on the **Library care** page lists up to ten recent runs that moved files, from all tasks, newest first.
**Undo** takes back only the newest run. Earlier runs become available in order. If a file cannot go back, its run stays in the list, so that you can try again. A run stays in the
list for 30 days.

In **Settings**, you can run each task automatically after every scan. Files older than 30 days are
deleted from the quarantine and the recycle bin.

An upgrade can turn automatic tasks off, when it changes what they would do. **Library care** then
says so until you close the note. A list made before such an upgrade cannot be applied any more.

To find damaged files, use **Manage → Library care → Damaged files → Check all files**. vibedigger decodes each file and
lists the files that are damaged or incomplete, with the reason. It changes nothing. A file stays on the
list until it changes on disk.

## Discover

The **Discover** page shows releases from followed artists in the last three months, suggested artists,
and artists similar to the ones you play most. Each suggestion lists the artists that led to it. The
page is updated once a day.

By default, suggestions are based on your library. To base them on your listening history, set
`listening.provider` to `listenbrainz` and `listening.user` to your ListenBrainz user name.

## Themes

Use the **Theme** menu to select Dark (default), Light (ink on off-white), or NG+ (light or dark,
following your system). The setting applies to the current browser.

## Dashboard API

`GET /api/library` returns JSON with the number of `artists`, `albums`, `files`, `downloading`,
`quarantined`, and `wanted` songs. The `latest` field lists the six albums that most recently received
a file, with `title`, `artist`, `cover_url`, and `added_at` (seconds since 1970). If a password is set,
use Basic authentication with any user name.

## Settings reference

Set values in a TOML file named by `VIBEDIGGER_CONFIG`, in environment variables, or both. Environment
variables take priority. For slskd, Prowlarr, and qBittorrent, values saved on the **Connections** tab
take priority over both. To see detailed logs, set `VIBEDIGGER_LOG=debug`.

| Section and key | Environment variable | Default |
| --- | --- | --- |
| `listen` | `VIBEDIGGER_LISTEN` | `127.0.0.1:8077` |
| `password`, for the login | `VIBEDIGGER_PASSWORD` | none |
| `data_dir` | `VIBEDIGGER_DATA_DIR` | `data` |
| `library.music_dir` | `VIBEDIGGER_MUSIC_DIR` | `/data/music` |
| `library.downloads_dir`, where slskd's finished files appear | `VIBEDIGGER_DOWNLOADS_DIR` | `/data/downloads` |
| `library.import_dir`, for files of your own | `VIBEDIGGER_IMPORT_DIR` | `/data/import` |
| `slskd.url`, `.api_key` | `VIBEDIGGER_SLSKD_URL`, `_API_KEY` | |
| `prowlarr.url`, `.api_key` | `VIBEDIGGER_PROWLARR_URL`, `_API_KEY` | |
| `qbittorrent.url` | `VIBEDIGGER_QBITTORRENT_URL` | |
| `qbittorrent.username`, `.password`, not needed if qBittorrent allows access without a login | `VIBEDIGGER_QBITTORRENT_USERNAME`, `_PASSWORD` | none |
| `qbittorrent.category` | `VIBEDIGGER_QBITTORRENT_CATEGORY` | `vibedigger` |
| `qbittorrent.path`, a folder path as qBittorrent sees it | `VIBEDIGGER_QBITTORRENT_PATH` | same as vibedigger's |
| `qbittorrent.local_path`, the same folder as vibedigger sees it | `VIBEDIGGER_QBITTORRENT_LOCAL_PATH` | same as `path` |
| `media_server.provider`: `plex` | `VIBEDIGGER_MEDIA_SERVER` | none |
| `media_server.url`, `.token` | `VIBEDIGGER_MEDIA_SERVER_URL`, `_TOKEN` | |
| `media_server.music_path`, the music folder as Plex sees it | `VIBEDIGGER_MEDIA_SERVER_MUSIC_PATH` | same as vibedigger's |
| `listening.provider`: `owned`, `listenbrainz` | `VIBEDIGGER_LISTENING` | `owned` |
| `listening.user`, `.token` | `VIBEDIGGER_LISTENING_USER`, `_TOKEN` | |
| `metadata.country`, the iTunes store to ask first | `VIBEDIGGER_METADATA_COUNTRY` | `US` |
| `metadata.contact`, see below | `VIBEDIGGER_METADATA_CONTACT` | none |
| `acoustid.app_key`, `.user_key` | `VIBEDIGGER_ACOUSTID_APP_KEY`, `_USER_KEY` | |
| `discogs.token` | `VIBEDIGGER_DISCOGS_TOKEN` | |

vibedigger reads releases from Deezer, iTunes, and MusicBrainz, biographies from TheAudioDB and
Wikipedia, similar artists from ListenBrainz, and lyrics from LRCLIB. None of these require a key.

MusicBrainz asks each application for a contact web address or email address and can block requests
that do not have one. Set yours in `metadata.contact`. It is sent to all of these services with each
request.

## Releases

Use an exact image tag such as `ghcr.io/nhannb/vibedigger:0.2.0` to stay on a release.
The `latest` tag follows successful builds of the main branch.

For maintainers, set the semantic version in Cargo.toml and update Cargo.lock before merging.
After the main build publishes its image, tag that commit with `v` followed by the package
version (for example, `v0.2.0`). Push the tag to publish the same image under its version number.
Use a new version for each release.
