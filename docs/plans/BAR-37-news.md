# BAR-37 plan: the headlines of El Espectador

Spec: [BAR-32](../specs/BAR-32-markets-news-and-indicators.md) §3.2, §3.3, §3.8, §3.10, §3.15 to §3.21, §5, §6. Decisions: [ADR-0021](../adr/0021-news-headline-and-link.md), [ADR-0048](../adr/0048-a-stream-and-xml-in-the-providers-template.md). Ticket: BAR-37 (T-06), <https://trello.com/c/hMMzo1Eq>.

One pull request, one task at a time, test first. Every commit compiles and passes the hooks, with its `.sqlx/` and `openapi.json`. The docs move with the code they describe.

## The feed, as read on 2026-12-23

One GET answered 200 in 0.9 s: 142 KB of `application/xml`, RSS 2.0, 20 items, each link once. Each item has `title` in CDATA, `link`, `guid`, `pubDate` in RFC 2822 with `+0000`, `description`, `dc:creator`, `content:encoded` and media. 19 links begin with the section `economia` and one with `mundo`. The longest title had 91 characters.

## Refinements of the spec

**R1. No `get_bytes`.** The template's `ProviderClient::get` already reads a body under its provider's cap with a decoder of the provider's own, inside the attempt, so that a document it refuses counts as `PROVIDER_UNEXPECTED_RESPONSE`. Bytes handed over whole would be read outside the attempt, and counted as a success. The provider hands `get` its XML reader.

**R2. The count of tagged headlines comes with the trends.** `CountTaggedHeadlines` and markets' `HeadlineCounts` have no caller before BAR-38, which adds both. The index it needs, `(instrument_id, headline_id)`, comes here, since the filter reads it.

**R3. The rules of a headline are the module's, all in one place.** The provider answers each item's three texts as it read them; `Headline` refuses, by code: a link that does not begin with `https://www.elespectador.com/`, over 2,048 characters, or with a character no URL holds; a title empty once trimmed, over 300 characters, or that breaks the kernel's rule of a written name; a date that is not RFC 2822. The host is a constant of the source, not the host of `INGEST_EL_ESPECTADOR_URL`, which a test points at a recorded source. The section is the link's first segment when it is lower-case letters, digits and hyphens, at most 64, and another segment follows; `null` otherwise.

**R4. A headline dated more than 5 minutes ahead is left out,** as the market feed leaves out such an event: it would stay first of Lite's 8 until its date came. The feed goes on carrying it, so a later run takes it.

**R5. A run whose every item is refused fails,** `NEWS_FEED_FAILED`: the feed changed its shape, and a success would hide it. A feed with no item is a success that stores nothing.

**R6. A headline and its tags are one statement.** The tags are keyed by the ids the insert returned, so a run that dies leaves neither, and a link seen again, even twice in one feed, changes nothing. The tagging is decided in Rust, by the domain, before the statement.

**R7. An instrument's page gains `headlines`,** its 3 newest, and credits their source in `sources` (BAR-36 plan R1). Markets asks through its port `LatestHeadlines`. The headlines live in the same Postgres as the page, so a read that fails answers `MARKETS_UNAVAILABLE`, as the page's other reads do: no page says "no headlines" when it could not look.

**R8. One shape for both plans.** `GET /api/v1/news` answers `items`, `nextCursor`, `more` and `sources`. Lite gets at most 8, `nextCursor` always `null`; Pro 50 and its cursor; `more` says for both whether others exist. The cursor is refused for Lite before any read.

## Tasks

1. **The aliases, in markets.** The domain's `Alias`, which owns the form the table's CHECK holds; `ListAliases`; the store's read of every listed instrument's aliases. Tests: the form; the migrated catalog's aliases all read.
2. **The module `news`.** `just new-module news`. `Headline` and its refusals (R3, R4); `tagging`, the fold of Spanish accents by a fixed table and the match of whole words; the ports `HeadlineStore`, `HeadlineSource` and `InstrumentAliases`; `RecordHeadlines` and `ListHeadlines`; `NewsError`; the fakes. Tests: each refusal at its bounds; `bitcoin` in `¿Bitcóin?` but not in `bitcoins`; a phrase across punctuation; Lite, Pro and an expired trial at 8, 9, 50 and 51.
3. **The tables.** `barras.headlines` and `barras.headline_instruments`, their CHECKs and indexes; `roles.sql`, by which `barras_ingest` alone writes them; the repository: the record (R6), the page, whole or of one instrument, and an instrument's newest. Tests: a link seen again, twice in one batch, and by two runs at once; the cursor across equal dates; the roles. EXPLAIN the filtered page over 100,000 headlines.
4. **The provider `el_espectador`.** quick-xml 0.43, a cap of 2 MiB. It keeps the text of `title`, `link` and `pubDate` directly inside an `item`, CDATA, entities and character references included, and skips every other element. A kept text that names an entity XML does not define, as `&nbsp;`, comes out empty, so that the module refuses that item alone, by its code: refused whole, the document would stop the news for as long as the feed carries the item, some 31 hours. Not XML, no `channel`, or a document cut short is refused. The recording keeps the real feed's structure with invented texts and names: the real one holds whole articles. Tests: the article's text is nowhere in the answer; a nested `media:title` is not the title; a 5xx then a success.
5. **The job `news_el_espectador`,** every 5 minutes, deadline 1 minute, while `INGEST_SOURCES` names `el_espectador`; `INGEST_EL_ESPECTADOR_URL` in `.env.example` and staging's Compose file; the bridge of the aliases. It logs how many it stored, and how many it left out by code, never a title. Test: a run against a recorded source and a Postgres container, twice.
6. **The routes.** `GET /api/v1/news` and the page's `headlines`; the wiring, offline included; e2e tests with every code.
7. **The rest.** The demo's headlines in `seeds/`, invented; CLAUDE.md, the glossary, the schema, the READMEs. Then the review, `just quality` on the change, and the pull request.

## Risks

- **The feed's terms.** El Espectador requires a written authorization, so production keeps `el_espectador` out of `INGEST_SOURCES` until BAR-10 clears it.
- **A headline corrected at the source keeps its first title,** since a link seen again changes nothing (spec §3.10).
- **More than 20 new headlines in 5 minutes** would push some out before they are read. The 20 items read that day covered 31 hours.
