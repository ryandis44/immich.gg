# immich.gg

Rust (Axum, sqlx) backend in `src/`, SvelteKit 3 single-page app in `web/`, Compose example in
`deploy/compose/`.

## Working agreement

- Build one phase per run (table in `README.md`); do not start the next until asked.
- The repository is public: no private hostnames, keys or people's names.
- Dependencies must be at least 7 days old (`.cargo/config.toml`, `web/.npmrc`).
- Everything configurable beyond the database and `APP_SECRET_KEY` is a tunable
  (`src/tunables.rs`), so that it can be overridden with `IGG_<KEY>`.
- Never edit an applied migration; add a new one in `migrations/`.
- Traffic goes through Cloudflare: uploads must be chunked.
- Use the existing Compose project in `deploy/compose` (and its `.env`); do not create another one.
- Anything from Immich is per user: scope every library query by `user_id`.

## Public links

- `/s/*` and `/api/share/*` are the only unauthenticated reads. Never add people, file names or
  owner details to what they return, and keep tokens out of logs.
- Whether a browser can play a file is decided by trying it, never from a list of formats.

## Immich API notes (4.0)

- Page searches with `filter` and `nextCursor`. The legacy `albumIds` parameters page with
  `nextPage`, so following only `nextCursor` silently stops at one page.
- `filter` searches also return trashed assets; skip them.
- Tags for many assets: `POST /tags/assets/search`. No endpoint reports video codecs.
- A range that starts past the end of a file is answered with 404, not 416.

## Development on Windows

The toolchain lives in WSL; run commands with `wsl -e bash -s` and
`PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"`. Set
`CARGO_TARGET_DIR=$HOME/.cache/immichgg-target` (building on `/mnt/c` is slow).

Without Docker, user-space PostgreSQL 18 and Valkey are in `~/.local/opt/devdb`:

```sh
~/.local/opt/devdb/start.sh   # PostgreSQL on 55432, Valkey on 56379
TEST_DB_PORT=55432 TEST_VALKEY_PORT=56379 cargo test
```

On Windows, keep shell commands under about 8 KB, and convert files written by editor tools to LF.

## Checks before finishing

```sh
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
cd web && npm run lint && npm run check && npm test && npm run build
```
