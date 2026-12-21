-- The push token of each session (BAR-97 spec §3.15, §3.21; BAR-31 plan R4, R5, S11). The token
-- is a credential of one installation of the app: whoever holds it can send to that phone, so no
-- route reads it back.

CREATE TABLE barras.device_tokens (
    -- One token per session, so a session's token is replaced rather than added to. A token means
    -- nothing without its session: whichever way a session is deleted, its row goes with it.
    session_id uuid PRIMARY KEY REFERENCES barras.sessions (id) ON DELETE CASCADE,
    -- The person, so that the tokens of a person are found without walking their sessions; their
    -- account deleted takes the row along too.
    user_id uuid NOT NULL REFERENCES barras.users (id) ON DELETE CASCADE,
    -- Unique, so that a phone signed in again moves its token to the new session and one phone is
    -- never sent a notification twice. At most 200 characters, `PushToken`'s own limit; the rest of
    -- its shape stays in code. Named, so that a migration that changes the limit drops it by a name
    -- this file states.
    token text NOT NULL UNIQUE
        CONSTRAINT device_tokens_token_length_check CHECK (char_length(token) <= 200),
    updated_at timestamptz NOT NULL
);

-- Serves the targets of a notification, which are a person's tokens, and the cascade that deletes
-- a person's rows (BAR-112 plan S14).
CREATE INDEX device_tokens_user_id_idx ON barras.device_tokens (user_id);

COMMENT ON TABLE barras.device_tokens IS
    'The push token of each session, at most one; unique, so that a phone signed in again moves it.';
