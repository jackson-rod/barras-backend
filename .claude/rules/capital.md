---
paths:
  - "crates/modules/capital/**"
  - "**/src/capital/**"
  - "apps/ingest/src/snapshots.rs"
  - "apps/ingest/src/day_closes.rs"
  - "apps/ingest/src/repetitions.rs"
  - "**/tests/**/*capital*.rs"
  - "**/tests/**/*dashboard*.rs"
  - "**/tests/**/*record_once*.rs"
  - "apps/api/examples/load_dashboard.rs"
  - "**/src/capital.rs"
  - "apps/api/src/{exchange_rates,instrument_catalog,market_prices}.rs"
  - "**/tests/**/*snapshots*.rs"
  - "**/tests/**/*repetitions*.rs"
---

# Capital

## Contract with the app

- Home and `GET /api/v1/investments` value an investment that follows an instrument with a quote in force, one less than 7 days old, at its quantity times the quote's price, and any other at its stored value. `valuedBy` says which, `market` or `entered`, and `quoteAt` the quote's time. Nothing is stored, and a write answers `entered`. The `sources` of both credit the source behind each market value, Home's after those of its rates (ADR-0012, ADR-0049; BAR-36 plan R5 to R7, R10).

- `activity` of Home holds the 10 newest of the movements, the transactions and the transfers, archived investments and accounts included, told apart by `item`, `movement`, `transaction` or `transfer`. The last two carry no note there (BAR-43 spec §3.8; BAR-44 plan R10; BAR-114 plan R10).
- A month is counted in the person's time zone, and each sum converts at the rate of its Bogotá day. The current month, the one before and those to come are everyone's; an older one needs `FullHistory`, else `PLAN_REQUIRED`, which the use case answers (BAR-43 spec §3.5; BAR-44 plan R8, R9).

- A person holds at most 30 active categories of their own and makes at most 200, the archived ones included, since the list answers them all without a cursor: `CATEGORY_LIMIT_REACHED` past either (BAR-43 spec §3.4; BAR-44 plan).

## Balances

- An account's balance is stored, and is its opening balance plus all that moved it, its income, expenses, transfers and movements, at every moment. Every write of one says its postings and `ledger::apply` alone turns them into balances, in the database transaction that stores both; nothing else writes one beside the balance. `opening_balance` is null until the first of them. A balance written by hand is 0 or more, or of either sign on a `credit_card`, whose balance below 0 is what is owed (`AccountKind::takes`): a create refuses the field, and an update answers `BALANCE_NOT_ALLOWED`. A correction moves the opening balance by the difference; `Balance` itself, a snapshot's sum and Home's figures may be below 0, and an investment's `Value` never is (ADR-0055; BAR-44 plan R1 to R3; BAR-114 plan R1, R9).
- A write of a transaction holds the person first, `FOR KEY SHARE`, then locks the transaction's row, then the accounts by id, then the category; a write of a transfer or of a movement does the same with its own row, the transfer's or the investment's. Keep that order: it is what keeps two writes, or a write and the purge, from waiting for each other (BAR-44 plan R4).
- Money between two of a person's accounts is a transfer, a row of `barras.transfers` that no month counts, never edited. A movement may name an account, whose balance it moves; its deletion gives that back, and with the account archived since moves the opening balance, so that the balance stays 0. Between two currencies the person writes the second amount, and only then: `ledger::converted`, `CONVERTED_AMOUNT_NOT_VALID` (ADR-0055; BAR-114 plan R2 to R7).
- A person holds at most 50 active accounts, makes at most 200, the archived ones included, and keeps at most 100,000 transactions, `TRANSACTION_LIMIT_REACHED` past them, and as many transfers, `TRANSFER_LIMIT_REACHED`, limits that records at once may pass by a few (BAR-44 plan).
- `barras.transactions`, `barras.transfers` and `barras.repetitions` have no key to `barras.users`: each cascades through the accounts, whose key holds the person already. The key to each parent has an index led by the parent's id, which `int_cascade` asks of every key into a person's rows (BAR-44 plan).
- A person holds at most 50 active investments and makes at most 200, the archived ones included, `INVESTMENT_LIMIT_REACHED` past either: each keeps up to 5,000 movements, so their number bounds the time the deletion of the person takes (BAR-117).

## A record is made once

- The app makes the `id` of an account, an investment, a transaction, a transfer or a movement, a UUID version 7, and sends it on every try. The first try answers 201; a repeat of the same content answers 200 with the record as it is now, and moves nothing. The same id with other content, or another person's, is `RECORD_ID_TAKEN`; that of a deleted record of the person's, `RECORD_DELETED` (ADR-0056; BAR-43 spec §3.16).
- `claims::claiming`, of the postgres adapter's `src/claims.rs`, is the first write of a step that makes one, right after the person's hold and before any limit or lock of a row, and `claims::deleting` that of a deletion: the order is the person, the claim, a create's advisory lock, the record's row, the accounts by id, the category. An edit takes no claim (BAR-116 plan R2, R7).
- Whatever a use case judges before the store, a date, the id's age, a link, goes in `Attempt::judged`, never in an early return: a repeat must not be refused by it (BAR-116 plan R8).
- A person with 100,000 records deleted in the last 91 days, whose claims still guard their ids, makes no other transaction, transfer or movement: `barras_kernel::claim::DELETED_LIMIT`, under each kind's limit code, counted apart from the live ones. It is what bounds the claims, so a new kind of record that a person deletes checks it too. A deletion is never refused by it, and `clear_spent` takes 1,000 at a time (ADR-0056).
- The kernel's `claim::Content` is the text of what was sent, before anything cuts it to the clock, and a test pins that of each kind. A new field of a body is an `optional` line, absent when it was not sent, so that the repeats of older apps keep their digest. It is personal data: never logged, never in an error (BAR-116 plan R4).

## Repetitions

- A repetition is an income or an expense that records itself on its day of each month, a row of `barras.repetitions`. `next_on` is the only memory of what was recorded: the step that adds the transaction moves it on, under the row's lock. Never ask whether a transaction exists: its person may have deleted it, and it must not come back (ADR-0059; BAR-115 plan R2).
- A write of one locks the person, the repetition's row, the accounts by id, then the category. A record by hand that starts one locks no row of a repetition: it takes the person's advisory lock, `Namespace::Repetitions`, last, after its accounts and its category, and counts them under it (BAR-115 plan R3, R4).
- That its account is archived is read from the account, never stored, so an archive locks no repetition. The `state` is then `account_archived`, `nextOn` is `null` and nothing is recorded, until a change gives it an active account (BAR-43 spec §3.17).
- Only `POST /transactions` starts one, with `repeatsMonthly`. The edit of a transaction and the confirmation of a draft, whose body is `DraftConfirmation`, refuse the field. `PUT /repetitions/{id}` takes no kind, since it never changes (BAR-43 spec §3.14, §3.17).
- A change that keeps the day and an account still active keeps `next_on`, and with it the months owed; any other goes to the first of the new days from today on, never before the month of `next_on` (BAR-115 plan R1).
- A person has at most 50, those of archived accounts included, `REPETITION_LIMIT_REACHED` past them, and then the transaction is not recorded either. A stopped one is deleted, so there is no limit on how many they ever make (BAR-43 spec §3.17).
- The server makes the id of a repetition and of each transaction it records, and neither takes a claim. The deletion of such a transaction leaves a deleted claim, as any does (BAR-115 plan R7).

## Drafts

- A draft is what Barras read and its person has not confirmed: a row of `barras.transaction_drafts` that no balance, month, budget or Home reads. Only a `ready` one holds what was read, and a CHECK keeps the closed ones empty but for the fingerprint. What was read is personal data, the merchant above all: `ReadParts` and `Merchant` have a `Debug` that shows none of it, and no log, error or panic carries it (BAR-43 spec §3.9; BAR-49 plan R4).
- One source is one draft: `DraftStore::keep` finds it by its fingerprint, an HMAC under `API_DRAFT_KEY`, and `draft::decide` says what to do. The same source is read again on its row once nothing of it is left, and is `RECEIPT_ALREADY_RECORDED` while the transaction it became is there. A person has at most 100 `ready` drafts and 100,000 rows, `DRAFT_LIMIT_REACHED`, which only a source never read before meets (BAR-49 plan R3, R5).
- A confirmation claims the transaction's id, then locks the draft, then records as `POST /transactions` does, in the order the person, the claim, the draft, the accounts by id, the category. Its `Content` names the draft. The deletion of a transaction locks the draft it came from last, so no step may hold a draft that names a transaction and then lock an account (BAR-49 plan R2).
- `POST /receipts` counts the person's receipts, 60 an hour in the scope `receipt_user`, then reads the lines with `receipt::read_receipt`, a pure function of the domain, then keeps the draft through `KeepReading`, which any other source reuses. A body that breaks a rule is refused before it is counted (BAR-43 spec §3.10; BAR-49 plan R5, R8).
- A line of a receipt may hold anything of a person, and a panic's message is logged: the rules in `domain/receipt/` never index or cut a text by its bytes, their arithmetic is checked, and `ReceiptLine`, `LineText` and `Token` have no `Debug`. What they cannot tell is `None`, never a guess: two amounts said as firmly are no total, nor is one about as near to another row. Only a NIT makes a receipt Colombian, and a currency other than pesos counts only beside the total that was read. A row may hold thousands of dates, times or amounts: no rule multiplies one count by another. Rows are made on the receipt straightened (`straight.rs`), in whole numbers: only its lines' corners say how the photo is tilted or turned. A new rule comes with an invented receipt in their tests, never a real one (BAR-49 plan R1, R8).
- `possibleDuplicate` is found on each reading, in the statement that reads the page, and never stored; it looks among the 1,000 newest transactions of the draft's 6 days, and no more (BAR-49 plan R6).
- What goals needs of capital goes through three use cases, which name no goal: `GetPlaces`, some of the person's accounts and investments with what each holds, an investment valued as `ListInvestments` values it, with one query of each store and a price asked for only when one follows an instrument; `GetPlaceCurrencies`, their currencies alone, without a price; and `ConvertSums`, on `DayRates`, so that no second conversion rounds apart from Home. The first two read the primary, since goals reads them right after a write (BAR-50 spec §3.8; BAR-51 plan R5, R6).

## Jobs

They run under the runner of `jobs.md`.

- The capital snapshots' job, of `apps/ingest/src/snapshots.rs`: `capital_snapshots`, daily at 00:05, writes what each person holds, by class and currency, as the capital of the Bogotá day before the run's, whatever the hour it runs at. An investment that follows an instrument counts at what the instrument closed that day at, the close of its last 1-minute bar of the 7 days that end with it, and at its stored value without one; the closes are read once, before the first batch, through `apps/ingest/src/day_closes.rs`, and when they cannot be read the run fails with nothing written. A person's day is written once, and a day missed is never rebuilt. A person whose sum in a class and a currency reaches 10^18 or -10^18, which no amount holds, is left out whole that day: the run succeeds and logs how many at `warn`, never who. It reads its people `FOR KEY SHARE`, the lock a snapshot's foreign key takes, only earlier, so that no purge deletes a person between the read and the write: it passes over a person whom a purge holds, with `SKIP LOCKED`, so that a long deletion never fails the day of the others (BAR-118 plan R1), and a purge that comes second passes over the person to its next run (ADR-0043, ADR-0049; BAR-25 plan R1, R2, S4; BAR-97 spec §3.11; BAR-112 plan R5).
- The drafts' job, of `apps/ingest/src/drafts.rs`: `expire_drafts`, daily at 04:00, closes the `ready` drafts read over 30 days before and erases what they hold, 1,000 a statement, and logs a count alone. It passes over a draft another step holds. Its role reads a draft's id, state and time and writes only what it erases, which `int_roles` checks: a statement of the job that names another column fails in staging (BAR-49 plan R7).
- The repetitions' job, of `apps/ingest/src/repetitions.rs`: `record_repetitions`, every hour, records each repetition whose day has come where its person is, from 01:00 there: in Bogotá and west of it the snapshot of the day before is written by then, and east of it the money and the snapshot fall on the same day of Bogotá. Each step records one month, dated at the start of its day, so one that is three months late takes three, the oldest first. One that meets `TRANSACTION_LIMIT_REACHED` or `BALANCE_OUT_OF_RANGE` is passed over and stays due, and after the first of the two so are that person's others, without a step each. One whose person a purge holds is not due until a later run, so that a long deletion holds no one back (BAR-118 plan R2). A step that fails otherwise holds no one back: the run goes on and ends with the first error, or at once after five in a row or when `due` fails. The log holds two counts, `recorded` and `passed_over`, never who. Its role may add a transaction and read only what counts a person's, and change only the columns of an account that `store_account` writes and the `next_on` and `updated_at` of a repetition, so `record_repeated` locks no category, clears no claim and reads back the id alone: a statement of the step that names another column fails in staging, and `int_roles` runs the job as that role (BAR-115 plan R5 to R10).
