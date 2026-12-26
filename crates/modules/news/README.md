# news

The module `barras-news`: the headlines of El Espectador's economy feed, each the title and the link
of an article with its date and its section, never its text (ADR-0021; BAR-32 spec §3.10; BAR-37
plan), and the instruments each one's title names.

## Routes

The HTTP adapter serves it, and `openapi.json` holds its answer. It is signed in: it names
`news:read` of the kernel's catalog, and sits behind the bearer guard, which answers 401
`UNAUTHENTICATED` or `TOKEN_EXPIRED` unless the token is accepted, then 403 `PERMISSION_DENIED`
unless the token's role grants the permission, then 429 `RATE_LIMITED` past what a person may ask of
the node (ADR-0062).

| Route | Access | Use case | Error codes |
| --- | --- | --- | --- |
| `GET /api/v1/news` | `news:read` | `ListHeadlines` | `NEWS_UNAVAILABLE`, `PERMISSION_DENIED`, `PLAN_REQUIRED`, `RATE_LIMITED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED`, `VALIDATION_FAILED` |

It takes `instrumentId`, the headlines of one instrument, and `cursor`, the `nextCursor` of the page
before, each a canonical UUID, or a field of `VALIDATION_FAILED`. An id no instrument has answers an
empty list. It answers `items`, `nextCursor`, `more` and `sources` (R8). An item is its `id`, `title`,
`link`, `publishedAt`, `section` or `null`, `source`, the name `sources` gives it, and
`instrumentIds`. `sources` says whom the headlines are owed to, and is empty when there are none.

An instrument's page, `GET /api/v1/markets/{instrumentId}`, shows its 3 newest: the composition root
bridges markets' port `LatestHeadlines` to `ListHeadlines` (R7).

## Use cases

Each holds its ports as public fields and has one `execute`.

- `RecordHeadlines`: a run of the feed, for the job `news_el_espectador` of `barras-ingest`, every 5
  minutes while `INGEST_SOURCES` names `el_espectador`. It reads the feed once, its first 200 items
  at most (BAR-38 plan R14), tags each headline with the instruments its title names, and keeps
  those whose link is new. It answers how many it stored, how many items it left out for each reason
  and how many it left unread, and logs nothing: its caller logs them, by code and by count. A feed
  without items is a success that stores nothing; one whose every item is refused fails with
  `NEWS_FEED_FAILED`, its cause counting them by code (R5). When the aliases cannot be read nothing
  is kept, since a headline is tagged only when it is new.
- `ListHeadlines`: the headlines, the newest first, whole or of one instrument. With `ALL_NEWS`, 50 a
  page, and `next`, the id the next page comes after; without it, the 8 newest and never a `next`.
  `more` says for both whether older ones exist (R8), and `attribution` whom they are owed to. A plan that lacks `ALL_NEWS` and asks for what
  follows a headline is answered `PLAN_REQUIRED`, before anything is read.
- `CountTaggedHeadlines`: how many headlines published after a time name each instrument, every one in
  one read; one with none is left out. No route calls it: `barras-ingest` bridges markets' port
  `HeadlineCounts` to it, for the job of the trends (BAR-32 spec §3.11).

## Ports

- `HeadlineSource`: `items`, every item the feed holds now, as it writes them. Every failure is
  `NEWS_FEED_FAILED`.
- `InstrumentAliases`: `all`, every alias of every listed instrument, in no order. Markets
  keeps them, and the composition root bridges the two (BAR-32 spec §3.2). Every failure is
  `NEWS_UNAVAILABLE`.
- `HeadlineStore`: `record`, which keeps the headlines whose link is new, with their tags, in one
  step, and answers how many they were; a link kept already, or given twice, changes nothing the
  second time. `newest`, at most so many, by date then by id, both descending, of every headline or
  of one instrument's, from the first or after the headline with an id; an id of no headline is
  followed by none. `tagged_counts`, how many of those published after a time each instrument is tagged
  with. Every failure is `NEWS_UNAVAILABLE`.

The fakes, in memory and able to fail, are in `src/testing.rs`, behind the `testing` feature:
`FakeFeed`, `FakeAliases` and `FakeHeadlines`, with `item`, `headline` and `alias`, which make a
sample of each, and `SAMPLE_ATTRIBUTION`, whom they are owed to.

## Domain

- `FeedItem`: an item's title, link and date, three texts that nothing judged yet.
- `Headline`: a title of 1 to 300 characters, trimmed, by the kernel's rule of a written name; a link
  of at most 2,048 characters that begins with `https://www.elespectador.com/` and holds only the
  characters of a URL, those of RFC 3986; and its date, in UTC. Its section is the first segment of
  the link's path, when it is 1 to 64 lower-case letters, digits and hyphens and another segment
  follows; none otherwise. Its source is `el_espectador`. `Headline::read` makes one from an item at
  a time given, and `Headline::new` from values that hold a date already.
- `HeadlineRefused`: why an item makes none (R3, R4), by a code that only the log shows:

| Code | The item's |
| --- | --- |
| `HEADLINE_LINK_REFUSED` | link breaks its rule |
| `HEADLINE_TITLE_REFUSED` | title breaks its rule |
| `HEADLINE_DATE_REFUSED` | date is not in the form of RFC 2822 |
| `HEADLINE_DATED_AHEAD` | date is more than 5 minutes ahead |

- `TaggedHeadline`: a headline to keep, with the instruments its title names; `ListedHeadline`, one
  kept, with its `HeadlineId`.
- `tagging::instruments_in`: the instruments one of whose aliases a title holds as whole words, in any
  case, with the accents of Spanish folded by a fixed table. What is neither a letter nor a digit
  parts two words, so a phrase is found across punctuation. An `InstrumentAlias` is a plain text of
  words of `a-z 0-9` joined by one space, which markets holds to that form.

## Errors

`NewsError`, in `src/domain/errors.rs`: `PLAN_REQUIRED`, the kernel's code, 403; `NEWS_UNAVAILABLE`,
the store's or the aliases'; and `NEWS_FEED_FAILED`, the feed's, which no route returns.

## Tables

It owns `barras.headlines` and `barras.headline_instruments` (BAR-32 spec §3.21), whose rows
`barras-ingest` alone writes and none deletes: `HeadlineRepository` of the Postgres adapter is its
`HeadlineStore`. The second names an instrument by its id, with no foreign key to markets' table. It
reads no other module's.
