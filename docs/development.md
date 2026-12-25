# Development

This page explains how to build, run, and test vibedigger.

vibedigger is written in Rust (axum and SQLite). The web pages use Svelte 5 and are compiled into the
program, so the server does not need Node.

Before you change the code, read [AGENTS.md](../AGENTS.md). It lists the required checks and code
rules for both people and coding agents. Before you change the web pages, also read
[DESIGN.md](../DESIGN.md), which describes how they look and behave.

## How it works

vibedigger is one program. A web server and a set of background jobs share one SQLite database. The
jobs reach outside services only through the interfaces in `src/contracts.rs`.

### Components

```mermaid
flowchart LR
    browser["Browser (Svelte pages)"] -->|HTTP| web["HTTP API (src/web)"]
    web --> db[("SQLite")]
    web --> jobs["Background jobs (src/jobs)"]
    jobs --> db
    jobs --> library["File changes (src/library)"]
    jobs --> rules["Decisions (src/rules)"]
    jobs --> providers["Providers (src/providers)"]
    library --> disk[("Music and downloads folders")]
    providers --> metadata["Deezer, iTunes, MusicBrainz"]
    providers --> sources["slskd, Prowlarr, qBittorrent"]
    providers --> server["Plex"]
```

The diagram shows the main services. vibedigger also uses AcoustID, LRCLIB, ListenBrainz,
TheAudioDB, Wikipedia, and optionally Discogs.

### Background jobs

| Job | When it runs |
| --- | --- |
| Scan | At startup, then every hour |
| Releases of followed artists | Checked every hour. Each artist is read once a day. |
| Downloads | When a download is waiting. Missing songs and upgrades are checked every 30 minutes. |
| Tidy up | After a scan, for the tasks that are set to run automatically |
| Discover and database backup | Daily |
| Lyrics | After songs are imported |

### From a missing song to your library

```mermaid
flowchart TD
    missing["A song is missing"] --> find["Search Soulseek or torrents"]
    find --> pick["Choose the best file that qualifies"]
    pick --> transfer["Download the file"]
    transfer --> check{"File checks pass?"}
    check -->|Yes| import["Tag, name, and move into the library"]
    import --> notify["Notify Plex and look for lyrics"]
    check -->|No| next{"Another file or torrent to try?"}
    next -->|Yes| transfer
    next -->|No| stop["Quarantined or failed"]
```

### Download states

Each download is a row in the database. Its `state` column records the next step, so work continues
after a restart. Imports of your own files start at `queued` and then go to `checking`.

```mermaid
stateDiagram-v2
    [*] --> queued
    queued --> searching
    searching --> choosing: you pick the file
    searching --> transferring: vibedigger picks
    choosing --> transferring
    transferring --> checking
    checking --> importing: accepted
    checking --> transferring: rejected, try next file
    checking --> searching: rejected, try next torrent
    checking --> quarantined: rejected, no more tries
    importing --> done
    searching --> failed
    transferring --> failed
    done --> [*]
    quarantined --> [*]
    failed --> [*]
```

You can also cancel a download before it is imported, which sets the state to `cancelled`.

## Prerequisites

- Rust 1.97
- Node.js 24, to build the web pages
- ffmpeg with chromaprint, for downloads and tests. The Debian package includes both. The Docker image
  builds a small ffmpeg of its own. `tools/image/check_formats.sh` checks it.

## Run from source

1. Build the web pages. Repeat this step after you change them.

   ```sh
   npm --prefix web ci && npm --prefix web run build
   ```

2. Run one of these commands:

   | Command | Result |
   | --- | --- |
   | `cargo run` | Starts the app at <http://127.0.0.1:8077> |
   | `cargo run -- check` | Checks the folders, database, and services |
   | `cargo run -- scan` | Scans the music folder once, without the web pages |

To reload the web pages automatically while you edit them, keep the app running and run
`npm --prefix web run dev`.

## Test

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

If you changed `web/`, also run:

```sh
npm --prefix web run check
npm --prefix web run build
```

Tests do not use a real music folder or a live service.

## Project layout

| Path | Contents |
| --- | --- |
| `src/rules/` | Decision rules ported from SoulSync. They perform no input or output. |
| `src/providers/` | The only code that refers to a specific outside service |
| `src/contracts.rs` | The interfaces that the rest of the app uses for those services |
| `src/jobs/` | Background work, such as scans, downloads, and imports |
| `src/library/` | The file index and all changes to files |
| `src/web/` | The HTTP API |
| `web/` | The web pages |
| `tests/golden/` | Answers recorded from SoulSync. See [tools/golden](../tools/golden/README.md). |

## Memory benchmark

`python3 tools/memory/measure.py` measures a release build with a generated library of 100,000 songs.
It needs ffmpeg and about 1 GB of temporary disk space.

| State | Measured | Limit |
| --- | --- | --- |
| Idle after the first scan | 24 MB | 30 MB |
| 24 clients reading lists | 26 MB | 50 MB |
| Scan, search, import, and preview of 100,000 changes | 38 MB | 100 MB |

The app keeps about 37 MB after this work. ffmpeg runs as a separate program and is not counted. The
Docker image sets `MALLOC_` variables so that memory is released sooner. Without them, the maximum is
64 MB.
