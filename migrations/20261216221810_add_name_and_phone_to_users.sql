-- The name a person gives in onboarding's first step, and the phone number they may give with it
-- (BAR-96 spec §3.4, §3.15). Both stay empty until the person saves that step, so every account
-- that exists already keeps them null.

ALTER TABLE barras.users
    ADD COLUMN name text NULL
        -- The whole rule of `PersonName::parse`, so that a write that skips the domain cannot
        -- store a name that every sign-in of its person would then fail to read: 1 to 50
        -- characters, counted as the domain counts them; no control character (Unicode's Cc,
        -- `char::is_control`); no line or paragraph separator, U+2028 and U+2029, which
        -- `is_control` misses, and no bidirectional embedding, override or isolate, U+202A to
        -- U+202E and U+2066 to U+2069, which would show the name reordered on another screen,
        -- while the zero-width joiner and non-joiner stay; and no white space at either end, the
        -- set `str::trim` removes less the controls, so a name of spaces alone is refused too.
        CHECK (
            char_length(name) BETWEEN 1 AND 50
            AND name !~ '[\x01-\x1F\x7F-\x9F]'
            AND name !~ '[\u2028-\u202E\u2066-\u2069]'
            AND name !~ '^[ \u00A0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000]'
            AND name !~ '[ \u00A0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000]$'
        ),
    ADD COLUMN phone text NULL
        -- The shape of E.164 that `PhoneNumber::parse` keeps: `+`, then 7 to 15 ASCII digits, the
        -- first not 0. Not unique: two people may share a phone, and it identifies no account.
        CHECK (phone ~ '^\+[1-9][0-9]{6,14}$');

COMMENT ON COLUMN barras.users.name IS
    'The name the app greets the person by, not a legal name; null until onboarding''s first step is saved.';
COMMENT ON COLUMN barras.users.phone IS
    'An optional phone number in the shape of E.164; null unless the person gave one. Never unique.';
