-- One linked Immich account per user. Everything synced hangs off it, so unlinking removes it all.
CREATE TABLE immich_accounts (
    user_id           uuid PRIMARY KEY REFERENCES users (id) ON DELETE CASCADE,
    api_key           text NOT NULL,
    key_name          text NOT NULL,
    immich_user       text,
    permissions       jsonb NOT NULL,
    checked_at        timestamptz NOT NULL DEFAULT now(),
    -- Bumped when the key or album selection changes, so a sync based on old input is discarded.
    generation        bigint NOT NULL DEFAULT 0,
    sync_requested_at timestamptz,
    sync_started_at   timestamptz,
    sync_lease_until  timestamptz,
    synced_at         timestamptz,
    sync_error        text
);

CREATE TABLE immich_albums (
    user_id  uuid NOT NULL REFERENCES immich_accounts (user_id) ON DELETE CASCADE,
    album_id uuid NOT NULL,
    name     text NOT NULL,
    PRIMARY KEY (user_id, album_id)
);

-- A copy of Immich's metadata, per user because tags and people differ per Immich user.
CREATE TABLE assets (
    user_id     uuid NOT NULL REFERENCES immich_accounts (user_id) ON DELETE CASCADE,
    asset_id    uuid NOT NULL,
    kind        text NOT NULL CHECK (kind IN ('image', 'video')),
    file_name   text NOT NULL,
    mime_type   text,
    width       integer,
    height      integer,
    duration_ms bigint,
    size_bytes  bigint,
    -- Immich's localDateTime: the wall clock where it was captured, expressed as UTC.
    taken_at    timestamptz NOT NULL,
    thumbhash   text,
    version     text NOT NULL,
    PRIMARY KEY (user_id, asset_id)
);
CREATE INDEX assets_timeline ON assets (user_id, taken_at, asset_id);

CREATE TABLE asset_games (
    user_id  uuid NOT NULL,
    asset_id uuid NOT NULL,
    game     text NOT NULL,
    PRIMARY KEY (user_id, asset_id, game),
    FOREIGN KEY (user_id, asset_id) REFERENCES assets ON DELETE CASCADE
);
CREATE INDEX asset_games_by_game ON asset_games (user_id, game);

CREATE TABLE people (
    user_id   uuid NOT NULL REFERENCES immich_accounts (user_id) ON DELETE CASCADE,
    person_id uuid NOT NULL,
    name      text NOT NULL,
    PRIMARY KEY (user_id, person_id)
);

CREATE TABLE asset_people (
    user_id   uuid NOT NULL,
    asset_id  uuid NOT NULL,
    person_id uuid NOT NULL,
    PRIMARY KEY (user_id, asset_id, person_id),
    FOREIGN KEY (user_id, asset_id) REFERENCES assets ON DELETE CASCADE,
    FOREIGN KEY (user_id, person_id) REFERENCES people ON DELETE CASCADE
);
CREATE INDEX asset_people_by_person ON asset_people (user_id, person_id);
