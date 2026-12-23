-- The headlines of El Espectador's economy feed, and the instruments each one's title names
-- (BAR-32 spec §3.10, §3.21; BAR-37 plan, task 3): the title and the link of an article, never its
-- text (ADR-0021). Only barras-ingest writes them, and none is ever deleted: some 50 a day.
--
-- The CHECKs repeat the rules of news' `Headline`, since the repository reads each row back through
-- them: one row that broke a rule would fail every page that meets it. None is stricter than the
-- domain, or one headline would fail the statement that stores its whole batch.

CREATE TABLE barras.headlines (
    -- UUID v7, as every id is (ADR-0008).
    id uuid PRIMARY KEY,
    -- The provider that read it. The one source there is, by name: the link's CHECK holds its host,
    -- so a second source comes with a migration that widens both.
    source text NOT NULL CHECK (source = 'el_espectador'),
    -- The rule of a written name, the kernel's, at 300 characters; `instruments.name` says what each
    -- line refuses.
    title text NOT NULL
        CHECK (
            char_length(title) BETWEEN 1 AND 300
            AND title !~ '[\x01-\x1F\x7F-\x9F]'
            AND title !~ '[\u2028-\u202E\u2066-\u2069]'
            AND title !~ '^[ \u00A0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000]'
            AND title !~ '[ \u00A0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000]$'
        ),
    -- An article of the source, in the characters a URL holds, those of RFC 3986: the app opens it
    -- as it is. Unique, so that a headline seen again changes nothing (R6): at 2,048 characters of
    -- one byte each, the longest still fits an entry of the index, which holds some 2,700 bytes.
    link text NOT NULL UNIQUE
        CHECK (
            char_length(link) <= 2048
            AND link ~ '^https://www\.elespectador\.com/[]A-Za-z0-9._~:/?#[@!$&''()*+,;=%-]*$'
        ),
    -- The first segment of the link's path; null when the link names no section.
    section text NULL CHECK (section ~ '^[a-z0-9-]{1,64}$'),
    -- As the feed dates it, up to 5 minutes ahead of `fetched_at` (R4). No CHECK holds the two
    -- together: that rule judges an item of the feed, not a headline kept.
    published_at timestamptz NOT NULL,
    -- When the run that stored it read the feed, by the use case's clock, never the database's
    -- `now()`.
    fetched_at timestamptz NOT NULL
);

-- Serves the pages of headlines, the newest first, and the place where the next one goes on.
CREATE INDEX headlines_published_at_id_idx ON barras.headlines (published_at DESC, id DESC);

CREATE TABLE barras.headline_instruments (
    -- A headline is never deleted, so its tags need no cascade.
    headline_id uuid NOT NULL REFERENCES barras.headlines (id),
    -- An instrument of markets, with no foreign key: a module owns its tables, and a key would tie
    -- the migrations of two (ADR-0003; §3.21). An instrument is never deleted, so the id stays good.
    instrument_id uuid NOT NULL,
    -- The key serves the instruments of each headline of a page.
    PRIMARY KEY (headline_id, instrument_id)
);

-- Serves the headlines of one instrument, which the key, by headline first, cannot find.
CREATE INDEX headline_instruments_instrument_id_headline_id_idx
    ON barras.headline_instruments (instrument_id, headline_id);

COMMENT ON TABLE barras.headlines IS
    'The headlines of the news sources, one row per link: a title and a link, never an article''s text. Only barras-ingest writes it.';
COMMENT ON COLUMN barras.headlines.section IS
    'The section of the source the article is in, as economia; null when its link names none.';
COMMENT ON COLUMN barras.headlines.fetched_at IS
    'When barras-ingest read the headline from the feed.';
COMMENT ON TABLE barras.headline_instruments IS
    'The instruments each headline''s title names, decided once, when it is stored. Only barras-ingest writes it.';
COMMENT ON COLUMN barras.headline_instruments.instrument_id IS
    'The id of a row of barras.instruments, of the markets module, with no foreign key.';
