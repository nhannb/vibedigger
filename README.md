# vibedigger

A small self-hosted music library app: complete discographies, single-song downloads through slskd
and torrents, fingerprint checks and automatic quality upgrades. It ports a part of
[SoulSync](https://github.com/Nezreka/SoulSync) to Rust.

**Status:** all milestones are built. It has not run on a large real library for long yet. It indexes a
music folder, shows what each artist released next to what you have, gets the missing songs, imports
files of your own and tidies the library. It changes a file you have only when you say so on the
page, or switch that task on in the settings.

## Run it

The pages are written in Svelte. Build them once, and again after changing them. Node is needed
only for this. Downloads need `ffmpeg` with chromaprint, as in Debian's package. The Docker image has
it.

```sh
npm --prefix web ci && npm --prefix web run build
cargo run              # http://127.0.0.1:8077
cargo run -- check     # are the folders, database and services in order?
cargo run -- scan      # index the music folder once, without the web page
```

## Install it with Docker

1. Put music and downloads below one folder on one disk, such as `/srv/data/music` and
   `/srv/data/downloads`. Two separate mounts turn every import into a slow copy.
2. Copy [compose.example.yaml](compose.example.yaml) to `compose.yaml`. It has slskd, vibedigger and
   Plex, and Prowlarr and qBittorrent if you want torrents. Change the folder, and take out what you already run.
3. Write the passwords and keys into `.env`, as the first lines of that file say.
4. Run `docker compose up -d`.
5. Run `docker compose exec vibedigger vibedigger check`. It tries the folders, ffmpeg and every
   service, and says what is wrong.
6. Open port 8077. The browser asks for the password. Any user name will do.

To only look at a library, this is enough:

```sh
docker run -p 127.0.0.1:8077:8077 -v ./config:/config -v /path/to/data:/data \
    ghcr.io/nhannb/vibedigger:latest
```

`latest` is the newest commit on `main`, for x86-64. Use `docker build -t vibedigger .` to build it
yourself.

The container runs as user 1000, who must be able to write to these folders.

Set `VIBEDIGGER_PASSWORD` if anybody else can reach the port. The app warns if it is missing. The
password is sent as it is, so outside your own network put a proxy with HTTPS in front.

The database is copied to `backups` in the data folder once a day, and the last seven copies are
kept. To go back to one, stop the app, delete `vibedigger.db-wal` and `vibedigger.db-shm`, and put the
copy in the place of `vibedigger.db`.

## Scanning

The app scans at the start and every hour. It reads only new and changed files. A file that moved
keeps its song, and a file that vanished is marked as missing, not forgotten.

If the folder is empty, or more than a fifth of the files (and at least 10) are gone, a drive is
probably offline. The scan then stops and changes nothing. If the files are really gone, the page
has a button to say so.

Hidden files, linked folders and Synology's `@eaDir` are skipped.

## Discographies

Opening an artist's page reads what they released, if the list is over 12 hours old. The lists of
artists you follow are read every day. The first of Deezer, iTunes and MusicBrainz that knows the
artist gives the main list, and the others fill its gaps. If a service does not answer, the page
says so and keeps what it had.

Editions of one album share a card. Its song count is that of the most complete edition, and a song
you have on any edition counts. Albums of one title that hold the same songs share a card too, however
many years are between them. On the album's page you can pick another edition.

If the page shows somebody else's albums, open "Wrong artist or missing albums?" at its end and pick
the right artist.

The arrow beside a song on an album's page plays your file, or a preview of about 30 seconds from
Deezer if you do not have the song. Files are sent as they are. Every browser plays MP3, FLAC and AAC,
but ALAC works mostly in Safari only. The browser loads previews from Deezer itself.

## Add music

**Add music** finds any artist or album by name, also when you own nothing of theirs. Deezer is asked
first, then iTunes, then MusicBrainz, and the first that knows the name answers. The page has a button
for each of the others. A click opens the artist, to follow them, or the album, to get its songs.

If you have an artist of the same name, the app asks whether it is the same one. An album that you
opened stays listed, also when no artist's list has it.

## Downloads

Set `slskd.url` and `slskd.api_key`, and an album's page offers to get one missing song or all of
them. **Find** shows the files that people share, the best first, and why the others do not fit.
"Get the missing songs" picks the best one by itself and goes on to the next file when one fails. If
there is none, it looks again after a day, then two, then four, up to 90.

A song goes to one place: the most complete edition of its album. A song that you have on another
release counts as owned and is not fetched again.

Every finished file is checked before it goes into the library:

1. ffmpeg decodes it all, and its length must fit.
2. A FLAC made from an MP3 is recognised by the sound that is missing above 16 kHz.
3. AcoustID says which song it is, if `[acoustid]` is set. Get an app key and a user key on
   [acoustid.org](https://acoustid.org). A wrong song is refused. If AcoustID does not know the
   sound, the file is imported and marked as unverified.

A refused file goes to the **Quarantine**, where you can import it anyway. Then the file gets its
tags, cover and name, and Plex is told which folder changed. An import never waits for Plex.

**Settings** has the order of qualities and a switch for upgrades. An upgrade replaces a file only if
the new one is measurably better and AcoustID proves that it is the same song. The old file goes to
the **Recycle bin**.

The app keeps its own files in `.vibedigger` in the downloads folder. In slskd it touches only the
searches and transfers that it started.

## Torrents

When nobody on Soulseek has a missing song, or none of the files is good, the app can look for a
torrent of its album. Set up both `[prowlarr]`, which searches, and `[qbittorrent]`, which downloads.
Without slskd, torrents are the only source.

- It takes the torrent with the best quality on your list, and then the most seeders. In qBittorrent
  only the files of songs you want are switched on, unless **Settings** says to download every file.
  Only the wanted songs go into the library either way.
- Each finished file gets the same checks as any other download. If one fails, or a torrent gets no
  new data for six hours, the next one is tried, up to three for a song.
- A file is **linked** into the library if its tags and cover are right, which takes no extra space.
  Otherwise it is copied and the copy gets its tags, so the file that is being shared never changes.
  Many files need that. You can switch links off in **Settings**.
- A torrent is removed with its files once it has shared as much as it took (ratio 1.0), or 72 hours
  after its last wanted song arrived. Change both in **Settings**. An empty field sets no limit, and
  with both empty a torrent is kept until you remove it. The song in the library stays.
- Each torrent gets a tag of its own, such as `vibedigger-1766650000-12`, and a folder with that name
  inside the folder of its category. The app changes only torrents with its tags. A torrent that you
  have in qBittorrent already is left alone, and another one is taken.

**Find** still shows files on Soulseek only, and upgrades come only from there.

Links need the torrents and the library on the same disk and in **one** Docker volume, such as
`/srv/data:/data`. With two volumes every file is copied. If qBittorrent sees its files elsewhere, say
where: with `path = "/data"` and `local_path = "/mnt/torrents"`, its `/data/music` is
`/mnt/torrents/music` here. `vibedigger check` tells whether the folder is there.

## Import your own files

Put albums or songs into the import folder, `/data/import` unless you set another one, and open
**Import**. It must not be inside the music or downloads folder. On the same volume, nothing is
copied.

1. Each album gets a proposed match, by its tags or else by its folder and file names. If none fits,
   it says so and proposes nothing. The list says how sure it is, and marks a match under 85% as
   doubtful.
2. With a Discogs token, set as `discogs.token`, a catalog number in your tags finds the exact
   pressing, and **Settings** can put a medium or country first. Without a number or a wish, Discogs
   is only asked when nobody else knows the album.
3. You can pick another release, search for one, and change the song of any file or leave it out.
4. The page shows where each file would go, and which file you have already. Nothing has moved yet.
5. The files that you tick get the same checks as downloads, then their tags, cover and name.

A file keeps its MusicBrainz release ids, as Picard or beets write them, if its tags already name the
album and number it is imported as. Ids in downloaded files are removed, because every sharer may
have tagged another release.

A file that fails goes to the quarantine, and its original stays in the import folder. An original is
removed only once its song is in the library. Other files, such as booklets, stay.

A song that you have already is not ticked. If you tick it, the old file goes to the recycle bin.
Any other file that has the name is left alone, and the new one gets a "(2)". An album that no service
lists cannot be imported.

## Extra tags

Two switches in **Settings**, both off at first, add to the tags of each new song:

- **ReplayGain**, so that players can even out how loud songs are. It is measured per song, not per
  album, and not for Opus files.
- **Genres** of the artist, from MusicBrainz, if the file has none.

Files that you have already are left as they are.

## Lyrics

After a song is imported, the app looks for its lyrics at [LRCLIB](https://lrclib.net) and saves them
beside it: `1-02 Sexy Boy.lrc`, with the time of each line. Lyrics without times go into a `.txt`
file, which Plex shows too. This happens after the import, which never waits for it. It is on until
you switch it off in **Settings**.

Lyrics must have the same title, artist and length as the song. When LRCLIB does not answer, the song
stays on the list. When it has none, the app asks again after 30 days, four times at most.

Lyrics that are there are never overwritten. They follow their song when it is renamed, merged,
recycled, replaced by a better file or imported from your folder.

## Tidy up

Five tasks put the library in order. Each lists every change first, and does only what you leave
ticked. A file that changed since the list was made is left alone.

- **Merge editions** moves songs from other editions and singles to the edition being completed.
- **Surplus copies** recycles all but the best file of a song. The lengths must agree, not only the
  tags.
- **Correct tags** writes what the providers list. This one cannot be undone.
- **Rename files** follows the template, `{artist}/{year} - {album}/{disc}-{track} {title}` at first.
- **Lyrics** lists the songs without lyrics, and looks for those that you leave ticked. They arrive one
  after the other, one or two a second.

The same page can **check all files** for damage: each one is decoded, and those that are damaged or
cut off are listed with why. Nothing is changed. A file is listed until it changes on disk.

The settings page can let each task run on its own after every scan. The quarantine and the recycle
bin are emptied of what is older than 30 days.

## Discover

The Discover page shows what followed artists released in the last three months, artists you may like,
and who sounds like the ones you play most. Every suggestion names the artists that led to it. Artists
you have or follow are left out. The list is made once a day.

It starts from the songs in your library. To start from what you play, set `listening.provider` to
`listenbrainz` and `listening.user` to your name there.

## Themes

The pages are dark with green by default. The **Theme** menu switches this browser to NG+, the colours
of ngplus1.com in light or dark, or to Paper, ink on off-white. The layout is the same in all three.

For work on the pages, run the app and then `npm --prefix web run dev`, which reloads on every
change.

## Numbers for a dashboard

`GET /api/library` answers with JSON: the counts of `artists`, `albums`, `files`, `downloading`,
`quarantined` and `wanted` songs, and in `latest` the six albums that got a file last, each with
`title`, `artist`, `cover_url` and `added_at` in seconds since 1970. With a password set, send it as
Basic authentication, with any user name.

## Memory

`python3 tools/memory/measure.py` measures the release build on a made-up library of 100,000 songs:

| State | Measured | Limit |
| --- | --- | --- |
| Idle after the first scan | 25 MB | 30 MB |
| 24 clients on lists | 26 MB | 50 MB |
| Scan, search, import and a preview of 100,000 changes | 41 MB | 100 MB |

It keeps about 39 MB after such work. ffmpeg is a program of its own and is not counted. The Docker
image makes glibc give memory back sooner. Without its `MALLOC_` settings the peak is 64 MB.

## Settings

Name a TOML file in `VIBEDIGGER_CONFIG`, use environment variables, or both. The environment wins.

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
| `qbittorrent.username`, `.password`, unless it lets the app in without | `VIBEDIGGER_QBITTORRENT_USERNAME`, `_PASSWORD` | none |
| `qbittorrent.category` | `VIBEDIGGER_QBITTORRENT_CATEGORY` | `vibedigger` |
| `qbittorrent.path`, a folder as it sees it | `VIBEDIGGER_QBITTORRENT_PATH` | same as here |
| `qbittorrent.local_path`, the same folder here | `VIBEDIGGER_QBITTORRENT_LOCAL_PATH` | same as there |
| `media_server.provider`: `plex` | `VIBEDIGGER_MEDIA_SERVER` | none |
| `media_server.url`, `.token` | `VIBEDIGGER_MEDIA_SERVER_URL`, `_TOKEN` | |
| `media_server.music_path`, as it sees it | `VIBEDIGGER_MEDIA_SERVER_MUSIC_PATH` | same as here |
| `listening.provider`: `owned`, `listenbrainz` | `VIBEDIGGER_LISTENING` | `owned` |
| `listening.user`, `.token` | `VIBEDIGGER_LISTENING_USER`, `_TOKEN` | |
| `metadata.country`, the iTunes store to ask first | `VIBEDIGGER_METADATA_COUNTRY` | `US` |
| `metadata.contact`, see below | `VIBEDIGGER_METADATA_CONTACT` | none |
| `acoustid.app_key`, `.user_key` | `VIBEDIGGER_ACOUSTID_APP_KEY`, `_USER_KEY` | |
| `discogs.token` | `VIBEDIGGER_DISCOGS_TOKEN` | |

Releases are looked up at Deezer, iTunes and MusicBrainz, biographies at TheAudioDB and Wikipedia,
similar artists at ListenBrainz and lyrics at LRCLIB. None needs a key. MusicBrainz asks every app
for a web address or email to write to, and may block one without it. Put yours in
`metadata.contact`. It is sent to all of them with each request.

`VIBEDIGGER_LOG` sets the log level, for example `debug`.

## Licence

MIT: see [LICENSE](LICENSE). The decision rules and recorded answers come from SoulSync, which is
also MIT: see [NOTICE](NOTICE).
