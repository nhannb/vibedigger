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

- The song count on the card comes from the edition that is being completed: the one that you have
  most files of, or else the most complete one.
- A song that you have from any edition counts.
- Albums that have the same title and the same songs also share a card, even if they were released
  years apart.

Once you have files of an edition, it stays the one that is completed, even if a service lists a
fuller one later. You can choose a different edition on the album page.

## One copy of each song

vibedigger places a song in one location: the edition of its album that is being completed. If you already have
the song on another release, vibedigger counts it as owned and does not download it again.

## File checks

vibedigger checks every downloaded file before adding it to the library: that it can be decoded, that
its length fits, that a lossless file was not made from a lossy one, and, with AcoustID, that it is the
song that you wanted. See [How vibedigger checks a file](user-guide.md#how-vibedigger-checks-a-file).

A rejected file goes to the **Quarantine**. An accepted file receives tags, a cover, and a file name.
If Plex is configured, vibedigger waits until a folder has gone three minutes without another
change before asking Plex to scan it. Each folder has its own timer. The import does not wait for
Plex. Scans started by Plex itself run independently.

## Changes to your files

vibedigger changes an existing file only when you approve the change on a page, or after you turn on
the matching automatic task in **Settings**.

- Replaced and removed files move to the **Recycle bin** and can be restored for 30 days.
- Tag corrections cannot be undone.
- In slskd, vibedigger changes only the searches and transfers that it started.
- In qBittorrent, vibedigger changes only the torrents that have its tags.
