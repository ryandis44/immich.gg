CREATE TABLE tunables (
    variable   text PRIMARY KEY,
    value      text NOT NULL,
    updated_at timestamptz NOT NULL DEFAULT now(),
    updated_by text
);

CREATE FUNCTION tunables_notify() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM pg_notify('tunables_changed', '');
    RETURN NULL;
END
$$;

CREATE TRIGGER tunables_changed
    AFTER INSERT OR UPDATE OR DELETE OR TRUNCATE ON tunables
    FOR EACH STATEMENT EXECUTE FUNCTION tunables_notify();

CREATE TABLE users (
    id            uuid PRIMARY KEY DEFAULT uuidv7(),
    oidc_issuer   text NOT NULL,
    oidc_subject  text NOT NULL,
    username      text NOT NULL,
    display_name  text,
    email         text,
    role          text NOT NULL CHECK (role IN ('admin', 'user')),
    created_at    timestamptz NOT NULL DEFAULT now(),
    last_login_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (oidc_issuer, oidc_subject)
);
