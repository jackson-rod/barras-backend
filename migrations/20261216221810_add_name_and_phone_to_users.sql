-- The name a person gives in onboarding's first step, and the phone number they may give with it
-- (BAR-96 spec §3.4, §3.15). Both stay empty until the person saves that step, so every account
-- that exists already keeps them null.

ALTER TABLE barras.users
    ADD COLUMN name text NULL
        -- The domain keeps a name trimmed, 1 to 50 characters and free of control characters
        -- (`PersonName::parse`); the table holds its length, counted in characters as the domain
        -- counts them, so that a write that skips the domain cannot store one the app cannot show.
        CHECK (char_length(name) BETWEEN 1 AND 50),
    ADD COLUMN phone text NULL
        -- The shape of E.164 that `PhoneNumber::parse` keeps: `+`, then 7 to 15 ASCII digits, the
        -- first not 0. Not unique: two people may share a phone, and it identifies no account.
        CHECK (phone ~ '^\+[1-9][0-9]{6,14}$');

COMMENT ON COLUMN barras.users.name IS
    'The name the app greets the person by, not a legal name; null until onboarding''s first step is saved.';
COMMENT ON COLUMN barras.users.phone IS
    'An optional phone number in the shape of E.164; null unless the person gave one. Never unique.';
