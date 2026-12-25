# vibedigger

vibedigger is a self-hosted music library manager. It reads your music folder, compares it with what
each artist has released, and downloads the songs that you are missing through
[slskd](https://github.com/slskd/slskd) (Soulseek) or torrents. It checks each downloaded file before
adding it to your library. It is designed for small, low-cost home servers.

| | |
| :---: | :---: |
| ![The Artist page screen](docs/images/artist.png) | ![The Album page screen](docs/images/album.png) |
| Artist page | Album page |
| ![The Discover screen](docs/images/discover.png) | ![The Add music screen](docs/images/search.png) |
| Discover | Add music |
| ![The Import your files screen](docs/images/import.png) | ![The Downloads screen](docs/images/downloads.png) |
| Import your files | Downloads |
| ![The Tidy up screen](docs/images/tidy.png) | ![The Settings screen](docs/images/settings.png) |
| Tidy up | Settings |

Select an image to see it at full size. The artists, albums, and covers in the screenshots are fictional.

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

vibedigger does not play video, stream to mobile apps, manage playlists, or load plugins. The play
button on an album page is for checking a song. Use a media server, such as Plex, to listen.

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

## Compare with SoulSync and beets

[SoulSync](https://github.com/Nezreka/SoulSync) and [beets](https://github.com/beetbox/beets) can do
many things that vibedigger cannot, or cannot do as fully. The table lists those things. It is based on the README and plugin
list of each project on 25 December 2026.

| Feature | vibedigger | SoulSync | beets |
| --- | --- | --- | --- |
| Long history of use with real libraries | No | Yes | Yes |
| Uses Discogs for metadata | For imports only, with a token. Not tested with the real service. | Yes | Yes, with a plugin |
| Writes genre and ReplayGain tags | Optional, for new songs. Artist genres and per-song gain only. | Yes | Yes, with plugins |
| Converts audio files to other formats | No | When streaming | Yes, with a plugin |
| Manages playlists | No | Yes | Yes, with plugins |
| Notifies Jellyfin or Navidrome of new songs | No | Yes | Yes, with plugins |
| Downloads from sources other than Soulseek and torrents | No | Yes | No, it does not download |
| Has its own music player | No | Yes, with mobile apps | Basic web player plugin |
| Manages films, TV, podcasts, or audiobooks | No | Yes | No |
| Supports several user accounts | No | Yes | No |
| Can be extended with plugins or scripts | No | Automation rules | Yes |
| Ready to install on ARM processors | No | Yes | Yes |

- Use **SoulSync** if you want one application for all your media.
- Use **beets** if accurate tags matter most to you and you are comfortable with a command line.
- Use **vibedigger** if you mainly want to complete your albums on a server with limited resources.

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
