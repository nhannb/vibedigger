# vibedigger

vibedigger is a small, self-hosted app that completes your music library. It shows which songs you are
missing from each artist, downloads them through [slskd](https://github.com/slskd/slskd) (Soulseek) or
torrents, checks each file, and adds it to your music folder. It works alongside the media server that
you already use, such as Plex, Jellyfin, or Navidrome.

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

## Opinionated by design

vibedigger makes some choices for you, so that there is less to configure.

- **It does one job.** It completes and tidies a music library. It is not a media server.
- **One copy of each song is enough.** A song that you have on another edition is not downloaded again.
- **The most complete edition wins.** You can pick another on the album page.
- **A download must pass its checks** before it enters your library.
- **You approve changes to your files.** Automatic tasks are off until you turn them on.
- **No plugins and no playlists.** Fewer parts mean less to set up and maintain.

## Simple to run

- **One container.** The web pages and the database are built in. You do not need a separate database
  server.
- **Web pages for daily use.** You search, download, import, and tidy up in a browser.
- **No setup needed to look around.** Point it at a music folder and open the page. Add slskd or
  torrents when you want downloads.
- **Ordinary files.** Your library stays as folders of audio files with tags and covers.

## Works with your media server

vibedigger does not replace your media server. It writes files to your music folder, and your media
server plays them.

| Media server | How new songs appear |
| --- | --- |
| Plex | vibedigger tells Plex which folder changed. |
| Jellyfin, Navidrome | The server should find the songs when it scans the same folder. This has not been tested. |

## Before you use vibedigger

- **AI agents wrote most of the code and documentation.** A person reviewed some of it, not all of it.
  The project has automated tests. Keep a backup of any music that you cannot replace.
- **The project is new.** It has had little use with large, real music libraries.
- **The published Docker image supports x86-64 only.** For other processors, you must build the image
  yourself.

## Memory use

| State | Memory |
| --- | --- |
| Idle | 24 MB |
| 24 clients reading lists | 26 MB |
| Scanning, searching, and importing | 38 MB at most |

Measured with a generated library of 100,000 songs on x86-64. These figures do not include ffmpeg,
slskd, or your media server. See the [benchmark](docs/development.md#memory-benchmark).

## What vibedigger does

- Shows which albums and songs of an artist you have, and which you are missing.
- Downloads missing songs one at a time, and treats a song on several editions of an album as one song.
- Decodes each download, detects FLAC files that were made from MP3 files, and, if you configure
  AcoustID, confirms which song the file contains.
- Imports your own files, and lists proposed changes before it renames, retags, or removes anything.

vibedigger does not play video or stream to mobile apps. The play
button on an album page is for checking a song. Use a media server to listen.

## Quickstart

This command starts vibedigger so that you can view an existing library. It does not set up
downloads.

1. Create a folder for the configuration. User 1000 must be able to write to it.

   ```sh
   mkdir config
   ```

2. Start the container. Replace `/path/to/data` with the folder that contains your `music` folder.

   ```sh
   docker run -p 127.0.0.1:8077:8077 -v ./config:/config -v /path/to/data:/data \
       ghcr.io/nhannb/vibedigger:latest
   ```

3. Open <http://127.0.0.1:8077>.

To set up downloads, follow [Install with Docker Compose](docs/user-guide.md#install-with-docker-compose).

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

## Documentation

| Document | Read it to |
| --- | --- |
| [Concepts](docs/concepts.md) | Understand how vibedigger treats your files, editions, and downloads |
| [User guide](docs/user-guide.md) | Install, configure, and use vibedigger |
| [Development](docs/development.md) | Build, test, and change the code |

## Credits

- [**SoulSync**](https://github.com/Nezreka/SoulSync), by Nezreka, is the origin of this project.
  vibedigger ports SoulSync's rules for matching, editions, and quality to Rust, and tests them against
  answers recorded from SoulSync. See [NOTICE](NOTICE).
- [**beets**](https://github.com/beetbox/beets), by Adrian Sampson and its contributors, sets the
  standard for careful music library management. We have great respect for it and learn from it.
  vibedigger contains no beets code.

vibedigger is not affiliated with SoulSync or beets.

## Legal use

vibedigger does not include any music or any list of download sources. Download and share only content
that you have the right to use under the laws where you live and the terms of each service. Soulseek
and torrents can share files from your computer with other people.

## License

vibedigger is released under the [MIT License](LICENSE). The notice for the parts that come from
SoulSync is in [NOTICE](NOTICE).
