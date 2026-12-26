# immich.gg

A self-hosted, gaming-focused frontend for [Immich](https://immich.app). Organize, enrich, browse
and share your game clips and screenshots in their original quality without duplicating your media.

**Status: phase 3 of 5, plus the extras of phase 4.** Link your Immich API key, choose albums,
browse your clips and screenshots by game, person, type and year, play them, title them, collect
them, and share them with public links. Grafana dashboards and the Helm chart are still to come.

Needs Immich 4.0 or newer.

| Phase | Contents |
| --- | --- |
| 1 | Skeleton, CI and tests, tunables, setup screen, Keycloak sign-in, Compose example |
| 2 | Immich API keys (with a per-permission check), sync and browsing |
| 3 | Player, public share links with expiry and revocation, rich Discord embeds |
| 4 | Extras (titles, collections, game art), Grafana dashboards, Helm chart |
| 5 | Chunked uploads and metadata editing |

Immich owns the media, tags and people. immich.gg stores only what it adds.

## Try it with Docker Compose

```sh
cd deploy/compose
cp .env.example .env
# set APP_SECRET_KEY (openssl rand -base64 32), DB_PASSWORD and IGG_IMMICH_URL
docker compose up -d --build
```

Open <http://localhost:8080> and sign in as `admin` or `user` (password `demo`). With
`IGG_IMMICH_URL` left empty you get the setup screen instead; its token is in
`docker compose logs immichgg`.

`COMPOSE_PROFILES` in `.env` picks what Compose runs besides immich.gg:

| Profile | Service | To use your own instead |
| --- | --- | --- |
| `postgres` | PostgreSQL 18 | `DB_HOST`, `DB_PORT`, `DB_NAME`, `DB_USER`, `DB_PASSWORD` |
| `valkey` | Valkey | `IGG_VALKEY_HOST`, `_PORT`, `_USERNAME`, `_PASSWORD`, `_TLS` |
| `keycloak` | Keycloak (development mode) | `IGG_KEYCLOAK_URL`, `_REALM`, `_CLIENT_ID`, `_CLIENT_SECRET` |
| `immich` | Immich | `IGG_IMMICH_URL` |
| `traefik` | Traefik | route to port 8080; see the labels on `immichgg` |
| `monitoring` | Prometheus and Grafana | scrape `immichgg:9090/metrics` |

The bundled services are for trying things out: plain HTTP and example passwords.

## Your library

Under **Account**, each user links their own Immich API key and picks albums. Create the key in
Immich under *Account settings > API keys* with:

| Permission | Used for |
| --- | --- |
| `asset.read` | Listing clips and screenshots |
| `asset.view` | Thumbnails and previews |
| `asset.download` | Originals (playback and sharing, phase 3) |
| `album.read` | Choosing albums |
| `tag.read` | Games |
| `person.read` | People |
| `user.read` | Optional: shows whose key is linked |

*Test key* shows which of these are granted; a key missing a required one is not saved.

Games are the tags below `Video Games` (for example `Video Games/Rocket League`), people are the
named people Immich knows. immich.gg copies this metadata into PostgreSQL every
`SYNC_INTERVAL_MINUTES`, or on *Sync now*. The pictures and videos stay in Immich and are fetched
with your own key; only you see your library. Unlinking removes everything that was copied.

Immich only lets a key read the tags of its own uploads, so other people's items in a shared album
appear without a game.

## Titles and collections

These live in immich.gg's database; nothing is written to Immich. They are kept if you unlink your
API key.

- Give any item your own title and description in the viewer.
- A collection is a hand-picked set across games, such as *Best of 2026*. Add items from the viewer,
  and filter the library by collection.
- A collection can be shared with one link. It shows whatever the collection holds at the time,
  **including items added after the link was made**.

## Game art

The *Games* page can show cover art from [SteamGridDB](https://www.steamgriddb.com),
[IGDB](https://www.igdb.com), or both with a switch. An administrator adds the credentials under
*Settings*:

- SteamGridDB: an API key from your account preferences. Its terms allow personal, non-commercial
  use.
- IGDB: the client ID and secret of an application registered at
  [dev.twitch.tv](https://dev.twitch.tv/console/apps) (needs a Twitch account with two-factor
  authentication).

Art is looked up by the game's tag name, in the background, and the browser loads it from the
source's servers. A game neither source can match keeps one of your own pictures. A wrong match
cannot be corrected by hand yet; renaming the tag in Immich searches again.

## Playback and sharing

Clips play from the original file. If the browser cannot show it (HEVC without a decoder, AVI), the
player switches to Immich's H.264 copy by itself; *Compatible* selects it by hand. immich.gg never
transcodes, so the copy's quality is whatever Immich's video transcoding settings produce.

Any item or collection can have public links that expire (1 hour to 30 days, or never) and can be revoked, from
the viewer, *Collections* or **Shared**.

- A visitor gets the original file, **including any metadata embedded in it**, plus the game and
  capture date, and your title and description. Names of people, file names and your name are not
  shown.
- Links pasted into Discord embed the picture, or a player. A clip that is 8-bit H.264 with AAC
  sound and no larger than `EMBED_MAX_ORIGINAL_MB` plays in full quality; anything else plays
  Immich's copy. immich.gg finds this out from the file's header when it is shared. Discord itself
  stops at 500 MiB.
- A link stops working when its item leaves your library (at the next sync), and is deleted when you
  unlink your API key. Discord may keep a preview it has already fetched.
- Set `PUBLIC_URL` if you create links on a hostname that visitors cannot reach.
- Shared media is sent with `Cache-Control: private, no-store`, so a proxy does not keep it after a
  link is revoked. Do not override that with a cache rule.

## Configuration

Only the database connection and `APP_SECRET_KEY` must come from the environment. Everything else is
a **tunable**: stored in the `tunables` table, edited in the setup screen or under Settings, and
picked up by every running instance without a restart (also when you change the table with `psql`).

Setting `IGG_<KEY>` pins a tunable from the environment; it then shows as locked in the UI.

### Environment

| Variable | Default | |
| --- | --- | --- |
| `DB_HOST`, `DB_NAME`, `DB_USER`, `DB_PASSWORD` | required | The role must own the database |
| `APP_SECRET_KEY` | required | 32+ characters; encrypts secrets in the database and Valkey |
| `DB_PORT` | `5432` | |
| `DB_SSLMODE` | `prefer` | |
| `DB_MAX_CONNECTIONS` | `10` | |
| `SETUP_TOKEN` | generated | 16+ characters |
| `LISTEN_ADDR` | `0.0.0.0:8080` | |
| `METRICS_ADDR` | `0.0.0.0:9090` | `off` disables it. Do not expose it publicly |
| `STATIC_DIR` | `web/build` | `/app/web` in the image |
| `TRUSTED_PROXIES` | private ranges | CIDRs whose `X-Forwarded-*` headers are believed |
| `LOG_LEVEL` | `info` | |
| `LOG_FORMAT` | `text` | or `json` |

`DB_PASSWORD`, `APP_SECRET_KEY`, `SETUP_TOKEN` and secret tunables also accept `<NAME>_FILE`.

### Tunables

| Key | Default |
| --- | --- |
| `KEYCLOAK_URL`, `KEYCLOAK_REALM`, `KEYCLOAK_CLIENT_ID`, `KEYCLOAK_CLIENT_SECRET` | required |
| `KEYCLOAK_INTERNAL_URL` | same as `KEYCLOAK_URL` |
| `KEYCLOAK_ROLE_CLAIM` | `immichgg_role` |
| `VALKEY_HOST` | required |
| `VALKEY_PORT` | `6379` |
| `VALKEY_USERNAME`, `VALKEY_PASSWORD` | none |
| `VALKEY_TLS` | `FALSE` |
| `VALKEY_DATABASE` | `0` |
| `VALKEY_KEY_PREFIX` | `igg:` |
| `IMMICH_URL` | required |
| `GAME_TAG_ROOT` | `Video Games` |
| `SYNC_INTERVAL_MINUTES` | `15` |
| `PUBLIC_URL` | the address in use |
| `EMBED_MAX_ORIGINAL_MB` | `500` |
| `STEAMGRIDDB_API_KEY` | none |
| `IGDB_CLIENT_ID`, `IGDB_CLIENT_SECRET` | none |
| `SESSION_MAX_HOURS` | `720` |

## Keycloak

1. Create an OpenID Connect client with **client authentication** and the **standard flow** on.
2. For every hostname immich.gg is reached at, add `https://<host>/api/auth/callback` to
   *Valid redirect URIs* and `https://<host>/` to *Valid post logout redirect URIs*.
3. Set *Backchannel logout URL* to `https://<host>/api/auth/backchannel-logout` (any address
   Keycloak can reach), with *session required* on.
4. Create the client roles `admin` and `user`, and assign them to users or groups.
5. In the client's dedicated scope add a **User Client Role** mapper for this client:
   - Token claim name: `immichgg_role`
   - Multivalued and *Add to ID token*: on

Anyone without the claim is refused. Role changes apply within one access token lifetime.

Sessions last as long as Keycloak keeps refreshing them, so the realm's *SSO Session Idle* (30
minutes by default) is also how long an idle visitor stays signed in. Raise it, or enable *Remember
me*, for longer sessions.

## Valkey

An ACL user limited to the key prefix is enough:

```
user immichgg on >PASSWORD ~igg:* &igg:* +@all -@dangerous +info
```

Use `maxmemory-policy volatile-lru`, and `appendonly yes` so a restart does not sign people out.
Nothing in Valkey needs backing up.

## Reverse proxy and backups

immich.gg builds its redirect URLs from the request, so it works at several hostnames. The proxy must
pass `Host` and `X-Forwarded-Proto` (Traefik does), and its address must be in `TRUSTED_PROXIES`.

All durable state is in PostgreSQL. Back up the database, and keep `APP_SECRET_KEY` with your
configuration: without it the stored secrets must be entered again.

Health checks: `/healthz` (process) and `/readyz` (database and Valkey).

## Development

Needs Rust (version in `rust-toolchain.toml`), Node 26, PostgreSQL 18 and Valkey.

```sh
cargo test                                  # unit and integration tests
cd web && npm ci && npm run check && npm test && npm run build
```

Integration tests create and drop their own databases. Point them elsewhere with `TEST_DB_HOST`,
`TEST_DB_PORT`, `TEST_DB_USER`, `TEST_DB_PASSWORD`, `TEST_VALKEY_HOST` and `TEST_VALKEY_PORT`
(defaults: `postgres`/`postgres` on localhost, Valkey on 6379).

To run locally, export the required variables, run `cargo run`, and in `web/` run `npm run dev`.

Browser tests run against the Compose stack:

```sh
cd deploy/compose
# A fresh stack with its own Immich; the first test runs the setup screen.
docker compose --env-file .env.e2e up -d --build immichgg keycloak immich-server
cd ../../web && npx playwright install --with-deps chromium chrome && npm run test:e2e
```

## License

[Apache-2.0](LICENSE)
