# vibedigger

**A small, self-hosted app that completes your music library.** It finds the songs that you are missing,
downloads them through [slskd](https://github.com/slskd/slskd) (Soulseek) or torrents, checks each file,
and adds it to the folder that your media server plays.

![The Albums page, which shows the covers of the albums in the library](docs/images/albums.png)

<details>
<summary>More screenshots</summary>

| | |
| :---: | :---: |
| ![The Artists screen](docs/images/artists.png) | ![The Artist page screen](docs/images/artist.png) |
| Artists | Artist page |
| ![The Album page screen](docs/images/album.png) | ![The Discover screen](docs/images/discover.png) |
| Album page | Discover |
| ![The Add music screen](docs/images/search.png) | ![The Import screen](docs/images/import.png) |
| Add music | Import |
| ![The Downloads screen](docs/images/downloads.png) | ![The Tidy up screen](docs/images/tidy.png) |
| Downloads | Tidy up |
| ![The Settings screen](docs/images/settings.png) |  |
| Settings |  |

Select an image to see it at full size.

</details>

The artists, albums, and covers in the screenshots are fictional.

## Why vibedigger

- **Light.** 24 MB of memory when idle and at most 38 MB with 100,000 songs, so it suits a home server.
  ([How this was measured](docs/development.md#memory-benchmark))
- **Simple.** One container, one web page, one job. It is opinionated, so there is little to configure.
- **Careful.** A download must [pass its checks](docs/user-guide.md#how-vibedigger-checks-a-file)
  before it enters your library.
- **Fits your setup.** It works with your media server. It notifies Plex. Jellyfin and Navidrome should
  find new songs with their own scan, but this is untested.

## Try it

```sh
mkdir config
docker run -p 127.0.0.1:8077:8077 -v ./config:/config -v /path/to/data:/data \
    ghcr.io/nhannb/vibedigger:latest
```

Or with Docker Compose, save this as `compose.yaml` and run `docker compose up -d`:

```yaml
services:
  vibedigger:
    image: ghcr.io/nhannb/vibedigger:latest
    restart: unless-stopped
    user: "1000:1000"
    ports:
      - "127.0.0.1:8077:8077"
    volumes:
      - ./config:/config
      - /path/to/data:/data
```

Replace `/path/to/data` with the folder that contains your `music` folder, then open
<http://127.0.0.1:8077>. User 1000 must be able to write to both folders. To add downloads, use the
[full Compose file](compose.example.yaml).

AI agents wrote most of this project, with some human review. It is new, so keep a backup of your music.
The published image supports x86-64 only.

## Scan and verify an existing library

Run `vibedigger scan --verify` to index the music folder and check unchecked audio files
with the same checks used for downloads. Configure AcoustID to check recording matches.
The scan records the result for each file in the database. It does not retag, move, or
quarantine files. A fresh import can use a separate `VIBEDIGGER_DATA_DIR` and a read-only
music mount. The command does not start automatic maintenance.

## Preview recording and album matches

Run `vibedigger preview > preview.ndjson` with the existing database and music folder available.
The command opens the index read-only, reads the tags of the files and compares recording
links in temporary tables. It skips migrations, scans, provider requests and maintenance.

Each line but the last describes one artist. The coverage counts are track positions with a file on another
album, including other editions. A single file may cover several positions. In `changes`,
`review` means a possible match that album completion skips. `in_completion` checks the individual
edition before any redirect to the chosen target. No downloads are queued.

The `local` list compares folder-only editions with potential matches. A shared release ID requires
every available file on both local editions to agree. A related edition may have different tracks.
Check conflicting IDs, unreadable tags and locked choices before deciding. An empty candidate list
means there was insufficient evidence in the stored catalogue. The report never merges albums.

The last line holds a `summary`. Each entry has a `count` and a list: audio files, album folders,
files known as missing, songs with files on two or more albums (and those under two album artists),
file names ending in " (N)", albums in more than one folder, folders with pictures and no audio, and
owned albums with no cover address. Disc folders count as one folder: those named like "CD 1" or
"Disc 2" under the same parent. "Box (CD 1)" and "Box (CD 2)" side by side are two folders, and so
are "CD1/FLAC" and "CD2/FLAC". A file with no known length is in neither song count. Files are the same song if
their lengths are at most 3 seconds apart and they share an ISRC, a recording ID, or the title and
main artist. Files come from the index, so scan first; picture folders come from the music folder.
Run the same command again after a change to compare the counts, for
example with `tail -n 1 preview.ndjson | jq '.summary | map_values(.count)'`.

The summary also reads every file's tags. It lists each folder whose files disagree in album, album
artist, year or MusicBrainz release ID, with each value and the number of files that have it. A
`null` value counts the files without that tag or with one that cannot be used, such as a date with
no year, two release IDs in one tag or an album that is not valid text. Values are compared exactly
as written, so the same name in composed and decomposed Unicode ("é" as one character or as two)
counts as two values, because a media server may tell them apart too. It lists release IDs found in
more than one folder, and files that cannot be read, which are left out of both lists.

Reading every file takes a while on a large library. `vibedigger preview --no-tags` opens no music
file. It uses only the index and the names in the music folder. The lines for the artists then have
no `local` list, and the summary has neither this part nor its three entries. Any other option is
refused.

## Learn more

- [User guide](docs/user-guide.md): install, set up downloads, and compare with beets
- [Concepts](docs/concepts.md): files, editions, and downloads
- [Development](docs/development.md): build, test, and change the code

## Credits and license

vibedigger started from [SoulSync](https://github.com/Nezreka/SoulSync), by Nezreka, and ports its rules
for matching, editions, and quality. We have great respect for [beets](https://github.com/beetbox/beets)
and learn from it. vibedigger is not affiliated with either project.

vibedigger includes no music and no download sources. Download and share only what you have the right
to. Released under the [MIT License](LICENSE). The SoulSync notice is in [NOTICE](NOTICE).
