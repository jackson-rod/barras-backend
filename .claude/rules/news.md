---
paths:
  - "crates/modules/news/**"
  - "**/src/news/**"
  - "**/src/news.rs"
  - "**/el_espectador.rs"
  - "**/tests/**/*news*.rs"
  - "apps/api/src/latest_headlines.rs"
---

# News

## Contract with the app

- The headlines are news' signed-in route, of `news:read`: `GET /api/v1/news`, the newest first, whole or of one instrument with `instrumentId`, an id no instrument has answering an empty list. It answers `items`, `nextCursor`, `more` and `sources`, in one shape for both plans. Lite gets the 8 newest, and `nextCursor` is always `null`; Pro, with `ALL_NEWS`, gets 50 a page. `more` says for both whether older ones exist. A `cursor` without `ALL_NEWS` answers 403 `PLAN_REQUIRED`: the use case `ListHeadlines` decides it before it reads the store. `sources` credits El Espectador, and is empty when there are no headlines (BAR-32 spec §3.10; BAR-37 plan R8).

## Outside systems

- A source's XML is read by its provider with quick-xml, as a stream of events, handed to `ProviderClient::get` as its decoder, so that a document refused counts as `PROVIDER_UNEXPECTED_RESPONSE`; the template has no `get_bytes` (ADR-0048; BAR-37 plan R1). `ElEspectadorProvider`, the provider `el_espectador`, news' `HeadlineSource`, reads the RSS feed at its URL, of at most 2 MiB (BAR-37 plan, task 4):
  - It keeps the text of `title`, `link` and `pubDate` directly inside an `item`, and passes over every other element, the article's text included, which is never copied (ADR-0021).
  - A kept text that names an entity XML does not define, as `&nbsp;`, comes out empty, so that news refuses that item alone: refused whole, the document would stop the news for as long as the feed carries the item.
  - A document that is not XML, has no `channel` or is cut short is refused whole. The error gives a place at most, never the document's text.
  - Its recordings are written by hand on the structure of the real feed, with every text invented, since the real one holds whole articles.
- News is headline and link only: store title, link, date and section, never the body (ADR-0021). News' `Headline` alone holds the rules of an item, each refusal with a code that only the log shows: `HEADLINE_LINK_REFUSED`, `HEADLINE_TITLE_REFUSED`, `HEADLINE_DATE_REFUSED` and `HEADLINE_DATED_AHEAD`, a date more than 5 minutes ahead (BAR-37 plan R3, R4).

## Jobs

They run under the runner of `jobs.md`.

- The headlines' job, of `apps/ingest/src/news.rs`: `news_el_espectador`, every 5 minutes while `INGEST_SOURCES` names `el_espectador`, with a deadline of 1 minute, runs news' `RecordHeadlines`. It reads the feed once, its first 200 items at most, and keeps each headline whose link is new, with its tags, in one statement; a link seen again changes nothing. A headline is tagged once, when it is new, with every listed instrument one of whose aliases its title holds as whole words; the aliases are markets', bridged from its `ListAliases`, and when they cannot be read nothing is kept. It logs `the new headlines were stored` at `info` with how many, and `headlines were left out` at `warn` for each reason, with its code and its count, never a title, and `items of the feed were left unread` at `warn` with how many came after the 200 (BAR-38 plan R14). A run whose every item is refused fails `NEWS_FEED_FAILED`; a feed without items succeeds (BAR-37 plan R3 to R6).
