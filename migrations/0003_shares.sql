-- Public links to single items. A link works only while its item is in the owner's library.
CREATE TABLE shares (
    id           uuid PRIMARY KEY DEFAULT uuidv7(),
    user_id      uuid NOT NULL REFERENCES immich_accounts (user_id) ON DELETE CASCADE,
    asset_id     uuid NOT NULL,
    -- Looked up by digest; the sealed token lets the owner copy the link again.
    token_digest text NOT NULL UNIQUE,
    token        text NOT NULL,
    -- NULL never expires.
    expires_at   timestamptz,
    created_at   timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX shares_by_owner ON shares (user_id, asset_id);
