# Working on vibedigger

Before pushing: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`. After changing
`web/`, also `npm --prefix web run check`, `npm --prefix web test` and `npm --prefix web run build`.

- `src/rules/` holds pure decisions translated from SoulSync. They do no I/O and must match the
  recorded answers in `tests/golden/`. If a test there fails, fix the Rust. Never edit an answer
  file by hand: see `tools/golden/README.md`.
- Compile translated patterns with `text::pattern`, which keeps Python's meaning of `\w` and `\s`.
- Only `src/providers/` may name an outside service such as Plex or ListenBrainz. Everything else
  uses the traits in `src/contracts.rs`.
- Paths in the database are `LibraryPath`: relative to the music folder.
- Never edit a migration that is on `main`. Add a new one.
- `web/` is plain Svelte 5 and Vite, without SvelteKit. It builds to static files that go into the
  Rust program, so no Node runs on the server.
- Follow [DESIGN.md](DESIGN.md) when you change the web pages. Change it in the same commit as a
  change to what it describes.
- Memory is a feature: idle under 30 MB, as `tools/memory/measure.py` measures it. Write
  long lists straight to the response, and keep to the four database connections.
- Tests never touch a real music folder or a live service.
- Commit in small steps that each build and pass.
