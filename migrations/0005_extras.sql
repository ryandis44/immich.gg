-- What immich.gg adds of its own. It is keyed to the user rather than the linked account, so it
-- survives unlinking an API key; public links to it still do not.
CREATE TABLE asset_titles (
    user_id     uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    asset_id    uuid NOT NULL,
    title       text,
    description text,
    PRIMARY KEY (user_id, asset_id)
);

CREATE TABLE collections (
    id      uuid PRIMARY KEY DEFAULT uuidv7(),
    user_id uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    name    text NOT NULL
);
CREATE UNIQUE INDEX collections_by_name ON collections (user_id, lower(name));

CREATE TABLE collection_items (
    collection_id uuid NOT NULL REFERENCES collections ON DELETE CASCADE,
    asset_id      uuid NOT NULL,
    -- Names the item on a public page without giving away its Immich ID.
    public_id     uuid NOT NULL UNIQUE DEFAULT gen_random_uuid(),
    PRIMARY KEY (collection_id, asset_id)
);

ALTER TABLE shares
    ALTER COLUMN asset_id DROP NOT NULL,
    ADD COLUMN collection_id uuid REFERENCES collections ON DELETE CASCADE,
    ADD CONSTRAINT shares_one_target CHECK (num_nonnulls(asset_id, collection_id) = 1);

-- Cover art per game name, the same for everyone. A NULL url means none was found.
CREATE TABLE game_art (
    source     text NOT NULL,
    game       text NOT NULL,
    url        text,
    checked_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (source, game)
);
