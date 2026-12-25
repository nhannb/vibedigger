# vibedigger

A small self-hosted music library app: complete discographies, single-song downloads through slskd,
fingerprint checks and automatic quality upgrades. It ports a part of
[SoulSync](https://github.com/Nezreka/SoulSync) to Rust.

**Status:** milestone 2 of 8. It indexes a music folder and shows what each artist released, next to
what you have. It never changes, moves or deletes a music file yet.

## Run it

The pages are written in Svelte. Build them once, and again after changing them. Node is needed
only for this.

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
