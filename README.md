# vibedigger

A small self-hosted music library app: complete discographies, single-song downloads through slskd,
fingerprint checks and automatic quality upgrades. It ports a part of
[SoulSync](https://github.com/Nezreka/SoulSync) to Rust.

**Status:** milestone 0 of 8. It starts, keeps a database and reports its health. It does not read
music yet.

## Run it

```sh
cargo run              # http://127.0.0.1:8077
cargo run -- check     # are the folders and the database set up?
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
| `acoustid.app_key`, `.user_key` | `VIBEDIGGER_ACOUSTID_APP_KEY`, `_USER_KEY` | |

`VIBEDIGGER_LOG` sets the log level, for example `debug`.

## Licence

MIT: see [LICENSE](LICENSE). The decision rules and recorded answers come from SoulSync, which is
also MIT: see [NOTICE](NOTICE).
