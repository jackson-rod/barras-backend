# Barras schema

The initial schema, in the Postgres schema `barras`. It is a starting point, built from the owner's table list. Each module's spec refines its tables.

## Conventions

- Ids are UUID v7.
- Timestamps are `timestamptz` in UTC.
- Fiat amounts are `numeric(20,2)` and quantities are `numeric(38,18)`, always with a currency.
- Every table lives in the schema `barras`, which the first migration creates, and SQL names it on every table it touches (`barras.users`). sqlx keeps its history table, `_sqlx_migrations`, in `public` ([ADR-0030](../adr/0030-database-foundation.md)).

## identity

The [BAR-14 spec](../specs/BAR-14-sign-up-and-sign-in.md) §3.13 settles these tables; each ticket's migration gives the columns' types. The email codes, the nonces and the passkey ceremonies live in Valkey, not here. Locally, a seed adds the demo user `demo@barras.test`, a trader who accepted `draft-1`, with a name, a phone number, settings and a completed onboarding (BAR-19).

A person's rows go with their user: every foreign key into `users`, walked to the end, is `ON DELETE CASCADE`, but `refresh_tokens.replaced_by` (below), so the job that deletes an account deletes one row of `users` and the cascade the rest. Of identity's tables, `user_identities`, `sessions`, `user_consents` and `passkeys` to `users`, and `refresh_tokens` to `sessions`, cascade since BAR-112; `int_cascade` fails on a foreign key into that path that does not cascade, or that no index without a predicate serves ([BAR-97 spec](../specs/BAR-97-menu-and-profile.md) §3.21; BAR-112 plan S14).

### roles

The roles a user can hold, by name; the row `trader`, which every user holds (BAR-15).

### users

The people who sign up: the id, the email in its canonical form (unique), the role and the time of sign-up (BAR-15); the name the app greets them by, of 1 to 50 characters with no control character, line separator or bidirectional control, empty until onboarding's first step, and their phone number if they give it, in the shape of E.164, neither unique nor verified, and never a way to sign in (BAR-19; [BAR-96 spec](../specs/BAR-96-onboarding-and-financial-profile.md) §3.4).

### user_identities

How a user signs in with Apple, Google or an email code: the provider, the provider's subject, the user, the email the provider gave and the time; unique by provider and subject. Never a password (ADR-0038) (BAR-15, BAR-16). An index on `user_id`, of every row, serves the cascade (BAR-112 plan S14).

### sessions

One per device that signed in: the user, its start, its last use, and when and why it was revoked. It ends after 30 days without use, or 90 days after it started (BAR-15). The reason a session was revoked is `sign_out`; `reuse`, a replaced refresh token presented again; `closed`, by its person from a live session; or `account_deletion`, which the deletion of BAR-112 writes; null while it is not revoked ([BAR-97 spec](../specs/BAR-97-menu-and-profile.md) §3.6, §3.21). The phone's model, when the app gives it (BAR-97 spec §3.21), is kept as the sign-in gave it, and a refresh leaves it. A CHECK holds the whole rule of `DeviceName`, so that a write that skips the domain cannot store a name that would fail every read of its person's list: 1 to 64 characters, no control character, line or paragraph separator or bidirectional control, and no white space at either end (BAR-28 plan S12).

### refresh_tokens

The SHA-256 of each refresh token, never the token: its session, its time, and when and by which token it was replaced (BAR-15). It goes with its session. Its foreign key `replaced_by`, to the token that replaced it, stays `NO ACTION`: a chain's tokens go with their session together, and that key's check runs at the statement's end, once the whole chain is gone. An index on `replaced_by`, of every row, serves the check (BAR-112 plan S14).

### consent_versions

Each published version of the data processing consent: its kind, its name, its text, the text's SHA-256 and its publication time. A migration publishes each one (BAR-15).

### user_consents

Each acceptance: the user, the version, which names its kind, and the time; a user accepts a version once (BAR-15).

### permissions

The permission catalog: each permission's name, its stable code (`Permission::code`), such as `account:read`, the key. A migration writes the kernel's catalog as SQL literals, never a seed (ADR-0030); `int_permissions` keeps the table equal to the code, and no request reads it (BAR-17).

### role_permissions

The permissions each role grants, as `Role::permissions` names them: the role and the permission, each the name of a row of its table, unique together. Written and checked the same way (BAR-17).

### passkeys

Each passkey: the id; its user, who is also its user handle; the credential id, from 1 to 1023 bytes, unique, by which a sign-in finds it; the record the passkey library keeps of it, its public key and its counter among them, as a JSON object in `jsonb`; the time of its registration, and of its latest sign-in, null until the first. A user holds at most 5. Never a biometric (ADR-0038) (BAR-95). The phone's model, when the app gives it ([BAR-97 spec](../specs/BAR-97-menu-and-profile.md) §3.21), never edited, and held to the same CHECK as a session's (BAR-28 plan S12).

### account_deletions

Each deletion of an account that a person asked for: pending until `barras-ingest`'s job `purge_accounts` deletes the account, then completed. Cancelling deletes the pending row; a completed one stays, the proof that the account was deleted ([BAR-97 spec](../specs/BAR-97-menu-and-profile.md) §3.11, §3.21; BAR-112 plan R3).

| Column | Type | Notes |
| --- | --- | --- |
| `id` | `uuid` | UUID v7, primary key |
| `user_id` | `uuid` | the person's id, with no foreign key: the row outlives the user it names |
| `address_digest` | `bytea` | the HMAC-SHA256 of the address under `API_RETENTION_KEY`, 32 bytes, which a CHECK holds; it finds an address's deletions once the address is gone (BAR-112 plan S9) |
| `requested_at` | `timestamptz` | the time of the newest request: a second one replaces the first, and the 7 days after which a deletion goes unwarned count from it (BAR-112 plan R1) |
| `due_at` | `timestamptz` | when the account may go: the time asked for, or 24 hours after the warning left when that is later |
| `warned_at` | `timestamptz`, null | when the job's warning left, the mail server having taken it; null until then. A later request keeps it only when it is not due earlier |
| `completed_at` | `timestamptz`, null | when the job deleted the account; null while the deletion is pending |

Every column but `warned_at` and `completed_at` is `NOT NULL`. Four indexes:

- `account_deletions_pending_user_id_idx`, unique on `user_id` where `completed_at` is null: one pending deletion a person, while a user id may be in any number of completed ones.
- `account_deletions_unwarned_idx` on `(requested_at, user_id)` where neither `completed_at` nor `warned_at` is set, and `account_deletions_due_idx` on `(due_at, user_id)` where `completed_at` is null: the job's pages, in keyset order, partial so that the completed rows, which only grow, never weigh on them.
- `account_deletions_address_digest_idx` on `address_digest`, not unique, by which `barras-api retained-consents` finds an address's deletions: one address may have been deleted more than once (BAR-112 plan R3, R8).

### retained_consents

The versions of the consent that a deleted account accepted, kept apart from `user_consents`, which goes with the user: the proof of consent. BAR-60 sets for how long ([BAR-97 spec](../specs/BAR-97-menu-and-profile.md) §3.12, §3.21).

| Column | Type | Notes |
| --- | --- | --- |
| `user_id` | `uuid` | the deleted person's id, with no foreign key; the completed deletion of this id holds the address's digest |
| `consent_version_id` | `uuid` | the version accepted, a foreign key to `consent_versions`, whose rows are never deleted |
| `accepted_at` | `timestamptz` | when it was accepted |

Every column is `NOT NULL`; the primary key is `(user_id, consent_version_id)`, as `user_consents`' is.

## settings

The [BAR-96 spec](../specs/BAR-96-onboarding-and-financial-profile.md) §3.15 settles these tables, but `notification_preferences` and `device_tokens`, which the [BAR-97 spec](../specs/BAR-97-menu-and-profile.md) §3.21 settles with Home's period in `user_settings`; BAR-19's migrations give the columns' types. Each list of fixed codes is a CHECK on its column ([ADR-0042](../adr/0042-fixed-codes-for-the-lists-a-person-picks-from.md), Proposed). Each row of a user goes with the user (`ON DELETE CASCADE`).

### user_settings

One row per user, made by their first write: the display currency, empty until they choose, which the currency list holds; the language, `es`, `en`, or empty to follow the phone; onboarding's progress, the highest step saved from 0 to 7, and the time it was completed, never before step 1, the name; the first-visit tours seen, as codes in the order first seen, each once; the times it was made and changed. Home's period, `one_day`, `seven_days` or `thirty_days`, empty until they choose, which reads as `one_day` ([BAR-97 spec](../specs/BAR-97-menu-and-profile.md) §3.13, §3.21). The time zone, by its IANA name, 1 to 64 characters of `A-Z a-z 0-9 _ + - /`, empty until the app sends the phone's, which reads as `America/Bogota`; the save asks `pg_timezone_names` whether the name exists ([BAR-43 spec](../specs/BAR-43-capital.md) §3.5).

### financial_profiles

One row per user, made by their first save of a step from 2 to 7: what they declared in onboarding's steps 2 to 7, each empty until answered, and emptied again by an empty answer. The cryptos they hold, their interest in stocks and the institutions they use, as codes; their net and gross monthly income, with its currency; the kinds of their fixed expenses and their monthly total, with its currency; their budget plan and its split, three whole percentages; their goals, as codes in their order; the times it was made and changed. No risk (BAR-96 spec §3.10). Each CHECK holds the whole rule of the domain type it stores, so that every row the table takes reads: a list of codes holds each code once, as a list of one dimension from index 1, with no empty element, and the goals hold 1 to 4; the income is its currency and a net above zero, with a gross, when given, at least the net; the fixed expenses are their kinds, which may be none, their currency and a total above zero; the plan comes with its split, each share a multiple of 5 from 0 to 60, the three summing 100, whatever the plan, since a fixed plan's split is kept as it stood when chosen, which a later change of the plan's does not rewrite; and both currencies are on the currency list (BAR-19).

### currencies

The currencies Barras offers: the ISO 4217 code, three upper-case letters, and the position in the list, from 1, unique. A migration writes COP, USD, EUR and VES, in that order, and `int_settings` keeps the table equal to the kernel's `CURRENCIES`, the list in code (BAR-19; BAR-96 spec §3.8).

### notification_preferences

Each switch a person moved: the user, the kind of notification, as a code, and whether it is on. A kind with no row follows its default in code ([BAR-97 spec](../specs/BAR-97-menu-and-profile.md) §3.21).

### device_tokens

The push token of each session, at most one: the session, which takes it along when it is deleted; the user; the token, unique, so that a phone signed in again moves it; and when it last changed ([BAR-97 spec](../specs/BAR-97-menu-and-profile.md) §3.21).

### push_tickets

The notifications Expo's service took and whose receipt is still to be read, forgotten from 24 hours after the send on, by `read_push_receipts` every 15 minutes or, where Expo is not configured, by `prune_device_tokens` each day ([ADR-0044](../adr/0044-push-notifications-through-expo.md); [BAR-57 plan](../plans/BAR-57-lists-and-alerts.md) R11): Expo's id, of 1 to 100 characters by a CHECK; the session it went to, which takes it along when it is deleted, and never the token; and a time just before the send, by which a token kept since is told from the one it went to. An index on the session serves the cascade, and one on the time and the id the job, which reads the oldest first. `barras_ingest` alone reads, adds and deletes, and may change `sent_at`, which nothing does, since locking a row asks for it; `barras_api` has no right on the table.

## billing

The [BAR-53 spec](../specs/BAR-53-pro.md) §3.18 settles these tables, and the [BAR-54 plan](../plans/BAR-54-pro-subscription.md) their columns. The plans, Lite and Pro, have no table: they live in code ([ADR-0060](../adr/0060-pro-follows-the-account-whatever-sold-it.md)).

### billing_customers

The random id by which RevenueCat knows a person, a UUID version 4 made for that alone and unique, which is treated as a credential: the person, one row each; the id; when it was made; when the last reading kept started, null while nobody has read them; and when the hourly job reads them again, null when nothing asks for it, which a partial index serves.

### subscriptions

What the last reading said of each subscription of a person, as RevenueCat said it: the customer, whose row takes them along when it is deleted; RevenueCat's id of the subscription, unique within the person; whether it gives access; its end, null for one paused with no date to go on or without an end, which whether it gives access tells apart; whether it renews; its state, its store and its environment, as codes; and the link to manage it. A reading replaces them all. The code decides the plan on each read.

### subscription_events

The notices of RevenueCat handled, so that one repeated is known: its id, its type and when it was handled. Never its body, nor whom it named. A job deletes those older than 90 days.

### billing_removals

The random ids still to delete at RevenueCat, of people who deleted their account: the id alone, which the purge leaves in the transaction that deletes the person. It has no reference to a person on purpose, and no time either, since the time of an account's deletion is kept and would say whose the id was. A job deletes the row once RevenueCat no longer knows the customer.

## capital

The [BAR-22 spec](../specs/BAR-22-home.md) §3.20 settles these tables, but `categories`, `transactions`, `repetitions` and `transfers`, which the [BAR-43 spec](../specs/BAR-43-capital.md) §3.15 settles, `record_claims`, which ADR-0056 does, and `transaction_drafts`, which the BAR-43 spec does too. Each list of fixed codes is a CHECK on its column ([ADR-0042](../adr/0042-fixed-codes-for-the-lists-a-person-picks-from.md)); every amount is in its own currency ([ADR-0043](../adr/0043-valuation-conversion-and-rounding-of-money.md)). No table holds banks, exchanges or classes: their codes are the kernel's and capital's. Every row goes with its user.

### accounts

Where a person holds money: its name, its kind (`bank`, `exchange`, `broker`, `cash` or `credit_card`), its institution, empty for `cash` alone, its currency, fixed, its balance and its opening balance, each between -10^18 and 10^18, neither included. The balance is the opening balance plus the account's income, the transfers that reached it and what sales and withdrawals brought it, less its expenses, the transfers that left it and what buys and deposits took from it; it is written with each of them, so it may be below 0; the person may also correct it by hand, to 0 or more, or to either sign on a `credit_card`, which moves the opening balance by the difference. The opening balance is empty until the first of them: until then the balance is it ([ADR-0055](../adr/0055-a-balance-follows-every-move-of-money.md)). `id` and `user_id` are unique together, for the keys of `transactions`, `repetitions`, `transfers` and `investment_movements`. Archived when its balance is 0, and then read by no route. An index on `user_id`, of every row, the archived ones included, serves the cascade that deletes a person (BAR-112 plan S14).

### categories

The categories a person made, beside those everyone has, which are codes of the kernel and of capital with no table: the kind, `income` or `expense`, fixed; the name, of 1 to 64 characters; when it was archived, empty while it is active; and the times it was made and changed. Never deleted, since its transactions keep it. `categories_active_name_key`, unique on the person, the kind and the lower-case name while active, lets an archived one free its name. `id` and `user_id` are unique together, for the keys of `transactions` and `repetitions`. An index on `(user_id, created_at, id)` serves the list and the cascade that deletes a person.

### transactions

A person's income and expenses: the person, the account, the kind, `income` or `expense`, an amount over 0 in the currency of its account, a category, `category_code` or `category_id`, exactly one, when it happened, a note of 1 to 200 characters, if any, `repeated`, whether a repetition recorded it, false for one made by hand, and the times it was made and changed. A CHECK holds a code to the catalog of its kind; that an own category is of the kind too is the repository's to hold. The keys to the account and to the own category carry the person, so no row is in another person's, and both cascade. There is no key to `users`: a person's transactions go with their accounts, whose key holds the person. An index on `(user_id, occurred_at DESC, id DESC)` serves the list, the month, Home and the count that holds a person to 100,000; one on `(account_id, user_id)`, and one on `(category_id, user_id)` of the rows in an own category, serve the two cascades ([BAR-44 plan](../plans/BAR-44-income-and-expenses.md) R10 to R12).

### repetitions

What a person asked to repeat every month: the person, the account, the kind, an amount over 0, a category and a note, by the rules of `transactions`; `day`, from 1 to 31, as the person chose it; `next_on`, the day it records next in the person's time zone; and the times it was made and changed. `next_on` is a date, and the only memory of what it recorded: the step that records a month moves it on. A stopped one is deleted. That its account is archived is read from the account, never stored. The keys to the account and to the own category carry the person and cascade, and there is no key to `users`, as for `transactions`. An index on `next_on` serves the hourly job; one on `(user_id, created_at, id)`, the list and the count that holds a person to 50; one on `(account_id, user_id)`, and one on `(category_id, user_id)` of the rows in an own category, the two cascades ([ADR-0059](../adr/0059-what-a-person-asked-to-repeat-records-itself.md); [BAR-115 plan](../plans/BAR-115-repeat-monthly.md) R1 to R5).

### transfers

The money a person moved between two of their accounts, neither income nor expense: the person, the account it left and the one it reached, which a CHECK keeps apart, what was sent and what was received, each over 0 in the currency of its account, when it happened, a note as a transaction's, if any, and the time it was recorded. Never edited; one recorded by mistake is deleted. Both keys to the accounts carry the person and cascade, and there is no key to `users`, as for `transactions`. An index on `(user_id, occurred_at DESC, id DESC)` serves the list, Home and the count that holds a person to 100,000; one on `(from_account_id, user_id)` and one on `(to_account_id, user_id)` serve the cascade ([BAR-114 plan](../plans/BAR-114-transfers-and-cards.md) R2 to R4, R11).

### record_claims

The ids the app gave the records it made, so that a request sent again makes no other: the id, the person, the kind of the record, `transaction`, `transfer`, `movement`, `account`, `investment`, `goal`, `contribution`, `watchlist` or `price_alert`, and either the SHA-256 of what was sent or when the record was deleted, exactly one by a CHECK. The key on the id puts two tries at once in order. It has a key to `users` alone, and none to its record: a record made before the table, or by a seed, has no claim, and the claim of a deleted one stays for 91 days at least, by when its id is too old to be sent again, and goes at a later deletion, or a later record of a transaction, a transfer or a movement, of the person, at most 1,000 at a time and the oldest first. At 100,000 claims of records deleted within the 91 days, the person records no other of those three. An index on `user_id` serves the cascade that deletes a person, and a partial one on `(user_id, deleted_at)`, of the deleted, their clearing and their count ([ADR-0056](../adr/0056-a-record-is-made-once-under-the-id-the-app-gives-it.md); [BAR-116 plan](../plans/BAR-116-record-once.md) R1, R7).

### investments

A person's investment: its name, its class (`crypto`, `stocks` or `bank`), its institution, its currency, fixed, and the three figures its movements give it, recomputed with each: the quantity, the last price, and the value, the quantity times the last price, rounded to the cent. It may be linked to an instrument of markets' catalog, with no foreign key; a linked one is worth its quantity at the instrument's quote in force when read, its stored value otherwise ([ADR-0049](../adr/0049-an-investment-valued-at-its-market-price.md)). The link is `instrument_id`, checked through capital's port when it is written, with a partial index on the rows that have one ([BAR-33 plan](../plans/BAR-33-instrument-catalog.md) R8, S6). Archived when its quantity is 0. An index on `user_id`, of every row, the archived ones included, serves the cascade that deletes a person (BAR-112 plan S14).

### investment_movements

The dated events of an investment: a buy, a sale, a price update, a dividend, a deposit, a withdrawal or interest, each with the quantity, the unit price or the amount its kind carries, which a CHECK holds. Its person is its investment's, which its key holds. A buy, a sale, a deposit or a withdrawal may name an account of the person, `account_id`, with `account_amount`, what it took from it or brought to it in the currency of the account: both or neither, by a CHECK. The key to the account carries the person and cascades, with a partial index on the rows that have one ([BAR-114 plan](../plans/BAR-114-transfers-and-cards.md) R5 to R7). Never edited; one recorded by mistake is deleted. A partial index, `investment_movements_priced_idx`, finds the price an investment had at the end of a past day among the movements that carry a unit price alone.

### capital_snapshots

A person's capital at the end of a Bogotá day: one row per class and currency they held, with the sum in that currency, written the next night by the job `capital_snapshots`. The balances of the accounts count in `bank`, a linked investment counts at its instrument's close of that day, its stored value without one ([ADR-0049](../adr/0049-an-investment-valued-at-its-market-price.md)), what is archived counts nowhere, and a class held and worth nothing has a row of 0. A person's day is written once and never changed; one with a sum of 10^18 or more, or of -10^18 or less, has no row that day. A sum is below 0 when the accounts owe more than the class holds. Kept; a missed day is never rebuilt.

### transaction_drafts

What Barras read and the person has not confirmed, of three sources, `receipt`, `statement` and `wallet`; it counts in no balance, month or budget. A row holds the person, the source, the state, the fingerprint of what it came from, 32 bytes, unique by person, and, only while it is `ready`, what was read, each part empty when it could not be told: the account the person picked, the kind, an amount over 0, its currency, a code of three letters that need not be one an account may have, when it happened, the merchant, of 1 to 64 characters, and a category, by code or by id, with its kind. An `unreadable` one holds nothing. `confirmed`, `discarded` and `expired` are closed, with the time in `closed_at`, and a CHECK holds that nothing of what was read stays in them. `transaction_id` is what a confirmed one became: its key turns null when that transaction is deleted, which lets the same source be read again on the row, so it does not cascade. `created_at` is when the source was last read, from which its 30 days run. It goes with its person. The keys to the account and to the own category carry the person. Partial indexes serve the page of the ready ones, by person and time, and the job that erases the old ones, by time; three more, on the account, the category and the transaction of the rows that have one, serve what the deletion of each does here ([BAR-49 plan](../plans/BAR-49-receipts-and-drafts.md)).

## budgets

### budgets

A person's limits on what they spend: the person, a category of expenses, `category_code` or `category_id`, or neither for all expenses together, the period, `month` or `week`, the limit, `amount`, over 0, its currency, and the times it was made and changed. What was spent is never stored: it is computed from `transactions` on every read. A unique index on `(user_id, period, category_code, category_id)`, `NULLS NOT DISTINCT`, holds one per category and period, the total's included, and serves the list and the cascade from the person. The key to the own category carries the person, so no budget is on another person's; it cascades, served by an index on `(category_id, user_id)` ([BAR-45 plan](../plans/BAR-45-budgets.md) R5 to R7).

## goals

### goals

A person's savings goals: the name, 1 to 60 characters by the rule of an account's, the target, over 0, the currency, fixed, the date, `due_on`, if any, when it was achieved and whether by hand, when it was closed, and the times it was made and changed. It is closed when `closed_at` is set, achieved when only `achieved_at` is, and active otherwise; nothing says what is saved, which is added up from the contributions. A CHECK keeps one marked by hand achieved. An index on `(user_id, created_at DESC, id DESC)` serves the lists and the cascade that deletes a person, and `(id, user_id)` is unique for the key of the contributions ([BAR-50 spec](../specs/BAR-50-goals.md) §3.10; [ADR-0058](../adr/0058-money-for-a-goal-is-set-aside-never-moved.md)).

### goal_contributions

What a person set aside for a goal or took back from it, `add` or `take_back`: the person, the goal, an amount over 0 in the goal's currency, the account or the investment that holds the money, exactly one by a CHECK, what it is in that place's currency when it is another, the `move_id` that the two halves of a move share, when it happened and when it was recorded. Never edited; one recorded by mistake is deleted. The keys to the goal, the account and the investment carry the person, so no row is in another person's, and all three cascade; there is no key to `users`, as for `transactions`. An index on `(goal_id, occurred_at DESC, id DESC)` serves the list, the sums and the cascade of a goal; a partial one on `account_id` and one on `investment_id` serve what is set aside in a place and their cascades; and a partial unique one on `(move_id, kind)` keeps a move at one half of each kind and finds the other one ([BAR-50 spec](../specs/BAR-50-goals.md) §3.3, §3.10; [BAR-51 plan](../plans/BAR-51-goals.md) R3).

## markets

The [BAR-32 spec](../specs/BAR-32-markets-news-and-indicators.md) §3.21 settles these tables, but `watchlists`, `watchlist_items` and `price_alerts`, which the [BAR-53 spec](../specs/BAR-53-pro.md) §3.10 and §3.11 and the [BAR-57 plan](../plans/BAR-57-lists-and-alerts.md) do. Their rows are reference or ingested data, of no person, but `favorites` and those three. Prices, volumes and percents are `numeric(38,18)`, never a float; no table has a foreign key to another module's ([ADR-0003](../adr/0003-hexagonal-layers-enforced-by-crates.md)).

### instruments

The curated catalog: each instrument's symbol, unique, such as `BTC-USD`; its name; its class, `crypto` or `stocks`, which a CHECK holds; its currency, one the currency list holds; its source and its symbol there, unique together; the onboarding code that names it, when one does; and the times it was listed and delisted. A crypto has its source from the day it is listed; a stock has none until a licence is bought, as CHECKs hold. Only migrations write its rows, each with a literal id and listing time: the 40 cryptos of Bitstamp and the 22 shares of the COLCAP of the [BAR-33 plan](../plans/BAR-33-instrument-catalog.md) S7 and S8. An instrument is never deleted, only delisted, so every link to it stays valid.

### instrument_aliases

The words that tag a headline with an instrument, such as `bitcoin` for `BTC-USD`, curated with the catalog and matched as whole words. Keyed by instrument and alias, with an index on the alias.

### market_bars

Price bars: an instrument's open, high, low, close and volume over an interval, `1m`, `1h` or `1d`, which a CHECK holds, from its start; a `1d` bar starts at Bogotá's midnight. Keyed by instrument, interval and start, which the upserts of the feed and of the job `market_bars` are keyed by. Not partitioned: `prune_market_bars` deletes the 1-minute bars after 30 days and the hourly ones after two years; the daily ones are kept, from the source's first day, and the chart makes its weeks of them on reading ([BAR-56 plan](../plans/BAR-56-full-history.md) R2, R4). CHECKs hold the open and the close between the low and the high, and the volume at 0 or more. Only `barras-ingest` writes it.

### quotes_latest

The latest quote of each instrument: its price, its change, high and low over 24 hours, its volumes in the base and in the currency, and the time the source gave it, written by the feed every 5 seconds for the instruments that changed; a write older than the quote kept changes nothing. A CHECK holds the price above 0. One row per instrument, its key. Only `barras-ingest` writes it.

### trends

The last ranking of the instruments by what is happening to them, the same for everyone: one row per instrument ranked, its key, with its score, from 0 to 100; its rank, from 1, unique; its reasons, a list of the codes `PRICE_UP`, `PRICE_DOWN`, `VOLUME_SURGE` and `IN_THE_NEWS`, which a CHECK holds, empty when nothing notable happened; and the time of the run, the same in every row. Each run of `trend_scores` deletes the ranking and inserts its own in one transaction, since an update that swaps two ranks would break the unique one ([BAR-38 plan](../plans/BAR-38-trends.md) R5). One 24 hours old or older is served as none (R12). Only `barras-ingest` writes it.

### trend_history

The score and the rank of each instrument in the ranking of each hour, for Pro's trend history, read by its key ([BAR-56 plan](../plans/BAR-56-full-history.md) R7). The first run of an hour that ends well writes it ([BAR-38 plan](../plans/BAR-38-trends.md) R6). Keyed by instrument and hour, the start of the hour, which a CHECK holds. `prune_market_bars` deletes the hours after 400 days. Only `barras-ingest` writes it.

### favorites

The instruments a person starred, at most 50, with the time each was starred. Keyed by person and instrument, with an index on the person and that time, the newest first; its rows go with the person, by cascade. A delisted instrument stays until the person removes it. The limit is counted under a lock of the person's own, and `barras_ingest` has no right on the table.

### watchlists

The lists of instruments a person on Pro made, at most 10: the name, of 1 to 40 characters by a CHECK, and when it was made and last changed. An index on the person, the time made and the id serves their lists in that order, and the cascade that deletes them with the person. The limit is counted under a lock of the person's own, shared with the alerts, and `barras_ingest` has no right on the table. A list is made once under the id the app gives it, which `record_claims` keeps.

### watchlist_items

The instruments of each list, by the place they are shown in, from 1 to 50 by a CHECK. Keyed by list and place, and unique by list and instrument. Its rows go with the list, by cascade. A delisted instrument stays. `barras_ingest` has no right on the table.

### price_alerts

The prices a person on Pro asked to be told of, at most 50 waiting and 200 in all: the instrument, the price, over 0; the direction, `above` or `below`; the state, `waiting` or `fired`; when it was last turned on, before which no price fires it; and when it fired, which a CHECK holds to the fired ones. An index on the person, the time made and the id, the newest first, serves their list and the cascade that deletes them with the person; a partial one on the instrument and the time turned on, of the waiting alone, serves the job that fires them. The limits are counted under the lock of `watchlists`. `barras_ingest` reads the table and changes `state` and `fired_at` alone: its job `check_price_alerts` does, each minute, and it makes one wait again when Expo refused our credentials.

## news

The [BAR-32 spec](../specs/BAR-32-markets-news-and-indicators.md) §3.21 settles these tables. Barras keeps a headline, never an article's text ([ADR-0021](../adr/0021-news-headline-and-link.md)), and its one source needs no table; a second one adds it. Only `barras-ingest` writes these tables, and none of their rows is ever deleted ([BAR-37 plan](../plans/BAR-37-news.md), task 3).

### headlines

A headline: its source, which a CHECK holds to `el_espectador`; its title, of 1 to 300 characters; its link, unique, on El Espectador's host; its section, the first segment of the link's path, when it has one; the time it was published; and the time it was fetched. A link seen again changes nothing. An index on the time published and the id serves the newest first.

### headline_instruments

The instruments a headline is tagged with, by the aliases, written with the headline in one statement and never changed after, keyed by headline and instrument, with an index on the instrument and the headline. The instrument is markets', with no foreign key.

## indicators

### indicator_series

The series of official figures, each by its code, its key, with its unit, `percent`, which a CHECK holds, and the provider it is read from, `oecd`: `inflation` and `unemployment`, DANE's, read through the OECD ([BAR-32 spec](../specs/BAR-32-markets-news-and-indicators.md) §3.13, §3.21). Only the migrations write its rows.

### indicator_observations

The months of each series: the series' code, one `indicator_series` holds; the month, as its first day, which a CHECK holds; its value in `numeric(12,4)`, from -100 to 1,000 by a CHECK, rounded to 2 decimals; and the time it was fetched. Keyed by series and month, which the upsert of the job `indicators_oecd` is keyed by: a month published again takes its new value, since DANE revises ([BAR-39 plan](../plans/BAR-39-official-figures.md) R2b, R4). Only `barras-ingest` writes it.

### fx_rates

The pesos one unit of a currency other than COP is worth on a Bogotá day, with up to 6 decimals, and the source that gave it, one row per currency and day, written by the jobs `fx_trm` and `fx_pairs`. The rate in force on a day is the latest at or before it ([BAR-22 spec](../specs/BAR-22-home.md) §3.6, §3.20). Its columns: the currency, one the currency list holds, never COP; the day it is valid on; the pesos of one unit, above zero, in `numeric(20,6)`; the source, `datos_gov_co` or `open_er_api`; and the time it was fetched. The currency and the day are its key, which a job's upsert is keyed by and which also finds the rate in force, one step back from the day (BAR-21).

### bank_rates

What each bank reported to the Superintendencia Financiera that it paid for its savings and its CDTs ([BAR-32 spec](../specs/BAR-32-markets-news-and-indicators.md) §3.13, §3.21; [BAR-39 plan](../plans/BAR-39-official-figures.md) R5 to R7). Its columns: the institution, a code of the kernel's list, which no table holds; the product, `savings` or `cdt`; the shortest and the longest term, in days, 0 and none for savings, and no longest for the CDTs of more than 360 days; the rate, an effective annual percent in `numeric(8,4)`, over 0 and at most 100; and the day of the cut. CHECKs hold all but the institution and the day. Keyed by institution, product, cut and shortest term, which the upsert of the job `bank_rates` is keyed by. `prune_market_bars` deletes the cuts after 400 days. Only `barras-ingest` writes it.

## assistant

### assistant_conversations

Chatbot conversations. Columns are defined in this module's spec.

### assistant_messages

The messages of each conversation. Columns are defined in this module's spec.

## operations

### ingest_runs

A record of each ingestion job run: one row per try of a scheduled job's slot, and one per connection of a feed. `barras-ingest`'s runner writes it when the run starts and again when it ends. A daily job, `prune_ingest_runs`, deletes the runs that started more than 90 days ago ([ADR-0035](../adr/0035-the-ingest-foundation.md)).

| Column | Type | Notes |
| --- | --- | --- |
| `id` | `uuid` | UUID v7, primary key |
| `job` | `text` | the job's name: snake_case and stable, as its lock and its metrics name it |
| `attempt` | `smallint` | 1 for the first try of a slot; each retry is a row of its own |
| `slot` | `timestamptz` | the scheduled time this run serves; a feed's run serves the time it starts |
| `started_at` | `timestamptz` | |
| `finished_at` | `timestamptz`, null | null while it runs |
| `outcome` | `text` | `running`, `succeeded`, `failed` or `interrupted`, with a CHECK rather than an enum type, since a value of an enum type can never be dropped |
| `error_code` | `text`, null | the job's or the provider's stable code when it failed; never a message or a body |
| `instance` | `uuid` | the id each process takes at start, to tell instances apart |

Every column but `finished_at` and `error_code` is `NOT NULL`. The index `ingest_runs_job_started_at_idx` on `(job, started_at DESC)` serves the catch-up check, which reads a job's last success, and a job's history, newest first.

## Reference data and seeds

Seeds are local development data, such as the demo user: SQL files in `seeds/` that `just db-seed` and `just db-reset` apply to the local database alone, and that never reach production ([ADR-0030](../adr/0030-database-foundation.md)). They hold the demo user, with their settings, their accounts, their investments, a category of their own, their income and expenses of the month they run in and of the one before, two drafts that wait to be confirmed, and, for each of the 35 days before the one they run on, a rate of USD, EUR and VES and the demo user's capital snapshot. They hold 12 invented headlines too, dated back from the run, some tagged with instruments; and, for 12 of the listed cryptos, an invented quote, the last 24 closed hourly bars and the trends they give, shown for a day after the run ([BAR-38 plan](../plans/BAR-38-trends.md) R12), written only while no quote, bar or trend is kept.

Reference data that every environment needs never goes in a seed: it comes in a migration or from its module's code. That is the role `trader` and the permission catalog; the plans; the currency list; the institutions a person picks from, in the kernel's code alone; and the catalog of instruments with their aliases, Bitstamp's cryptos and the COLCAP's shares ([ADR-0051](../adr/0051-bitstamp-for-crypto.md)).
