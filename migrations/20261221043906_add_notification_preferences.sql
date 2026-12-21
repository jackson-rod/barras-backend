-- A person's switches of the push notifications, one row per kind they moved (BAR-97 spec §3.14,
-- §3.21; BAR-31 plan S11). A kind with no row follows its default, which `NotificationKind` holds
-- in code, so a default changed there reaches everyone who never moved that switch.

CREATE TABLE barras.notification_preferences (
    -- A switch means nothing without its account: whichever way an account is deleted, its rows go
    -- with it, and never block the deletion. The primary key starts with it, so the cascade finds a
    -- person's rows by that index.
    user_id uuid NOT NULL REFERENCES barras.users (id) ON DELETE CASCADE,
    -- The codes of `NotificationKind` (ADR-0042), as a CHECK rather than an enum type, for the
    -- reason `user_settings.language` gives. Named, so that a migration that changes the codes
    -- drops it by a name this file states.
    kind text NOT NULL
        CONSTRAINT notification_preferences_kind_check CHECK (
            kind IN ('price_alerts', 'trends', 'news', 'goals')
        ),
    enabled boolean NOT NULL,
    PRIMARY KEY (user_id, kind)
);

COMMENT ON TABLE barras.notification_preferences IS
    'The switches of the push notifications a person moved; a kind with no row follows its default in code.';
