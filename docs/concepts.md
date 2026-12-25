# Concepts

This page explains how vibedigger treats your files, albums, and downloads. For instructions, see the
[user guide](user-guide.md).

## Overview

vibedigger works in this order:

1. It scans your music folder.
2. It reads the list of releases for each artist from metadata services.
3. It compares the two and shows which songs you are missing.
4. If you ask it to, it downloads missing songs.
5. It checks each file and adds the accepted files to your library.

## Library

Your music folder is the authoritative record. The vibedigger database is an index of that folder.

- A file that you move keeps its link to the song.
- A file that disappears is marked as missing. Its record is kept.
- If the folder is empty, or more than one fifth of the files (and at least 10) disappear, vibedigger
  assumes that a drive is offline. It stops the scan and changes nothing.

## Releases and editions

When you open an artist page, vibedigger reads the artist's releases if the stored list is more than
12 hours old. It reads the lists of followed artists every day.

The first of Deezer, iTunes, and MusicBrainz that knows the artist provides the main list. The other
services fill gaps. If a service does not respond, the page reports it and keeps the previous data.

An **edition** is one version of an album, such as a standard or deluxe version. Editions of one album
share one card:

- The song count on the card comes from the most complete edition.
- A song that you have from any edition counts.
- Albums that have the same title and the same songs also share a card, even if they were released
  years apart.

You can choose a different edition on the album page.

## One copy of each song

vibedigger places a song in one location: the most complete edition of its album. If you already have
the song on another release, vibedigger counts it as owned and does not download it again.

## File checks

vibedigger checks every downloaded file before adding it to the library:

| Check | Condition for acceptance |
| --- | --- |
| Decoding | ffmpeg can decode the whole file, and the length matches the song. |
| Source quality | A FLAC file was not made from an MP3 file. vibedigger detects this from missing sound above 16 kHz. |
| Song identity | AcoustID does not identify the file as a different song. This check runs only if you configure `[acoustid]`. |

If AcoustID does not recognize the sound, vibedigger imports the file and marks it as unverified.

A rejected file goes to the **Quarantine**. You can review it and import it anyway. An accepted file
receives tags, a cover, and a file name. vibedigger then tells Plex, if configured, which folder
changed. The import does not wait for Plex.

## Changes to your files

vibedigger changes an existing file only when you approve the change on a page, or after you turn on
the matching automatic task in **Settings**.

- Replaced and removed files move to the **Recycle bin** and can be restored for 30 days.
- Tag corrections cannot be undone.
- In slskd, vibedigger changes only the searches and transfers that it started.
- In qBittorrent, vibedigger changes only the torrents that have its tags.
