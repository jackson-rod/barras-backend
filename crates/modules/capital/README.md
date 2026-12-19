# capital

The module `barras-capital`: what a person holds (BAR-22 spec §3.4; BAR-23 plan). Today, their
accounts: a bank, an exchange, a broker or cash, each with a name, an institution unless it is
cash, a currency and a balance the person keeps by hand. An account is archived, never deleted,
once its balance is 0.

## Routes

The HTTP adapter serves them, as the BAR-22 spec §3.18 lists them, with `INSTITUTION_NOT_ALLOWED`
on the update (BAR-23 plan R1); `openapi.json` holds their bodies and answers. Each handler calls one use case, with the user of the accepted token. Every route is
signed in: it names a permission of the kernel's catalog, `capital:read` to read and
`capital:write` to write, and sits behind the bearer guard, which answers 401 `UNAUTHENTICATED` or
`TOKEN_EXPIRED` unless the token is accepted, then 403 `PERMISSION_DENIED` unless the token's role
grants the permission. No route here needs a plan feature.

| Route | Access | Use case | Error codes |
| --- | --- | --- | --- |
| `GET /api/v1/accounts` | `capital:read` | `ListAccounts` | `CAPITAL_UNAVAILABLE`, `PERMISSION_DENIED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED` |
| `POST /api/v1/accounts` | `capital:write` | `CreateAccount` | `ACCOUNT_LIMIT_REACHED`, `CAPITAL_UNAVAILABLE`, `PERMISSION_DENIED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED`, `VALIDATION_FAILED` |
| `PUT /api/v1/accounts/{id}` | `capital:write` | `UpdateAccount` | `ACCOUNT_NOT_FOUND`, `CAPITAL_UNAVAILABLE`, `INSTITUTION_NOT_ALLOWED`, `PERMISSION_DENIED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED`, `VALIDATION_FAILED` |
| `POST /api/v1/accounts/{id}/archive` | `capital:write` | `ArchiveAccount` | `ACCOUNT_NOT_EMPTY`, `ACCOUNT_NOT_FOUND`, `CAPITAL_UNAVAILABLE`, `PERMISSION_DENIED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED` |

A create carries its kind, so the boundary judges the institution against it with
`AccountKind::fits`, and a wrong pair is the field `institution` of `VALIDATION_FAILED`. An update
carries no kind: only the stored account knows it, so the store judges the institution with the
same function and answers `INSTITUTION_NOT_ALLOWED`.

## Use cases

Each holds its ports as public fields and has one `execute`. Every failure of the store is
`CAPITAL_UNAVAILABLE`. Each one that writes also holds the kernel's `Clock`, reads it once and
hands the time to the store.

- `ListAccounts`: the person's active accounts, oldest first, then by id; at most 50, so with no
  cursor.
- `CreateAccount`: an account under a new id, `AccountId::generate()`, a UUID v7, created and last
  changed at the clock's time. The 51st active account answers `ACCOUNT_LIMIT_REACHED`; an archived
  one leaves room for another.
- `UpdateAccount`: the name, the institution and the balance of an active account of the person's;
  its kind and its currency never change. Another person's account, an archived one or none
  answers `ACCOUNT_NOT_FOUND`; an institution that does not fit the stored kind,
  `INSTITUTION_NOT_ALLOWED`.
- `ArchiveAccount`: archives an active account of the person's whose balance is 0, which leaves the
  list and no longer counts against the limit. A balance other than 0 answers `ACCOUNT_NOT_EMPTY`;
  another person's account, an archived one or none, `ACCOUNT_NOT_FOUND`.

## Ports

- `AccountStore`: `list`, in one query; `create`, `update` and `archive`, each one step that the
  Postgres adapter runs in one transaction and that decides inside it with a function of the
  domain (ADR-0039): `create` counts the person's active accounts under a lock of the person's and
  decides with `limits::may_add`; `update` reads the active account and applies the change with
  `Account::changed`, which judges the institution with `AccountKind::fits` on the stored kind;
  `archive` reads it the same way and decides with `limits::may_archive`. Each write takes `at`,
  the time of its use case's `Clock`. An account of another person or an archived one is
  `ACCOUNT_NOT_FOUND`, as one that does not exist.

The fake, in memory and able to fail, is in `src/testing.rs`, behind the `testing` feature:
`FakeAccountStore`, which keeps every person's accounts, archived ones included, and decides with
the domain's functions as the adapter does; its `Outage`; and `Fakes`, which builds the use cases
on it and on a `FixedClock` at the Unix epoch.

## Domain

- `Account`: its id, `AccountId`, its name, kind, institution, currency, balance, and the times it
  was created and last changed. `NewAccount::open` makes one at a time; `Account::changed` applies
  an `AccountChange`, the name, the institution and the balance.
- `AccountKind`, a catalog of the kernel's `FixedCode` (ADR-0042): `bank`, `exchange`, `broker` and
  `cash`, held to its codes by the kernel's `assert_catalog`. `fits` is the rule of the
  institution: `cash` takes none, every other kind one of the kernel's `Institution`, whatever its
  group.
- `Name`, an account's or an investment's: 1 to 64 characters after trimming, by the kernel's
  `written_name`, the rule of `PersonName` at another length (BAR-23 plan R3). Its `Debug` shows
  `******`.
- `Balance`: an amount of 0 or more, by the rule of the kernel's `Money`: at most 2 decimal places
  and 18 integer digits, so it fits `numeric(20,2)`, kept at two places. Its currency is the
  account's, which never changes. Its `Debug` shows `******`, as settings' income does.
- `limits`: `ACCOUNT_LIMIT`, 50 active accounts a person; `may_add`, which refuses the 51st with
  `ACCOUNT_LIMIT_REACHED`; `may_archive`, which refuses a balance other than 0 with
  `ACCOUNT_NOT_EMPTY`.

## Errors

`CapitalError`, in `src/domain/errors.rs`: `ACCOUNT_NOT_FOUND`, `ACCOUNT_LIMIT_REACHED`,
`ACCOUNT_NOT_EMPTY`, `INSTITUTION_NOT_ALLOWED` and `CAPITAL_UNAVAILABLE`. A domain type's
constructor returns its own error, with no code, naming the rule broken and never the input:
`Name`'s is the kernel's `WrittenNameError`, `Balance`'s is `BalanceError`.

## Tables

It owns one, `barras.accounts`, which the Postgres adapter reaches on the primary pool:
one row per account, archived ones included, each with its person, going with their account. It
reads no table of another module.

Locally, `seeds/20261218071731_demo_accounts.sql` gives the demo user three accounts: a bank
account in COP, an exchange's balance in USD and cash in COP (BAR-22 spec §3.20).
