-- The name of the device a session or a passkey comes from, so that a person tells theirs apart
-- (BAR-97 spec §3.5, §3.6, §3.21). Null for the rows there are already, and for an app that sends
-- none.

ALTER TABLE barras.sessions
    ADD COLUMN device_name text NULL
        -- The whole rule of `DeviceName::parse`, so that a write that skips the domain cannot
        -- store a name that would fail every read of its person's list: 1 to 64 characters,
        -- counted as the domain counts them; no control character (Unicode's Cc,
        -- `char::is_control`); no line or paragraph separator, U+2028 and U+2029, which
        -- `is_control` misses, and no bidirectional embedding, override or isolate, U+202A to
        -- U+202E and U+2066 to U+2069, which would show the name reordered on another screen,
        -- while the zero-width joiner and non-joiner stay; and no white space at either end, the
        -- set `str::trim` removes less the controls, so a name of spaces alone is refused too.
        CONSTRAINT sessions_device_name_check CHECK (
            char_length(device_name) BETWEEN 1 AND 64
            AND device_name !~ '[\x01-\x1F\x7F-\x9F]'
            AND device_name !~ '[\u2028-\u202E\u2066-\u2069]'
            AND device_name !~ '^[ \u00A0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000]'
            AND device_name !~ '[ \u00A0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000]$'
        );

ALTER TABLE barras.passkeys
    ADD COLUMN device_name text NULL
        -- The same rule, of the same type.
        CONSTRAINT passkeys_device_name_check CHECK (
            char_length(device_name) BETWEEN 1 AND 64
            AND device_name !~ '[\x01-\x1F\x7F-\x9F]'
            AND device_name !~ '[\u2028-\u202E\u2066-\u2069]'
            AND device_name !~ '^[ \u00A0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000]'
            AND device_name !~ '[ \u00A0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000]$'
        );

COMMENT ON COLUMN barras.sessions.device_name IS
    'The phone''s model as the app sent it at the sign-in; null when it sent none. A refresh leaves it.';
COMMENT ON COLUMN barras.passkeys.device_name IS
    'The phone''s model as the app sent it at the registration; null when it sent none. Never edited.';
