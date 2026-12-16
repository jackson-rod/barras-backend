-- A person's settings and their place in onboarding, one row per person, made by their first
-- write (BAR-96 spec §3.7, §3.15). A person with no row reads as one who has set nothing.

CREATE TABLE barras.user_settings (
    -- Settings mean nothing without their account: whichever way an account is deleted, its row
    -- goes with it, and never blocks the deletion.
    user_id uuid PRIMARY KEY REFERENCES barras.users (id) ON DELETE CASCADE,
    -- Null until the person picks one, while the app shows USD; only a currency of the list.
    display_currency text NULL REFERENCES barras.currencies (code),
    -- Null to follow the phone's language. The codes of `Language` (ADR-0042), as a CHECK rather
    -- than an enum type: a value of an enum type can never be dropped, while a CHECK is replaced
    -- in one migration. A code Barras stops offering stays, so that a row that holds it reads.
    language text NULL CHECK (language IN ('es', 'en')),
    -- The highest step saved: 0 before the name, then 1 to 7, the steps of `Step`.
    onboarding_last_step smallint NOT NULL DEFAULT 0 CHECK (onboarding_last_step BETWEEN 0 AND 7),
    -- When the person finished onboarding; null until then.
    onboarding_completed_at timestamptz NULL,
    -- The first-visit tours seen, in the order they were marked: the codes of `Tour` (ADR-0042),
    -- for the reason `language` gives. A tour is held once, which the repository's write keeps,
    -- not this.
    tours_seen text[] NOT NULL DEFAULT '{}'
        CHECK (tours_seen <@ ARRAY['home', 'markets', 'indicators', 'news', 'capital', 'goals']),
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    -- Every step waits for the name, step 1, and so does the finish (`Progress::new`). Named,
    -- since it spans two columns, so that a test can tell it from the step's own CHECK.
    CONSTRAINT user_settings_onboarding_completed_at_check
        CHECK (onboarding_completed_at IS NULL OR onboarding_last_step >= 1)
);
