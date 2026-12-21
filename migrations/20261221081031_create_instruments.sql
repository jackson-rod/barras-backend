-- The catalog of instruments a person may follow and link an investment to, and the names by which
-- a headline may mention each (BAR-32 spec §3.21; BAR-33 plan S6). Reference data every environment
-- needs, so migrations alone write its rows, never a seed (ADR-0030), each with a literal id and
-- `listed_at` (R12). An instrument is never deleted: one that leaves its source is delisted, and
-- its row stays, the place where a page of the list that ended on it goes on (R5).
--
-- No route writes these tables, so each CHECK is the one place that holds its rule against a
-- migration that lists an instrument wrongly: a row that broke one would fail every read of the
-- catalog that meets it.

CREATE TABLE barras.instruments (
    -- UUID v7, as every id is (ADR-0008).
    id uuid PRIMARY KEY,
    -- The rule of markets' `Symbol::new`, the form a channel `market:{symbol}` of the realtime
    -- gateway takes (ADR-0033). The repository reads a symbol as it is, never put in upper case, so
    -- a row that broke the rule would fail every read that meets it.
    symbol text NOT NULL UNIQUE CHECK (symbol ~ '^[A-Z0-9._-]{1,32}$'),
    -- What the picker shows and the list is ordered by, so the rule of a written name, the kernel's,
    -- at 80 characters: 1 to 80 characters; no control character (Unicode's Cc); no line or
    -- paragraph separator, U+2028 and U+2029, and no bidirectional embedding, override or isolate,
    -- U+202A to U+202E and U+2066 to U+2069, which would show the name reordered; and no white space
    -- at either end, which would be shown and sorted, while no search a person types could find it.
    name text NOT NULL
        CHECK (
            char_length(name) BETWEEN 1 AND 80
            AND name !~ '[\x01-\x1F\x7F-\x9F]'
            AND name !~ '[\u2028-\u202E\u2066-\u2069]'
            AND name !~ '^[ \u00A0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000]'
            AND name !~ '[ \u00A0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000]$'
        ),
    -- The codes of markets' `InstrumentClass` (ADR-0042), as a CHECK rather than an enum type, for
    -- the reason `user_settings.language` gives.
    class text NOT NULL CHECK (class IN ('crypto', 'stocks')),
    -- The currency the instrument is priced in, one of the list a person may pick from.
    currency text NOT NULL REFERENCES barras.currencies (code),
    -- The provider that prices the instrument, by its name, snake_case of 1 to 32 characters as a
    -- provider's name is (ADR-0035), so that the job that reads its feed finds it by that name.
    source text NULL CHECK (source ~ '^[a-z][a-z0-9_]{0,31}$'),
    -- The instrument's symbol at its source, as `btcusd` at Bitstamp, in the source's own form, so
    -- no rule but its length: an empty one would name nothing.
    source_symbol text NULL CHECK (char_length(source_symbol) BETWEEN 1 AND 32),
    -- The code of onboarding's crypto that names the instrument: those of
    -- `financial_profiles.cryptos` but `other`, which names none. Unique, so that a person's answer
    -- there points at one instrument; two nulls never collide, so every other instrument passes.
    onboarding_code text NULL UNIQUE
        CHECK (onboarding_code IN ('btc', 'eth', 'usdt', 'usdc', 'sol')),
    -- The literal time of the migration that listed it (R12), never the database's `now()`.
    listed_at timestamptz NOT NULL,
    -- When the instrument left the catalog; null while it is listed.
    delisted_at timestamptz NULL,
    -- A source without its symbol there names no feed, and a symbol without its source means
    -- nothing: both or neither (R3). Named, since it spans two columns.
    CONSTRAINT instruments_source_pair_check
        CHECK ((source IS NULL) = (source_symbol IS NULL)),
    -- A crypto is priced by its source's feed from the day it is listed; only a stock waits for one,
    -- until a licence is bought (R3; ADR-0051). Named, since it spans two columns.
    CONSTRAINT instruments_crypto_source_check
        CHECK (class <> 'crypto' OR source IS NOT NULL),
    -- An instrument leaves the catalog after it entered it. Named, since it spans two columns.
    CONSTRAINT instruments_delisted_after_listed_check
        CHECK (delisted_at > listed_at),
    -- One instrument per symbol at a source. Two nulls never collide, so every stock, which has
    -- neither, passes (R3).
    CONSTRAINT instruments_source_source_symbol_key UNIQUE (source, source_symbol)
);

CREATE TABLE barras.instrument_aliases (
    -- An instrument is never deleted, so its aliases need no cascade.
    instrument_id uuid NOT NULL REFERENCES barras.instruments (id),
    -- The form the news feed's `Alias` will check (R4): 1 to 64 characters of `a-z 0-9`, words
    -- joined by one space, as a headline reads once folded to lower case without accents, so that
    -- the feed can match its whole words with it (BAR-37).
    alias text NOT NULL
        CHECK (char_length(alias) <= 64 AND alias ~ '^[a-z0-9]+( [a-z0-9]+)*$'),
    PRIMARY KEY (instrument_id, alias)
);

-- The news feed finds the instruments a headline names by their aliases. Not unique: a share and
-- its preferred share go by their issuer's name alike.
CREATE INDEX instrument_aliases_alias_idx ON barras.instrument_aliases (alias);

COMMENT ON TABLE barras.instruments IS
    'The catalog of instruments, one row per instrument, delisted ones included. Only migrations write it.';
COMMENT ON COLUMN barras.instruments.symbol IS
    'The symbol a person reads and a market channel names, as BTC-USD or PFCIBEST.';
COMMENT ON COLUMN barras.instruments.source IS
    'The provider that prices the instrument; null for a stock until a licence is bought.';
COMMENT ON COLUMN barras.instruments.source_symbol IS
    'The instrument''s symbol at its source, as btcusd at Bitstamp; null with the source.';
COMMENT ON COLUMN barras.instruments.onboarding_code IS
    'The code onboarding names the instrument by, for the five cryptos it offers; null for every other.';
COMMENT ON COLUMN barras.instruments.delisted_at IS
    'When the instrument left the catalog; null while it is listed. A delisted instrument is never listed or read again.';
COMMENT ON TABLE barras.instrument_aliases IS
    'The names by which a headline may mention an instrument, in lower case without accents.';
