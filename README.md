# vibedigger

A small self-hosted music library app: complete discographies, single-song downloads through slskd,
fingerprint checks and automatic quality upgrades. It ports a part of
[SoulSync](https://github.com/Nezreka/SoulSync) to Rust.

**Status:** milestone 7 of 8. It indexes a music folder, shows what each artist released next to what
you have, gets the missing songs and tidies the files. It changes a file you have only when you say so
on the page, or switch that task on in the settings.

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

With Docker, mount one parent folder that holds both music and downloads. Two separate mounts turn
every import into a slow copy.

```sh
docker run -p 127.0.0.1:8077:8077 -v ./config:/config -v /path/to/data:/data \
    ghcr.io/nhannb/vibedigger:latest
```

`latest` is the newest commit on `main`, for x86-64. Use `docker build -t vibedigger .` to build it
yourself.

The container runs as user 1000, who must be able to write to both folders. There is no login yet,
so do not open the port to a network you do not trust.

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
you have on any edition counts. On the album's page you can pick another edition.

If the page shows somebody else's albums, open "Wrong artist or missing albums?" at its end and pick
the right artist.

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

## Tidy up

Four tasks put the library in order. Each lists every change first, and does only what you leave
ticked. A file that changed since the list was made is left alone.

- **Merge editions** moves songs from other editions and singles to the edition being completed.
- **Surplus copies** recycles all but the best file of a song. The lengths must agree, not only the
  tags.
- **Correct tags** writes what the providers list. This one cannot be undone.
- **Rename files** follows the template, `{artist}/{year} - {album}/{disc}-{track} {title}` at first.

The settings page can let each task run on its own after every scan. The quarantine and the recycle
bin are emptied of what is older than 30 days.

## Discover

The Discover page shows what followed artists released in the last three months, artists you may like,
and who sounds like the ones you play most. Every suggestion names the artists that led to it. Artists
you have or follow are left out. The list is made once a day.

It starts from the songs in your library. To start from what you play, set `listening.provider` to
`listenbrainz` and `listening.user` to your name there.

## Themes

The pages are dark with green by default. The **Theme** menu switches this browser to NG+, the look of
ngplus1.com, in light or dark.

For work on the pages, run the app and then `npm --prefix web run dev`, which reloads on every
change.

## Settings

Name a TOML file in `VIBEDIGGER_CONFIG`, use environment variables, or both. The environment wins.

| Section and key | Environment variable | Default |
| --- | --- | --- |
| `listen` | `VIBEDIGGER_LISTEN` | `127.0.0.1:8077` |
| `data_dir` | `VIBEDIGGER_DATA_DIR` | `data` |
| `library.music_dir` | `VIBEDIGGER_MUSIC_DIR` | `/data/music` |
| `library.downloads_dir` | `VIBEDIGGER_DOWNLOADS_DIR` | `/data/downloads` |
| `slskd.url`, `.api_key` | `VIBEDIGGER_SLSKD_URL`, `_API_KEY` | |
| `slskd.downloads_path`, as slskd sees it | `VIBEDIGGER_SLSKD_DOWNLOADS_PATH` | same as here |
| `media_server.provider`: `plex` | `VIBEDIGGER_MEDIA_SERVER` | none |
| `media_server.url`, `.token` | `VIBEDIGGER_MEDIA_SERVER_URL`, `_TOKEN` | |
| `media_server.music_path`, as it sees it | `VIBEDIGGER_MEDIA_SERVER_MUSIC_PATH` | same as here |
| `listening.provider`: `owned`, `listenbrainz` | `VIBEDIGGER_LISTENING` | `owned` |
| `listening.user`, `.token` | `VIBEDIGGER_LISTENING_USER`, `_TOKEN` | |
| `metadata.country`, the iTunes store to ask first | `VIBEDIGGER_METADATA_COUNTRY` | `US` |
| `metadata.contact`, see below | `VIBEDIGGER_METADATA_CONTACT` | none |
| `acoustid.app_key`, `.user_key` | `VIBEDIGGER_ACOUSTID_APP_KEY`, `_USER_KEY` | |

Releases are looked up at Deezer, iTunes and MusicBrainz, biographies at TheAudioDB and Wikipedia,
and similar artists at ListenBrainz. None needs a key. MusicBrainz asks every app for a web address
or email to write to, and may block one without it. Put yours in `metadata.contact`. It is sent to
all of them with each request.

`VIBEDIGGER_LOG` sets the log level, for example `debug`.

## Licence

MIT: see [LICENSE](LICENSE). The decision rules and recorded answers come from SoulSync, which is
also MIT: see [NOTICE](NOTICE).
