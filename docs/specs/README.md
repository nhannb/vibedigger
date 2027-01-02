# Specs: one album, one folder, and what follows

Specs for the next milestones of vibedigger. Each file states requirements with stable IDs, acceptance
cases, limits, migration, rollback and a split into small pull requests. Do not renumber an ID. Add a new
one, or mark an old one as withdrawn.

| Order | Spec | Lane |
| --- | --- | --- |
| 1 | [M0: Measure the library](m0-report.md) | A |
| 2 | [M2: One album, one folder](m2-album-folder.md) | A |
| 3 | [M1: One song, one file](m1-one-file.md) | A |
| – | [M3: Covers that always load](m3-covers.md) | B |
| – | [M4: A real player](m4-player.md) | C |
| after M4 | [M5: Settings and playlists](m5-settings-playlists.md) | C |

The lanes run in parallel. Inside lane A the order is M0, M2, M1: a split or joined album also makes
songs look duplicated, so albums are made consistent first.

## Boundaries

| Lane | Owns | May not touch |
| --- | --- | --- |
| A | `src/library/`, `src/jobs/downloads.rs`, `src/jobs/tidy.rs`, `src/db/`, `src/web/tidy.rs`, `web/src/pages/Tidy.svelte` | cover serving |
| B | `src/providers/pictures.rs`, `src/web/covers.rs`, `src/web/album.rs` (`folder_cover` and its route), `web/src/lib/Cover.svelte`, `Portrait.svelte`, `thumbnail.ts` | database migrations |
| C | `web/` only, apart from the additions named in M4-R2 and M5-R5 | library or job code |

Files that more than one lane changes, and who yields (rebases and keeps the other's behaviour):

| File | Lanes | Rule |
| --- | --- | --- |
| `src/jobs/downloads.rs` | A, B (save `cover.jpg`, M3-R8) | B yields. B adds one call after the move and nothing else. |
| `src/library/moves.rs` | A, B | B yields. |
| `src/web/album.rs` | A (edition switch, keep copies), B (`folder_cover`) | Separate functions. The second to merge rebases. |
| `src/web/mod.rs` | A, B, C (routes) | Add a line only. |
| `src/web/playlists.rs` | B (cover addresses), C (M4-R2 fields) | C yields. |
| `src/web/library.rs`, `artist.rs`, `search.rs`, `discovery.rs` | B, C | C yields. |
| `web/src/pages/Album.svelte` | A, B, C | C yields to both, B yields to A. |
| `web/src/pages/Playlists.svelte`, `web/src/lib/api.ts` | B, C | C yields. |
| `DESIGN.md`, `docs/user-guide.md`, `CHANGELOG.md` | all | Edit only your own sections. |

## Shared contract

**Covers.** `GET /api/albums/{id}/cover` always answers with an image or a clean `404`. The server decides
where the image comes from. A page never loads, and never receives, a picture address of an outside
service. Until M3 lands, lanes A and C use this route as it is.

## Rules for every milestone

- **S-R1 Nothing changes by itself.** An upgrade rewrites, moves or deletes no music file. Existing music
  changes only after a preview that the user accepts. Automatic tasks count as consent only if the user
  turned them on after the upgrade (M2-R16).
- **S-R2 Undo.** Every move of existing music can be undone: a run with **Undo** in Library care, a
  recycled file with **Restore**. Both keep today's 30 days.
- **S-R3 Never overwrite.** No file takes the place of another, and no new name gets "(2)" (M1-R9).
- **S-R4 AcoustID.** Only the existing client (`src/providers/acoustid.rs`). One request at a time and at
  most 3 per second. Look up only new downloads and checks that the user starts. Store the result, so a
  file is never asked about twice. Back off on a rate-limit answer. Never look up the whole library.
  Compare uncertain pairs locally, with no request. Tests never call the service. Never log a key.
- **S-R5 Additive database changes.** New columns, tables and indexes. The one exception is the rebuild in
  M2 that widens the allowed values of `plan.task`, as migration 011 did.
- **S-R6 Public repository.** Tests and docs use made-up artists and albums. No details of a real
  library, host or measurement.
- **S-R7 Memory with ffmpeg.** The app and ffmpeg together stay under 200 MB of memory, not counting file
  cache, with 100,000 songs while a download is checked, a pair is fingerprinted and covers are served. At
  most one ffmpeg runs in the whole app: `library/measure.rs` holds one slot for every caller. CI measures
  this in the built image. Lane A's first PR adds the slot and the CI run; M1 (fingerprint) and M3 (covers)
  add their load to it.
- **S-R8 Frozen hooks.** A migration hook uses only tables and columns that exist at its position. It has
  its own copy of the logic and queries and calls no function that later work may change. Entry 019 calls
  `catalogue::link_songs` today, so the first PR that changes it gives the entry that copy.

## Migrations

`src/db/mod.rs` gives `rusqlite_migration` a list, and `PRAGMA user_version` is a position in that list.
Names and numbers of files play no part, so a gap in the numbers is not a gap in the list.

- The list has 19 entries. Position 019 is the hook that relinks songs and has no SQL file.
- Position 020 is used by an unmerged local experiment. A database that ran it has `user_version` 20, so a
  real migration at position 20 would be skipped there without a message.
- Therefore the first lane A migration PR adds an empty entry at position 20 (`M::up_with_hook("", …)`),
  and new migrations start at **021**. The file number equals the position.
- Column and table names must be new. The experiment creates the table `recording_choice` and the view
  `active_recording_choice`, so neither name is free.
- Only lane A adds migrations. What a released migration does is never changed (S-R8 moves code only).
- The numbers in M1 and M2 follow the planned merge order. If PRs merge in another order, renumber before
  merging: a new entry always goes last.

An older program refuses to open a newer database. Rolling back a release with a migration therefore means
moving files back with Undo **before** the older program starts, then restoring the copy that M2-R17
makes. Rename or remove that copy after restoring it, so that the next upgrade makes a fresh one.

## Process

- Tests first. Each code PR has a commit with failing tests before the change. The PR body lists
  requirement ID → test.
- No test is skipped or weakened. Where a spec changes behaviour that a test asserts, the PR changes that
  assertion to the new behaviour and says so in its body.
- `tests/golden/` stays untouched. `src/rules/` keeps matching SoulSync's recorded answers. New matching
  behaviour goes in a layer outside `src/rules/`.
- Checks: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` (CI uses Rust 1.97),
  `cargo test`, `npm --prefix web run check`, `npm --prefix web run build`.
- Lanes A and B also run `python3 tools/memory/measure.py` (Linux only): idle 30 MB, 24 clients 50 MB,
  work 100 MB, with 100,000 songs. ffmpeg is not counted there.
- Every merge to `main` publishes the `latest` image, so each PR must be safe to release on its own.
- Every PR has base `main`. PRs are never stacked. A later PR waits until the earlier one is merged.
- Lane C keeps the Dark, Light and NG+ themes, using the variables in `web/src/app.css`. M4 and M5 are
  checked against the mock-ups in [mockups/](mockups/). They show layout and hierarchy in the Dark theme
  with made-up names. Use the app's own tokens, components and icons (DESIGN.md), not the mock-ups' CSS.
  Where a mock-up and a spec differ, the spec wins.
