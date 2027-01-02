# M3: Covers that always load

## Goal

Every page shows the local cover when there is one, and still works when every image service is blocked.

## Current code

- `web/album.rs::folder_cover` serves only `cover.jpg`, refusing links that leave the music folder.
- Pages use `album.cover_url ?? /api/albums/{id}/cover`, so a broken online address hides the local cover.
  Covers inside audio files, `folder.jpg` and `cover.png` are never shown.
- `web/covers.rs` caches 200 MB, but only for Cover Art Archive (`Pictures::is_slow`). Deezer and iTunes
  pictures load in the browser. A missing picture is kept for a day; a failure is not kept.
- `musicbrainz.rs` gives every release group a cover address, whether a cover exists or not.
- Nothing writes `cover.jpg`. Imports embed the picture in the file.

## Requirements

- **M3-R1** `GET /api/albums/{id}/cover` answers with an image or a clean `404`. It never redirects and
  never answers `502` for a cover.
- **M3-R2** It tries, in order: a picture file in the album folder (`cover.jpg`, `cover.png`, `folder.jpg`,
  `folder.png`, any case), the front cover inside one of the album's files, the online cover of this album,
  then of the other editions in its family. A source that fails or is broken is skipped. A disc folder also
  looks in its parent. If the folder of the picture file holds songs of more than one album, the front
  cover inside the album's files goes before it.
- **M3-R3** Local sources keep today's safety rules: no path from the request, no link that leaves the
  music folder, no picture from the music folder's root, and the content decides the type (JPEG, PNG, GIF).
- **M3-R4** `?size=small` asks the service for its small picture, for cards and rows. Local pictures are
  served as they are. The app never resizes an image.
- **M3-R5** All online pictures, from every service, go through the existing 200 MB cache. A missing picture
  is remembered for one day, and a failed request for five minutes. A service that fails does not delay
  other covers beyond one request timeout, and a cached picture is served while it fails.
- **M3-R6** No API answer holds a picture address of a service. Albums and releases that are stored use the
  cover route. Results that are not stored (search, import candidates, unknown artists) get an address of
  this server. The server fetches only hosts that a provider names as its picture hosts.
- **M3-R7** `GET /api/artists/{id}/portrait` works the same way for stored portraits, with no local source.
  `Portrait.svelte` shows initials on `404`.
- **M3-R8** An import saves the picture that it already fetched as `cover.jpg` in the album folder, if the
  folder has no picture file. It is written atomically, overwrites nothing, and a failure does not fail the
  import. Plex is told through the existing `changed_folder` list. Existing folders are not filled in by an
  upgrade.
- **M3-R9** `Cover.svelte` shows the title sleeve on `404`, and tries again when the page is opened again.
  The response allows the browser to keep a picture for an hour and a `404` for five minutes.

- **M3-R10** Cover files and cached pictures are streamed from disk and need no slot. Embedded and fetched
  pictures are held in memory in at most 4 slots. A request waits for a slot before it reads or fetches one,
  and keeps it until the body is sent. Fetches use at most 2 of the 4, so embedded covers always have some.
  Reading a picture out of a file takes two slots, because the file's tags are in memory beside it, and the
  picture then keeps one. So at most 3 embedded pictures wait to be sent. A send that stalls for 30 s is
  ended. A fetched picture over 5 MB is dropped.
- **M3-R11** After a connection failure or a timeout, that service is not asked again for one minute.

## Acceptance

| Case | Given | When | Then | Level |
| --- | --- | --- | --- | --- |
| A1 | a broken online address and a local `folder.jpg` | cover asked | the local picture | integration (`tests/api.rs`) |
| A2 | no picture file, a cover inside a file | cover asked | that picture | integration |
| A3 | only a sister edition has a cover online | cover asked | it is served from this server | integration |
| A4 | a stand-in that errors | asked twice within 5 minutes | `404`, one request | integration |
| A5 | a link `cover.jpg` that points outside | cover asked | not served | integration |
| A6 | an address of a host no provider names | asked | `404`, no request | integration |
| A7 | any API answer with albums or artists | inspected | no `http://` or `https://` picture address | integration |
| A8 | a folder with a hand-made `cover.jpg` | a song imports | the file is unchanged | integration |
| A10 | 24 clients ask for large embedded pictures and read slowly | at once | never more than 4 bodies held; all finish or end | integration |
| A9 | all image services blocked | each page is opened | local covers, sleeves, initials; no broken image icon | integration (the answers) and manual |
| A11 | a service that times out | covers of two albums asked within a minute | it is asked once | integration |

## Out of scope

Resizing or converting. Choosing covers by hand. Artist pictures from the music folder. Audio previews,
which still load from their service.

## Memory

Files from disk are streamed. One embedded picture is read at a time, and one over 5 MB is skipped. A
downloaded picture over 1 MB is served but not cached, as today. M3-R10 bounds the bodies. `measure.py`
limits and S-R7 apply; add cover requests to its 24-client run and to the S-R7 run.

## Migration

None. The cache folder keeps its layout.

## Rollback

Revert. `cover.jpg` files that imports saved stay; they do no harm.

## PRs (each base `main`)

1. Local sources on the album route (R1–R3, R10).
2. Cache for all services and failure memory (R4, R5, R11).
3. No service addresses in answers, portraits, pages (R6, R7, R9).
4. Save `cover.jpg` on import (R8). Merge after M2's stored folder.
