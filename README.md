# vibedigger

A small self-hosted music library app: complete discographies, single-song downloads through slskd,
fingerprint checks and automatic quality upgrades. It ports a part of
[SoulSync](https://github.com/Nezreka/SoulSync) to Rust.

**Status:** milestone 1 of 8. It indexes a music folder and lists its artists, albums and songs. It
never changes, moves or deletes a music file yet.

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
docker build -t vibedigger .
docker run -p 127.0.0.1:8077:8077 -v ./config:/config -v /path/to/data:/data vibedigger
```

The container runs as user 1000, who must be able to write to both folders. There is no login yet,
so do not open the port to a network you do not trust.

## Scanning

The app scans at the start and every hour. It reads only new and changed files. A file that moved
keeps its song, and a file that vanished is marked as missing, not forgotten.

If the folder is empty, or more than a fifth of the files (and at least 10) are gone, a drive is
probably offline. The scan then stops and changes nothing. If the files are really gone, the page
has a button to say so.

Hidden files, linked folders and Synology's `@eaDir` are skipped.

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

Releases are looked up at Deezer, iTunes and MusicBrainz, which need no key. MusicBrainz asks every
app for a web address or email to write to, and may block one without it. Put yours in
`metadata.contact`. It is sent to all three with each request.

`VIBEDIGGER_LOG` sets the log level, for example `debug`.
