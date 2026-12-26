# capital

The module `barras-capital`: what a person holds (BAR-22 spec §3.4; BAR-23 plan). Today, their
accounts: a bank, an exchange, a broker, cash or a credit card, each with a name, an institution unless it is
cash, a currency and a balance. An account is archived, never deleted, once its balance is 0.

It holds their income and expenses, the transactions, each of an account and in a category, one
everyone has or one of the person's own (BAR-43 spec §3.2 to §3.5; BAR-44 plan). An account's balance
follows them, its transfers and the movements that name it, and may fall below 0; the person may also correct it by hand (ADR-0055). A credit card is
an account whose balance below 0 is what is owed on it (BAR-114 plan R9). A month of
them is added up in every currency with a rate.

The app gives each account, investment, transaction, transfer and movement its id, and each is made
once under it, however many times its request arrives (BAR-43 spec §3.16; ADR-0056; BAR-116 plan).

A transaction may start a repetition: the same income or expense, recorded again on its day of every
month by a job of `barras-ingest`, without asking (BAR-43 spec §3.17; ADR-0059; BAR-115 plan).

It also holds their investments and the movements of each, from which an investment's figures come
(BAR-22 spec §3.5, §3.7; BAR-24 plan), and records everyone's capital at the end of each day
(BAR-22 spec §3.9; BAR-25 plan). From all of it, and the rates in force, it puts together what
Home shows: the capital in every currency with a rate, how it changed, and the latest movements,
transactions and transfers (BAR-22 spec §3.8 to §3.11; BAR-26 plan; BAR-43 spec §3.8). An investment of crypto or stocks may follow a listed instrument of markets'
catalog, of its class and its currency (BAR-33 plan R8). While that instrument has a quote in
force, Home and the list of investments show it at the market's price: `valuedBy` says so, and
`sources` whom the price is owed to (ADR-0049; BAR-36 plan R5, R10).

## Routes

The HTTP adapter serves them, as the BAR-22 spec §3.18 and the BAR-43 spec §3.14 list them, with
`INSTITUTION_NOT_ALLOWED` and `BALANCE_NOT_ALLOWED` on an account's update (BAR-23 plan R1; BAR-114
plan R9), and `HOLDING_OUT_OF_RANGE` and `MOVEMENT_LIMIT_REACHED` on the movements (BAR-24 plan R1,
R3); `openapi.json` holds their bodies and answers. Each handler calls one use case, with the user
of the accepted token. Every route is signed in: it names a permission of the kernel's catalog,
`capital:read` to read and `capital:write` to write, and sits behind the bearer guard, which answers
401 `UNAUTHENTICATED` or `TOKEN_EXPIRED` unless the token is accepted, then 403 `PERMISSION_DENIED`
unless the token's role grants the permission, then 429 `RATE_LIMITED` past what a person may ask of
the node (ADR-0062). No route here names a plan feature: `GET /api/v1/months` answers
`PLAN_REQUIRED` from its use case, since only some months need one.

| Route | Access | Use case | Error codes |
| --- | --- | --- | --- |
| `GET /api/v1/accounts` | `capital:read` | `ListAccounts` | `CAPITAL_UNAVAILABLE`, `PERMISSION_DENIED`, `RATE_LIMITED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED` |
| `POST /api/v1/accounts` | `capital:write` | `CreateAccount` | `ACCOUNT_LIMIT_REACHED`, `CAPITAL_UNAVAILABLE`, `PERMISSION_DENIED`, `RATE_LIMITED`, `RECORD_DELETED`, `RECORD_ID_TAKEN`, `TOKEN_EXPIRED`, `UNAUTHENTICATED`, `VALIDATION_FAILED` |
| `PUT /api/v1/accounts/{id}` | `capital:write` | `UpdateAccount` | `ACCOUNT_NOT_FOUND`, `BALANCE_NOT_ALLOWED`, `BALANCE_OUT_OF_RANGE`, `CAPITAL_UNAVAILABLE`, `INSTITUTION_NOT_ALLOWED`, `PERMISSION_DENIED`, `RATE_LIMITED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED`, `VALIDATION_FAILED` |
| `POST /api/v1/accounts/{id}/archive` | `capital:write` | `ArchiveAccount` | `ACCOUNT_NOT_EMPTY`, `ACCOUNT_NOT_FOUND`, `CAPITAL_UNAVAILABLE`, `PERMISSION_DENIED`, `RATE_LIMITED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED` |
| `GET /api/v1/categories` | `capital:read` | `ListCategories` | `CAPITAL_UNAVAILABLE`, `PERMISSION_DENIED`, `RATE_LIMITED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED` |
| `POST /api/v1/categories` | `capital:write` | `CreateCategory` | `CAPITAL_UNAVAILABLE`, `CATEGORY_LIMIT_REACHED`, `CATEGORY_NAME_TAKEN`, `PERMISSION_DENIED`, `RATE_LIMITED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED`, `VALIDATION_FAILED` |
| `PUT /api/v1/categories/{id}` | `capital:write` | `RenameCategory` | `CAPITAL_UNAVAILABLE`, `CATEGORY_NAME_TAKEN`, `CATEGORY_NOT_FOUND`, `PERMISSION_DENIED`, `RATE_LIMITED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED`, `VALIDATION_FAILED` |
| `POST /api/v1/categories/{id}/archive` | `capital:write` | `ArchiveCategory` | `CAPITAL_UNAVAILABLE`, `CATEGORY_NOT_FOUND`, `PERMISSION_DENIED`, `RATE_LIMITED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED` |
| `GET /api/v1/transactions` | `capital:read` | `ListTransactions` | `ACCOUNT_NOT_FOUND`, `CAPITAL_UNAVAILABLE`, `CATEGORY_NOT_FOUND`, `PERMISSION_DENIED`, `RATE_LIMITED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED`, `VALIDATION_FAILED` |
| `POST /api/v1/transactions` | `capital:write` | `RecordTransaction` | `ACCOUNT_NOT_FOUND`, `BALANCE_OUT_OF_RANGE`, `CAPITAL_UNAVAILABLE`, `CATEGORY_NOT_FOUND`, `PERMISSION_DENIED`, `RATE_LIMITED`, `RECORD_DELETED`, `RECORD_ID_TAKEN`, `REPETITION_LIMIT_REACHED`, `TOKEN_EXPIRED`, `TRANSACTION_DATE_NOT_VALID`, `TRANSACTION_LIMIT_REACHED`, `UNAUTHENTICATED`, `VALIDATION_FAILED` |
| `PUT /api/v1/transactions/{id}` | `capital:write` | `EditTransaction` | `ACCOUNT_NOT_FOUND`, `BALANCE_OUT_OF_RANGE`, `CAPITAL_UNAVAILABLE`, `CATEGORY_NOT_FOUND`, `PERMISSION_DENIED`, `RATE_LIMITED`, `TOKEN_EXPIRED`, `TRANSACTION_DATE_NOT_VALID`, `TRANSACTION_NOT_FOUND`, `UNAUTHENTICATED`, `VALIDATION_FAILED` |
| `DELETE /api/v1/transactions/{id}` | `capital:write` | `DeleteTransaction` | `ACCOUNT_NOT_FOUND`, `BALANCE_OUT_OF_RANGE`, `CAPITAL_UNAVAILABLE`, `PERMISSION_DENIED`, `RATE_LIMITED`, `TOKEN_EXPIRED`, `TRANSACTION_NOT_FOUND`, `UNAUTHENTICATED` |
| `GET /api/v1/repetitions` | `capital:read` | `ListRepetitions` | `CAPITAL_UNAVAILABLE`, `PERMISSION_DENIED`, `RATE_LIMITED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED` |
| `PUT /api/v1/repetitions/{id}` | `capital:write` | `ChangeRepetition` | `ACCOUNT_NOT_FOUND`, `CAPITAL_UNAVAILABLE`, `CATEGORY_NOT_FOUND`, `PERMISSION_DENIED`, `RATE_LIMITED`, `REPETITION_NOT_FOUND`, `TOKEN_EXPIRED`, `UNAUTHENTICATED`, `VALIDATION_FAILED` |
| `DELETE /api/v1/repetitions/{id}` | `capital:write` | `StopRepetition` | `CAPITAL_UNAVAILABLE`, `PERMISSION_DENIED`, `RATE_LIMITED`, `REPETITION_NOT_FOUND`, `TOKEN_EXPIRED`, `UNAUTHENTICATED` |
| `GET /api/v1/transfers` | `capital:read` | `ListTransfers` | `ACCOUNT_NOT_FOUND`, `CAPITAL_UNAVAILABLE`, `PERMISSION_DENIED`, `RATE_LIMITED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED`, `VALIDATION_FAILED` |
| `POST /api/v1/transfers` | `capital:write` | `RecordTransfer` | `ACCOUNT_NOT_FOUND`, `BALANCE_OUT_OF_RANGE`, `CAPITAL_UNAVAILABLE`, `CONVERTED_AMOUNT_NOT_VALID`, `PERMISSION_DENIED`, `RATE_LIMITED`, `RECORD_DELETED`, `RECORD_ID_TAKEN`, `TOKEN_EXPIRED`, `TRANSACTION_DATE_NOT_VALID`, `TRANSFER_LIMIT_REACHED`, `UNAUTHENTICATED`, `VALIDATION_FAILED` |
| `DELETE /api/v1/transfers/{id}` | `capital:write` | `DeleteTransfer` | `ACCOUNT_NOT_FOUND`, `BALANCE_OUT_OF_RANGE`, `CAPITAL_UNAVAILABLE`, `PERMISSION_DENIED`, `RATE_LIMITED`, `TOKEN_EXPIRED`, `TRANSFER_NOT_FOUND`, `UNAUTHENTICATED` |
| `GET /api/v1/months` | `capital:read` | `GetMonth` | `CAPITAL_UNAVAILABLE`, `PERMISSION_DENIED`, `PLAN_REQUIRED`, `RATE_LIMITED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED`, `VALIDATION_FAILED` |
| `GET /api/v1/investments` | `capital:read` | `ListInvestments` | `CAPITAL_UNAVAILABLE`, `PERMISSION_DENIED`, `RATE_LIMITED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED` |
| `POST /api/v1/investments` | `capital:write` | `CreateInvestment` | `CAPITAL_UNAVAILABLE`, `INSTRUMENT_NOT_LINKABLE`, `INVESTMENT_LIMIT_REACHED`, `PERMISSION_DENIED`, `RATE_LIMITED`, `RECORD_DELETED`, `RECORD_ID_TAKEN`, `TOKEN_EXPIRED`, `UNAUTHENTICATED`, `VALIDATION_FAILED` |
| `PUT /api/v1/investments/{id}` | `capital:write` | `UpdateInvestment` | `CAPITAL_UNAVAILABLE`, `INSTRUMENT_NOT_LINKABLE`, `INVESTMENT_NOT_FOUND`, `PERMISSION_DENIED`, `RATE_LIMITED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED`, `VALIDATION_FAILED` |
| `POST /api/v1/investments/{id}/archive` | `capital:write` | `ArchiveInvestment` | `CAPITAL_UNAVAILABLE`, `INVESTMENT_NOT_EMPTY`, `INVESTMENT_NOT_FOUND`, `PERMISSION_DENIED`, `RATE_LIMITED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED` |
| `GET /api/v1/investments/{id}/movements` | `capital:read` | `ListMovements` | `CAPITAL_UNAVAILABLE`, `INVESTMENT_NOT_FOUND`, `PERMISSION_DENIED`, `RATE_LIMITED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED`, `VALIDATION_FAILED` |
| `POST /api/v1/investments/{id}/movements` | `capital:write` | `RecordMovement` | `ACCOUNT_NOT_FOUND`, `BALANCE_OUT_OF_RANGE`, `CAPITAL_UNAVAILABLE`, `CONVERTED_AMOUNT_NOT_VALID`, `HOLDING_OUT_OF_RANGE`, `HOLDING_WOULD_BE_NEGATIVE`, `INVESTMENT_NOT_FOUND`, `MOVEMENT_DATE_NOT_VALID`, `MOVEMENT_KIND_NOT_ALLOWED`, `MOVEMENT_LIMIT_REACHED`, `PERMISSION_DENIED`, `RATE_LIMITED`, `RECORD_DELETED`, `RECORD_ID_TAKEN`, `TOKEN_EXPIRED`, `UNAUTHENTICATED`, `VALIDATION_FAILED` |
| `DELETE /api/v1/investments/{id}/movements/{movementId}` | `capital:write` | `DeleteMovement` | `BALANCE_OUT_OF_RANGE`, `CAPITAL_UNAVAILABLE`, `HOLDING_OUT_OF_RANGE`, `HOLDING_WOULD_BE_NEGATIVE`, `INVESTMENT_NOT_FOUND`, `MOVEMENT_NOT_FOUND`, `PERMISSION_DENIED`, `RATE_LIMITED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED` |
| `GET /api/v1/dashboard` | `capital:read` | `GetDashboard` | `CAPITAL_UNAVAILABLE`, `PERMISSION_DENIED`, `RATE_LIMITED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED` |

A create carries its kind, so the boundary judges the institution against it with
`AccountKind::fits`, and the balance with `AccountKind::takes`: a wrong pair is the field
`institution` or `balance` of `VALIDATION_FAILED`. An update carries no kind: only the stored account
knows it, so the store judges both with the same functions and answers `INSTITUTION_NOT_ALLOWED` or
`BALANCE_NOT_ALLOWED`. An update's `balance` may be `null`, or left
out, which leaves it as it is.

A transaction names its category by `code`, one everyone has, or by `id`, one the person made: both
or neither is the field `category` of `VALIDATION_FAILED`. A write of one answers the accounts it
changed, with their balances after it. Home's `activity` tells a `movement` from a `transaction` by
`item`, and never carries a transaction's note.

`repeatsMonthly`, in the body of `POST /api/v1/transactions` alone, starts a repetition with the
transaction. A transaction says `repeated` when a repetition recorded it, which an edit leaves so; the
one that started it says `false`. A repetition's `nextOn` is `null` while its `state` is
`account_archived`. The body of its change is the whole of it but the kind, which never changes.

An investment's create and update take `instrumentId`, the canonical UUID of the instrument it
follows, or `null`; any other text is the field `instrumentId` of `VALIDATION_FAILED`. An update's
body is the whole change, so one that leaves it out or sends `null` unlinks. The answer carries
`instrumentId`, `null` when it follows none (BAR-33 plan R8).

A movement's kind decides the figures it carries (BAR-24 plan S9): `quantity` and `unitPrice` for a
`buy` or a `sell`, `unitPrice` for a `price_update`, `amount` for every other. One that is missing,
or sent and not the kind's, is a field of `VALIDATION_FAILED`. Without a kind, or with one the list
lacks, `kind` is the field refused and each figure sent is judged by its form alone, since which
ones belong is unknown. Only the stored investment knows its class, so the store judges the kind
against it, with `MOVEMENT_KIND_NOT_ALLOWED`.

`occurredAt` is answered to the millisecond, as every date of the API is, while the store and the
cursor of a page keep the microsecond: two movements of one millisecond keep their order.

Home's figures are each rounded apart, so a client never adds them up: the total is the sum of the
classes shown, while the holdings of a class, each converted alone, may differ from it by some
cents (BAR-22 spec §3.8). A change that is `null` is one the server cannot measure, never one of
0: a day without its snapshot, as any is between midnight and the job's run, or a currency without
a rate on that day (BAR-26 plan R3). An empty account needs no rate: 0 is worth 0 at any.

A draft is what was read of a receipt, of a statement or of the wallet and its person has not
confirmed (BAR-43 spec §3.9; BAR-49 plan). It counts nowhere. The routes:

| Route | Answers |
| --- | --- |
| `POST /api/v1/receipts` | The draft of a receipt's text: 201, or 200 while it is `ready` already |
| `GET /api/v1/drafts` | A page of the `ready` ones, newest first |
| `GET /api/v1/drafts/{id}` | An open one, `unreadable` included, with its `possibleDuplicate` |
| `POST /api/v1/drafts/{id}/confirm` | The transaction, from the body of `POST /transactions` without `repeatsMonthly`: 201, or 200 to a repeat |
| `DELETE /api/v1/drafts/{id}` | Nothing: it is discarded |

A receipt comes as the lines the phone read on its photo, each with its corners, and is read by the rules
of `domain::receipt`, which are ours (ADR-0057). A person may send 60 an hour, `RATE_LIMITED` past
them. The lines are never stored or logged.

## Use cases

Each holds its ports as public fields and has one `execute`. Every failure of the store is
`CAPITAL_UNAVAILABLE`. Each one that writes for a person, but `StopRepetition`, also holds the kernel's `Clock`,
reads it once and hands the time to the store.

- `ListAccounts`: the person's active accounts, oldest first, then by id; at most 50, so with no
  cursor.
- `CreateAccount`: an account under the id the app gave it, created and last changed at the clock's
  time. The 51st active account, or the 201st in all, answers
  `ACCOUNT_LIMIT_REACHED`; an archived one leaves room among the active.
  This one, `CreateInvestment`, `RecordTransaction`, `RecordTransfer` and `RecordMovement` answer
  `Made`: `First` for the try that made the record, `Repeat` for one sent again, with the record as it
  is now. Each hands its store an `Attempt`: the id, the `Content` that was sent, read before
  anything cuts it to the clock, and `judged`, the record to make or why this use case refuses it,
  which the store reads for a first try alone. So a date, the age of the id, a link or a catalog that
  is down never refuses a repeat.
- `UpdateAccount`: the name, the institution and the balance of an active account of the person's;
  its kind and its currency never change. A balance corrected by hand moves the opening one by the
  difference, or answers `BALANCE_OUT_OF_RANGE` past a bound; `None` leaves it. Another person's account, an archived one or none
  answers `ACCOUNT_NOT_FOUND`; an institution that does not fit the stored kind,
  `INSTITUTION_NOT_ALLOWED`; a balance below 0 for any kind but a credit card, `BALANCE_NOT_ALLOWED`.
- `ArchiveAccount`: archives an active account of the person's whose balance is 0, which leaves the
  list and no longer counts against the limit. A balance other than 0 answers `ACCOUNT_NOT_EMPTY`;
  another person's account, an archived one or none, `ACCOUNT_NOT_FOUND`.
- `ListCategories`: the categories everyone has, by kind, and the person's own, oldest first, the
  archived ones included. Budgets asks through a bridge whether one takes a budget (BAR-45 plan R6).
- `CreateCategory`: a category of the person's own under a new id, a UUID v7. The 31st active one,
  or the 201st in all, answers `CATEGORY_LIMIT_REACHED`; a name an active one of its kind has, in
  any case, `CATEGORY_NAME_TAKEN`.
- `RenameCategory` and `ArchiveCategory`: of an active one of the person's; any other answers
  `CATEGORY_NOT_FOUND`. The kind never changes. An archived one stays with its transactions, takes
  no new one and frees its name.
- `RecordTransaction`: an income or an expense under the app's id, at the instant that
  the kernel's `record_date::recorded_at` gives, as a movement's; a date it refuses answers
  `TRANSACTION_DATE_NOT_VALID`, and the 100,001st transaction of the person
  `TRANSACTION_LIMIT_REACHED`. It answers the transaction and its account after it.
  Asked to, it starts a repetition in the same step; a person with 50 already gets
  `REPETITION_LIMIT_REACHED` and no transaction.
- `EditTransaction`: every part of a transaction, its kind and its account included, and answers the
  accounts it changed, one or two. A category it had already stays, archived since or not.
- `DeleteTransaction`: deletes a transaction for good, and answers its account without it.
  Recording, editing and deleting answer `ACCOUNT_NOT_FOUND` when an account they change is archived,
  the one an edit leaves included, and `BALANCE_OUT_OF_RANGE` when a balance would end past a bound.
- `ListTransactions`: a page of the person's transactions, newest first, then by id, those of
  archived accounts included, by month, kind, category and account. The month is one of the
  person's time zone, asked for only then. Everyone may list them all.
- `ListRepetitions`: every repetition of the person's, in the order they were started, those of
  archived accounts included; at most 50, so with no cursor.
- `ChangeRepetition`: the account, the amount, the category, the note and the day of a repetition. It
  reads the kind from the list first. A category it had already stays, archived since or not; an
  archived account answers `ACCOUNT_NOT_FOUND`, the one it has included. Nothing recorded changes.
- `StopRepetition`: deletes a repetition; what it recorded stays.
- `RecordRepetitions`: every month that is due of everyone's, each in a step of its own, the oldest of
  a repetition first. No route calls it: `barras-ingest` does, as its job `record_repetitions`, every
  hour. One that `TRANSACTION_LIMIT_REACHED` or `BALANCE_OUT_OF_RANGE` refuses is passed over and stays
  due, and after the first of the two so are that person's others, without a step each. One whose step
  fails otherwise holds no one back, and the run ends with the first such error; five in a row, or a
  failure to read which are due, end it at once. What it recorded is kept. It answers both counts.
- `RecordTransfer`: money moved between two of the person's active accounts under the app's id, neither
  income nor expense, by the rules of a transaction's date, and answers it with both accounts after
  it. Between two currencies the person writes what arrives too, and within one they do not:
  otherwise `CONVERTED_AMOUNT_NOT_VALID`. The 100,001st answers `TRANSFER_LIMIT_REACHED` (BAR-114
  plan R2, R3, R11).
- `DeleteTransfer`: deletes a transfer for good, and answers both accounts without it; with either of
  them archived it answers `ACCOUNT_NOT_FOUND`. A transfer is never edited (BAR-114 plan R4).
- `ListTransfers`: a page of the person's transfers, as `ListTransactions` gives theirs, by account.
- `GetMonth`: a month's income, expenses, what is left and the expenses by category, as `CashFlows`.
  The current month in the person's zone, the one before and those to come are everyone's; an older
  one needs the plan feature `FullHistory`, else `PLAN_REQUIRED`, judged before any money is read.
- `GetSpending`: the current month and the current week of the person's zone, from Monday to Sunday,
  each with its first and last day and the `CashFlows` of its expenses alone, which budgets measures
  its limits against through a bridge. An income is left out before the rates are asked for, so that
  one on a day without a rate takes no currency from the expenses. It reads the zone and the clock once, and asks for the rates of both once (BAR-45
  plan R2, R3).
- `GetPlaces`: some of the person's accounts and investments, active or archived, each a `Place` with
  its kind, its currency and what it holds, an investment valued as `ListInvestments` values it. Goals
  reads through a bridge what holds a person's money. One query for the accounts, one for the
  investments and one for the prices, and none that has nothing to ask (BAR-51 plan R5).
- `GetPlaceCurrencies`: the currency of each, with no price asked for.
- `ConvertSums`: sums of several currencies in one, at the rates in force today in Bogotá, with whom
  the rates used are owed to: the one conversion, for another module (ADR-0043; BAR-51 plan R6).
- `ListInvestments`: the person's active investments, oldest first, then by id; at most 50, so with
  no cursor. Each is a `ValuedInvestment`: at its market price when the instrument it follows has a
  quote in force, and at its stored value otherwise (ADR-0049). It reads the investments, then the
  prices of the instruments they follow, each asked for once; when they follow none, it asks for
  none. Prices that cannot be read are `CAPITAL_UNAVAILABLE`, never a stored value passed off as
  today's. `sources` is whom the prices that value one are owed to, each once (BAR-36 plan R10).
  The use cases that write ask for no price: each answers the stored value, which its
  route says is `entered` (BAR-36 plan R5).
- `CreateInvestment`: an investment under the app's id, which holds nothing until its first
  movement. The 51st active investment, or the 201st in all, answers
  `INVESTMENT_LIMIT_REACHED`; an archived one leaves room for another active one. Given an instrument, it asks the catalog, and `linking::decide` judges the link
  before anything is written; given none, the catalog is not asked.
- `UpdateInvestment`: the name, the institution and the instrument an investment follows; its class,
  its currency and its figures never change here. Given an instrument, it asks the catalog before
  the store's step, as a use case reads what can fail first (ADR-0039), and hands the answer to the
  store as a `LinkRequest`, which the store judges on the locked row.
- `ArchiveInvestment`: archives an investment whose quantity is 0; any other answers
  `INVESTMENT_NOT_EMPTY`, even when its value is 0.
- `RecordMovement`: a movement under the app's id, at the instant that
  the kernel's `record_date::recorded_at` gives from the clock's reading, the one that is also the investment's
  last change; a date it refuses refuses a first try. It answers `Recorded`, the stored movement and
  the investment after it. The 5,001st movement answers `MOVEMENT_LIMIT_REACHED`; one that the
  replay refuses, the code of `holding::replay`.
  With an account named, a buy and a deposit take from it and a sell and a withdrawal bring to it,
  in the store's same step: what the movement is worth in the investment's currency, or what the
  person wrote for an account in another. `Recorded` then holds the account too (BAR-114 plan R5,
  R6).
- `DeleteMovement`: deletes a movement, not only the latest, and answers the investment as the rest
  leave it. When the replay refuses the rest, nothing is deleted and the answer is its code; a
  movement that is not the investment's answers `MOVEMENT_NOT_FOUND`.
  The account it had named gets back what it moved; one archived since keeps its balance of 0, and
  its opening balance moves (BAR-114 plan R7).
- `ListMovements`: a page of an investment's movements, newest first, then by id, with the cursor of
  the next page when there is one.
- `GetDashboard`: everything Home shows of a person's capital, as a `Dashboard`. It reads the clock
  once, for the day in Bogotá, and asks the store, then the prices of what it answered, at the same
  time as the rates: both sides always end, and when both fail the answer is the store's error, or
  the prices'. The prices are asked for as `ListInvestments` asks, with the closes of the three
  baseline days, through the one service, `services::followed_prices` (BAR-36 plan R8). A total that no `Figure` holds
  is `CAPITAL_UNAVAILABLE` too, its cause in the log (BAR-26 plan R1, S7).
- `RecordSnapshots`: the capital everyone holds now, as that of the day before the one it is given,
  the run's in Bogotá, an investment that follows an instrument at what it closed that day at. The
  closes are read once, before the first batch; when they cannot be, nothing is written and the
  run fails, to be retried (ADR-0049). No route calls it: `barras-ingest` does, as its job `capital_snapshots`,
  just after midnight. It walks the people batch by batch until one has no one, and answers the
  day, the rows written and the people left out. A batch that fails ends the run and keeps those
  before it; a second run of the same day adds only the people without a row (BAR-25 plan S3, S5).
- `ReadReceipt` counts the receipt against the person's limit, reads its lines with
  `receipt::read_receipt`, and keeps what they say through `KeepReading`.
- `KeepReading` makes one draft of a source however many times it is sent, from what was read of it.
  `ListDrafts` and `GetDraft` read them. `ConfirmDraft` records the transaction sent and closes the
  draft in one step; `DiscardDraft` closes it alone. `ExpireDrafts`, the job's, closes what has waited
  30 days.

Every use case that takes an investment's id answers `INVESTMENT_NOT_FOUND` for another person's, an
archived one or none, before the store judges anything else. So an archived investment's movements
are out of reach with it.

## Ports

- A step that makes a record claims its id first, in `barras.record_claims`, right after it holds the
  person: the kernel's `claim::decide` says whether one claimed already is a repeat, which only reads, or is
  refused. A step refused leaves no claim. A deletion marks the claim at the same point, so that both
  lock in one order (BAR-116 plan R2, R7).
- `AccountStore`: `list`, in one query; `among`, those of some ids, the archived ones included; `create`, `update` and `archive`, each one step that the
  Postgres adapter runs in one transaction and that decides inside it with a function of the
  domain (ADR-0039): `create` counts the person's accounts under a lock of the person's and
  decides with `limits::may_add`; `update` reads the active account and applies the change with
  `Account::changed`, which judges the institution with `AccountKind::fits` on the stored kind;
  `archive` reads it the same way and decides with `limits::may_archive`. Each write takes `at`,
  the time of its use case's `Clock`. An account of another person or an archived one is
  `ACCOUNT_NOT_FOUND`, as one that does not exist.
- `CategoryStore`: `list`, in one query; `create`, which counts under a lock of the person's and
  decides with `limits::may_add_category`; `rename`, under the same lock, by which either finds a
  name taken before the unique index would refuse it; and `archive`, which locks the row, so that a
  transaction that takes the category meanwhile comes first or finds it archived.
- `TransactionStore`: `record`, `edit` and `delete`, each in one transaction that holds the
  person, whom the purge holds first too, then locks the transaction's row, then the accounts by id, then the category, decides with `ledger::decide`, and
  stores the transaction and the balances; `list`, a page by keyset, after a `TransactionKey`.
  A `record` that starts a repetition does so last, under a lock of the person's that counts them.
- `RepetitionStore`: `list`, in one query; `change`, `stop` and `record_next`, each in one transaction
  that holds the person, then the repetition's row, then the accounts, then the category, and
  decides with `Repetition::changed` and `Repetition::is_due`; `due`, a page of everyone's by id. It
  reads each person's time zone itself. `record_next` judges the locked row again, records one month
  and moves `next_on` on, or answers `NotDue`.
- `DraftStore`: `keep`, `list`, `find`, `confirm`, `discard` and `expire`, over the person's drafts.
  `confirm` takes the claim of the transaction's id, then the draft, and goes on as
  `TransactionStore::record`; `expire` is of everyone's, a batch at a time.
- `Fingerprints`: what tells a source read before from a new one, which the crypto adapter makes
  under a key of its own. It cannot fail.
- `ReadingLimits`: `receipt`, which counts a receipt a person sent and refuses it past 60 an hour, on
  Valkey's clock. While Valkey does not answer, no receipt is read: `CAPITAL_UNAVAILABLE`.
- `TransferStore`: `record`, `delete` and `list`, as `TransactionStore`'s, over the same locks,
  deciding with `transfer::record` and `transfer::undo` (BAR-114 plan R8).
- `CashFlowStore`: `sums`, one per category, currency and Bogotá day over a range of days in a time
  zone, in one query on the read pool; `day_in`, the day it is in a zone, which the database alone
  knows.
- `PersonZone`: `of`, the time zone a person's months are counted in. Settings keeps it, so the
  composition root bridges the two, `apps/api/src/person_zone.rs` on settings' `GetSettings`.
- `InvestmentStore`: `list` and `among`, each in one query; `create`, `update` and `archive`, as `AccountStore`'s;
  `record` and `delete`, each in one transaction that holds the person, then locks the investment's row before it reads its
  movements and holds it until it commits, so that two movements of one investment never judge the
  same past. `record` decides in this order: the active investment of the person, then
  `limits::may_add_movement`, then `holding::replay`; `delete`, the investment, the movement, then
  the replay of the rest. Each writes the figures of the replay, and `at` as the investment's last
  change. `movements` reads a page by keyset, after a `MovementKey`, one movement past the limit,
  which `movement_key::page_of` turns into the kernel's `Page`.
- `SnapshotStore`: `record`, one batch of people by id in one step, after the last person of the
  batch before: a row per class and currency each holds, account balances counting in `bank`,
  archived accounts and investments left out. It reads the stored balances and values as they are,
  but for an investment whose instrument is among the closes it is given: its quantity at that
  close, to the cent `holding::value` gives, or its stored value when no value holds that.
  A person who has a row that day gains none, and one whose sum in any class fits no amount, at
  10^18 or -10^18, is left out whole and counted (BAR-25 plan R1, R2). It answers `SnapshotBatch`, whose
  `last` is `None` when no one was left.
- `DashboardStore`: `read`, what Home is put together from, all of one moment, as `StoredCapital`:
  the active accounts; the active investments, each with the unit price it had at the end of each
  of the three baseline days; the snapshots of those days; and the latest `ACTIVITY_LIMIT`, 10, of
  the movements, of the transactions and of the transfers, each apart, those of archived investments and accounts
  included and price updates left out (BAR-26 plan S2; BAR-44 plan R10; BAR-114 plan R10).
- `ExchangeRates`: `in_force`, the rate of each currency in force on each of the days it is asked
  for, as `ExchangeRate`s, the TRM before the rates crossed through it. Another module owns the
  rates, so the composition root bridges the two (BAR-22 spec §3.6).
- `MarketPrices`: `in_force`, the price in force of each instrument asked for that has one, with the
  time of its quote, its closes of the days asked for and whom they are owed to, as
  `InstrumentPrice`s. Markets owns the
  quotes and says which are in force, so the composition root bridges the two,
  `apps/api/src/market_prices.rs` on markets' `GetPrices` (ADR-0049).
- `DayCloses`: `closes_of`, what each instrument closed a day at, when it did. `barras-ingest`
  alone asks for it, bridged by `apps/ingest/src/day_closes.rs` to markets' `GetDayCloses`.
- `InstrumentCatalog`: `listed`, the class and the currency of a listed instrument, as a
  `ListedInstrument`, or none for an id the catalog does not list, a delisted one included. Markets
  owns the catalog, so the composition root bridges the two, `apps/api/src/instrument_catalog.rs` on
  markets' `GetInstrument` (BAR-33 plan R9).

The fakes, in memory and able to fail, are in `src/testing.rs` and `src/testing/`,
behind the `testing` feature: `FakeAccountStore`, `FakeCategoryStore` and `FakeInvestmentStore`,
which keep every person's rows, archived ones included, share the claims of every id, and decide with the domain's functions as
the adapter does; `FakeTransactionStore`, over the accounts and the categories, a `CashFlowStore`
too; `FakeRepetitionStore`, over the transactions, two due ones a page; `FakeTransferStore`, over the accounts; `FakeDraftStore`, over the accounts, the categories and the
transactions, two drafts expired a batch; `FakeFingerprints`, which numbers the sources; `FakeReadingLimits`, which refuses whom a test says; `FakePersonZone`, the zones a test sets; `FakeSnapshotStore`, over the accounts and the
investments, two people a batch; `FakeDashboardStore`, over what all of them hold; `FakeExchangeRates`, `FakeMarketPrices` and `FakeDayCloses`, the rates, the
prices and the closes a test puts in; `FakeInstrumentCatalog`, the
instruments a test lists and delists; the `Outage` of each; and
`Fakes`, which builds the use cases on them and on a `FixedClock` at the Unix epoch.

## Domain

- `Account`: its id, `AccountId`, its name, kind, institution, currency, balance, opening balance,
  `None` until something first moves it, and the times it was created and last changed.
  `NewAccount::open` makes one at a time; `Account::changed` applies an `AccountChange`, the name,
  the institution and the balance; `Account::posted`, what a write that moves it adds or takes.
- `AccountKind`, a catalog of the kernel's `FixedCode` (ADR-0042): `bank`, `exchange`, `broker`,
  `cash` and `credit_card`, held to its codes by the kernel's `assert_catalog`. `fits` is the rule of
  the institution: `cash` takes none, every other kind one of the kernel's `Institution`, whatever
  its group. `takes` is the rule of a balance written by hand: 0 or more, or either sign for
  `credit_card`.
- `Name`, an account's or an investment's: 1 to 64 characters after trimming, by the kernel's
  `written_name`, the rule of `PersonName` at another length (BAR-23 plan R3). Its `Debug` shows
  `******`.
- `Balance`: an amount between -10^18 and 10^18, neither included, by the rule of the kernel's
  `Money`: at most 2 decimal places and 18 integer digits, so it fits `numeric(20,2)`, kept at two
  places. Its currency is the account's, which never changes. Below 0 it is
  what the account owes. Its `Debug` shows `******`, as settings' income does.
- `claim::decide`, the kernel's, whose `ClaimError` becomes the module's here: a repeat, `RECORD_DELETED` or `RECORD_ID_TAKEN`, from the person's claim of the id,
  if any, and what was sent. `ClaimId` is any record's id, a UUID v7: `may_be_new` refuses one made
  over 90 days ago or over a day ahead, by the time it carries.
- `Content`, the kernel's, which `domain::content` writes for each kind of capital's: what was sent, written from its parsed values as one text, of which the store keeps the
  digest alone. A test pins the text of each kind: another text would refuse the honest repeats of
  what an earlier release recorded. Its `Debug` is hidden (BAR-116 plan R4).
- `Transaction`: its id, `TransactionId`, its currency, its account's, and its `TransactionDetails`:
  the account, an `Amount`, the category, when it happened and a `Note`, if any, of 1 to 200
  characters by the rule of `Name`, its `Debug` hidden. Its kind is its category's. `is_repeated` says
  whether a repetition recorded it. `NewTransaction` is one to record by hand, with the id of the
  repetition it starts, if any.
- `Repetition`: its id, `RepetitionId`, its `RepetitionDetails`, its account's currency, `next_on`, the
  day it records next, and its `RepetitionState`, `active` or `account_archived`, read from the
  account. Its calendar is pure, on days of the person's zone: `started`, the first `next_on` after a
  transaction; `is_due`, from an hour after its day begins; `following`, the one after a record; and
  `changed`. `RepetitionDay` is 1 to 31, and a month that lacks it takes its last one (BAR-115 plan R1).
- `TransactionKind`, a catalog: `income` and `expense`. `IncomeCategory`, a catalog of 5, is
  capital's; `ExpenseCategory`, of 13, the kernel's.
- `CategoryChoice`: a `DefaultCategory`, a code of one of the two catalogs, or an own category's id
  with its kind: never both. `Category` is one of the person's own.
- `ledger::apply`: an account after the `Posting`s of a write, each an account and what is added to
  it, below 0 when it takes away: a pure function of them and the locked accounts, and the one
  decision that moves a balance (ADR-0055). The account moves by the sum of its own, so a write is
  refused only by where it ends. `ledger::decide` says the postings of a transaction recorded, edited
  or deleted, and applies them (BAR-44 plan R3; BAR-114 plan R1). `ledger::converted` is the rule of
  the amount in a second currency (BAR-114 plan R3).
- `movement_account::record` and `movement_account::undo`: the account of a movement after it is
  recorded, by its `NamedAccount`, and after it is deleted, by the `MovedAccount` it kept.
- `Transfer`: its id, `TransferId`, what it moved, `MovedMoney`, between two `TransferAccounts`,
  never one, their currencies, its instant and its `Note`. `transfer::record` and `transfer::undo`
  decide both accounts after it.
- `CashFlows::of`: what came in and went out over a range of days, `DaysInZone`, in each currency
  with a rate today and on the day of every sum it shows. Each `CategorySum` converts and is rounded
  once, and every figure adds those parts, so they agree to the cent. A sum without a rate on its
  day is `unconverted`, in its own currency.
- `Investment`: its id, `InvestmentId`, its name, class, institution, currency, the instrument it
  follows, if any, the quantity, the last price and the value its movements give it, and the times
  it was created and last changed. `NewInvestment::open` makes one that holds nothing;
  `Investment::changed` applies an `InvestmentChange`, the name, the institution and the link
  asked for, the three things that may change, and judges the link with `linking::decide` against
  the one stored. Any institution goes with any class.
- `linking::decide`: the instrument an investment follows (BAR-33 plan R8). No id asked for is no
  link; the id stored already is kept unchecked, so an investment whose instrument was delisted is
  still renamed; a bank's investment, an id the catalog does not list, as `LinkRequest` carries its
  answer, or an instrument of another class or currency answers `INSTRUMENT_NOT_LINKABLE`.
- `AssetClass`, a catalog: `crypto`, `stocks` and `bank`.
- `MovementKind`, a catalog: `buy`, `sell`, `price_update`, `dividend`, `deposit`, `withdrawal` and
  `interest`. `takes` says which classes take a kind, and `shape` what it carries: a
  `MovementShape`, `Trade`, `Price` or `Cash`.
- `Movement`: its id, `MovementId`, its kind, when it occurred and its `MovementFigures`: a quantity
  and its unit price, a unit price, or an amount. `NewMovement` is one not recorded yet: `record`
  makes it a `Movement`, under its id and at the instant it is kept at. Both constructors refuse
  figures that do not fit the kind.
- `Quantity`, a movement's, over 0; `UnitPrice`, 0 or more; `HeldQuantity`, an investment's, 0 or
  more. Each has at most 18 digits before its point, 18 after it and 28 significant digits, so
  that `Decimal` and `numeric(38,18)` both hold it exactly; one past a bound is refused, never
  rounded, and zeros after the last decimal are dropped (BAR-24 plan S3). `Quantity::parse` and
  `UnitPrice::parse` read the wire form. Their `Debug` shows `******`.
- `Amount`, the money a movement or a transaction carries, over 0, and `Value`, an investment's, 0
  or more: both sized as `Balance`, their currency the investment's or the account's, their `Debug`
  hidden.
- `holding::replay`: the `Figures` that an investment's movements give it, its quantity, its last
  price and its value, from all of them in order of instant and then of id. A kind the class does
  not take answers `MOVEMENT_KIND_NOT_ALLOWED`, before any figure. The holding below 0 at any date
  answers `HOLDING_WOULD_BE_NEGATIVE`; the holding at 10^18 at any date, a final quantity of more
  than 28 significant digits or a value at 10^18, `HOLDING_OUT_OF_RANGE` (BAR-24 plan R1, S4). The
  last price is that of the latest movement that carries one, 1 for a bank product's; with none,
  there is no price and the value is 0.
- `holding::value`: the exact product of a quantity and a price, rounded once, to the cent, by the
  kernel's `round_money` (BAR-24 plan S5).
- `Valuation::of`: what values an investment, `Entered`, its movements, or `Market`, its quantity at
  the price in force of the instrument it follows, through `holding::value`, with the time of the
  quote. Nothing is stored. A price past the bounds of a `UnitPrice`, or a product at 10^18, falls
  back to `Entered` and fails nothing (ADR-0049; BAR-36 plan R6).
- The kernel's `record_date::recorded_at`: the instant a movement is recorded at, in UTC and cut to the
  microsecond: the one sent, or the clock's when the one sent is after it by 5 minutes at most. One
  later than that, or before 1900 in Bogotá, answers `MOVEMENT_DATE_NOT_VALID` (BAR-24 plan R2). A
  transaction's date follows the same rule, with `TRANSACTION_DATE_NOT_VALID`.
- The kernel's `RecordKey`: an instant and an id, the order of the replay and of the lists, `MovementKey` for a
  movement, `TransactionKey` for a transaction and `TransferKey` for a transfer. `encode` writes it into the kernel's `Cursor` as
  `<Unix microseconds>_<id>`, and `decode` refuses any other text, an instant before 1900 included
  (BAR-24 plan S8). `record_key::page_of` makes a page of the records read for it, with the cursor of
  the next when one more was read.
- `limits`: `ACCOUNT_LIMIT`, 50 active accounts a person, and `ACCOUNT_TOTAL_LIMIT`, 200 with the
  archived ones; `may_add`, which refuses the next past either with
  `ACCOUNT_LIMIT_REACHED`; `may_archive`, which refuses a balance other than 0 with
  `ACCOUNT_NOT_EMPTY`. For the investments, `INVESTMENT_LIMIT`, 50 active ones a person,
  and `INVESTMENT_TOTAL_LIMIT`, 200 with the archived ones;
  `may_add_investment` and `may_archive_investment` do the same, with `INVESTMENT_LIMIT_REACHED`
  and `INVESTMENT_NOT_EMPTY`; `MOVEMENT_LIMIT`, 5,000 movements an investment, of every kind, and
  `may_add_movement`, which refuses the next with `MOVEMENT_LIMIT_REACHED` (BAR-24 plan R3). For the
  own categories, `CATEGORY_LIMIT`, 30 active, `CATEGORY_TOTAL_LIMIT`, 200 with the archived ones,
  and `may_add_category`, with `CATEGORY_LIMIT_REACHED`. For the transactions, `TRANSACTION_LIMIT`,
  100,000 a person, and `may_record_transaction`, with `TRANSACTION_LIMIT_REACHED`; for the transfers,
  the same with `TRANSFER_LIMIT`, `may_record_transfer` and `TRANSFER_LIMIT_REACHED`. For the
  repetitions, `REPETITION_LIMIT`, 50, and `may_add_repetition`, with `REPETITION_LIMIT_REACHED`. The three that
  record also refuse, each with its code, a person with the kernel's `DELETED_LIMIT`, 100,000, records of any kind
  deleted in the last 91 days, counted apart from the live ones (BAR-116 plan).
- `Figure`, the kernel's, shared with budgets: money that was computed, a sum, a conversion or a difference: at two places, at most 26
  digits before its point, below 0 when it is a change or when more is owed than held. Its `Debug` is hidden. One past that is
  `FigureTooLarge` (BAR-26 plan R1).
- `ExchangeRate`: how many pesos a currency is worth on a day, `PesosPerUnit`, and the
  `Attribution`s it must be credited with. `DayRates` are those of one day: `convert` takes a figure
  from a currency to another through the peso, in whole numbers and rounded once, half away from
  zero (ADR-0043); `None` when one of the two has no rate.
- `Attribution`: whom a rate or a market price is owed to (ADR-0012). `valuation::owed_to` gives
  those of the prices that value an investment: one that values nothing is owed to nobody.
- `Change`: how much a figure moved, in money and as a `Percent`, which is `None` when the figure
  was 0 or less. `change::of_price` is the percent between two unit prices alone.
- `Periods`: one of something for each period a change is measured over, 1, 7 and 30 days;
  `Periods::before` gives their baseline days, and `periods::end_of` the instant a day ends in
  Bogotá.
- `CapitalFigure`: the capital in one currency: the total, each class, and their changes. A class is
  the sum of its parts, each converted and rounded, and the total the sum of the classes, so that
  what is shown adds up. `DayCapital` is what was held on a day with the day's rates; a period has
  no change when its day has no snapshot, or lacks the rate of a currency held now or of the one
  shown (BAR-22 spec §3.10; BAR-26 plan R3). `UnconvertedSum` is money in a currency without a rate
  today, which no figure counts.
- `Holding`: an account or an investment as Home lists it, an account counting as `bank`.
  `Holding::of_investment` values it as `Valuation::of` does, and `quote_at` says when the market
  gives its value; an account's balance is never the market's. Its change is that of
  the unit price which values it: a market price is compared with the instrument's close of each
  baseline day, or, on a day without one, with the unit price the investment had by then.
  `dashboard_holding::in_order` puts them by class, then by value in pesos, the largest first, then
  by id (BAR-26 plan R4).
- `Activity`: a `MovementActivity`, a movement with its investment's name, class and currency, whose
  amount is its money, or its quantity at its unit price, `None` when no `Value` holds that (BAR-26
  plan R2); a `TransactionActivity`, a transaction with its account's name; or a `TransferActivity`, a
  transfer with both accounts' names. The last two come without their note.
  `activity::latest` merges the newest of each into the newest 10, by instant and then by id.
- `Dashboard::of`: all of it put together, from `StoredCapital`, the market prices and the rates,
  with whom they are owed to in `sources`: the rates' first, then the market prices' that value a
  holding, each once (BAR-36 plan R10).

- `Draft`: an open one, with its `DraftSource` and, unless it is `unreadable`, its `Proposal`: the
  account picked, the `ReadParts`, each part `None` when it could not be told, and the transaction
  that may be its duplicate. `draft::decide` says whether a source makes a draft, is read again on
  the one it made, or answers it as it is. `Merchant` and `Fingerprint` show nothing in `Debug`.
- `receipt::read_receipt`: from the `ReceiptLine`s of a receipt, each a `LineText` and its `Corners`,
  to its `ReadParts`, or `None` when it says neither a total nor a date. It straightens
  the receipt by one direction taken from all its lines (`straight`), joins the pieces of each row
  (`rows`), then reads each part by itself (`total`, `date`, `currency`, `merchant`). A line of no
  area, or that runs another way, is left out; an amount as near to two rows gives no total. What
  two rows say differently and as firmly is `None`, and so is a part its own type refuses.

## Errors

`CapitalError`, in `src/domain/errors.rs`:

- the accounts': `ACCOUNT_NOT_FOUND`, `ACCOUNT_LIMIT_REACHED`, `ACCOUNT_NOT_EMPTY`,
  `INSTITUTION_NOT_ALLOWED` and `BALANCE_NOT_ALLOWED`;
- the categories': `CATEGORY_NOT_FOUND`, `CATEGORY_LIMIT_REACHED` and `CATEGORY_NAME_TAKEN`;
- the transactions': `TRANSACTION_NOT_FOUND`, `TRANSACTION_LIMIT_REACHED`,
  `TRANSACTION_DATE_NOT_VALID` and
  `BALANCE_OUT_OF_RANGE`, which a correction by hand answers too;
- the repetitions': `REPETITION_NOT_FOUND` and `REPETITION_LIMIT_REACHED`;
- the drafts': `DRAFT_NOT_FOUND`, for a closed one and for another person's alike,
  `DRAFT_LIMIT_REACHED`, `RECEIPT_ALREADY_RECORDED` and `RATE_LIMITED`, which says when to try again;
- the ids': `RECORD_ID_TAKEN`, for other content and for another person's id alike, `RECORD_DELETED`,
  and `VALIDATION_FAILED` for one too old or ahead, which the HTTP adapter answers as the field `id`;
- the month's: `PLAN_REQUIRED`;
- the investments': `INVESTMENT_NOT_FOUND`, `INVESTMENT_LIMIT_REACHED`, `INVESTMENT_NOT_EMPTY` and
  `INSTRUMENT_NOT_LINKABLE`, of kind validation;
- the movements': `MOVEMENT_NOT_FOUND`, `MOVEMENT_LIMIT_REACHED`, `MOVEMENT_KIND_NOT_ALLOWED`,
  `MOVEMENT_DATE_NOT_VALID`, `HOLDING_WOULD_BE_NEGATIVE` and `HOLDING_OUT_OF_RANGE`;
- the store's: `CAPITAL_UNAVAILABLE`, which a failure of the rates, of the prices or of the time zones answers too, and a total that no
  `Figure` holds.

A domain type's constructor returns its own error, with no code, naming the rule broken and never
the input: `Name`'s is the kernel's `WrittenNameError`, `Balance`'s `BalanceError`, `Amount`'s and
`Value`'s `AmountError`, the quantities' and the unit price's `FigureError`, a movement's
`MovementError`, a note's the kernel's `WrittenNameError`, and a cursor's `RecordKeyError`.

## Tables

It owns ten, which the Postgres adapter reaches on the primary pool, and on the read pool for
Home and the months. Of other modules' tables it reads the ids of `barras.users`, to walk everyone when it
writes the snapshots, and the time zone in `barras.user_settings`, for the repetitions:

- `barras.accounts`: one row per account, archived ones included, each with its person, going with
  their account. The balance is the opening one and all that moved it: its transactions, its
  transfers and the movements that name it (ADR-0055).
- `barras.categories`: one row per category a person made, archived ones included, going with their
  account. Those everyone has are codes, with no row.
- `barras.transactions`: one row per income or expense, going with its account, and so with its
  person: it has no foreign key to `barras.users`, since the account's holds the person. The keys to the account and to the own category carry the person.
- `barras.repetitions`: one row per repetition, going with its account, and so with its person, as a
  transaction does. A stopped one is deleted. The job `record_repetitions` of `barras-ingest` moves
  `next_on` on in the transaction that records a month.
- `barras.transfers`: one row per transfer, going with either of its accounts, and so with its person,
  as a transaction does.
- `barras.transaction_drafts`: one row per source read, going with its person. Only a `ready` one holds
  what was read; of a closed one the fingerprint stays, and the transaction it became until that one
  is deleted. The job `expire_drafts` of `barras-ingest` closes those of over 30 days.
- `barras.investments`: one row per investment, archived ones included, each with its person, going
  with their account. Its quantity, last price and value are those its movements give, written in
  the transaction that records or deletes one (BAR-24 plan S6). `instrument_id` is the instrument
  it follows, or null, with no foreign key: markets owns `barras.instruments` (ADR-0003), and a
  link to an instrument delisted since stays valid (BAR-33 plan S4).
- `barras.investment_movements`: one row per movement, with the figures of its kind and nulls for
  the others, going with its investment and its person. An archived investment keeps its own.
  `account_id` and `account_amount` are the account it names, if any, and what it moved there.
- `barras.record_claims`: one row per id the app gave a record, with the SHA-256 of what it sent, or
  with none and the time once the record is deleted, going with its account. A deletion, and a
  first try of a transaction, a transfer or a movement, clears the 1,000 oldest of the person's of over
  91 days before. A record made before BAR-116, by a seed or by a repetition, has none until it is deleted.
- `barras.capital_snapshots`: one row per person, day, class and currency, what they held when the
  day ended, a linked investment at the market's close, going with their account. The job `capital_snapshots` writes a person's day once, and
  no read writes one (ADR-0043).

Locally, `seeds/20261218071731_demo_accounts.sql` gives the demo user three accounts: a bank
account in COP, an exchange's balance in USD and cash in COP (BAR-22 spec §3.20).
`seeds/20261219171850_demo_investments.sql` gives it three investments with their movements: a
crypto in USD, a stock in COP and a CDT in COP. Their stored figures are written by hand, and
`int_seed` of the Postgres adapter compares them with `holding::replay`.
`seeds/20261219192902_demo_snapshots.sql` gives it a snapshot for each of the 35 days before the
one the seeds run on, in the classes and currencies it holds, with invented figures;
`seeds/20261219192901_demo_rates.sql` gives the rates that convert them.
`seeds/20261221085000_demo_instrument_links.sql` makes its crypto follow BTC-USD and its stock
ECOPETROL, unless the person has linked them since.
`seeds/20261224100000_demo_transactions.sql` gives it a category of its own and eight transactions, of
the month the seeds run in and of the one before, in the two accounts in COP.
`seeds/20261226100000_demo_repetitions.sql` repeats its salary and its rent from the month after.
`seeds/20261224220000_demo_transfers.sql` gives it a credit card with a debt, a purchase on it, a
payment of it from the savings, and a stock bought with money of the savings. The balances stay as
they are and the opening ones are written by hand; `int_seed` adds up all that moved each and
compares.
