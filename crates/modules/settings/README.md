# settings

The module `barras-settings`: a person's onboarding and the settings of the menu (BAR-96 spec
§3.5 to §3.7; BAR-19 plan; BAR-97 spec §3.13, §3.14; BAR-43 spec §3.5). Onboarding is seven steps: the name and the
phone number, which identity keeps, then the preferences, the institutions, the income, the fixed
expenses, the budget plan and the goals, each answered or skipped. The menu sets the display
currency, the language, Home's period, the first-visit tours seen and the switch of each kind of
push notification; the app keeps the push token of each session (BAR-97 spec §3.15; BAR-31 plan)
and the phone's time zone, in which the person's months are counted.

## Routes

The HTTP adapter serves them, in `crates/adapters/http/src/settings/`, as the BAR-96 spec §3.13 and
the BAR-97 spec §3.19 list them; `openapi.json` holds their bodies and answers. Each handler calls
one use case, with the user of the accepted token. Every route is signed in: it names a permission
of the kernel's catalog, `settings:read` to read and `settings:write` to write, and sits behind the
bearer guard, which answers 401 `UNAUTHENTICATED` or `TOKEN_EXPIRED` unless the token is accepted,
then 403 `PERMISSION_DENIED` unless the token's role grants the permission, then 429 `RATE_LIMITED`
past what a person may ask of the node (ADR-0062). No route here needs a plan feature.

| Route | Access | Use case | Error codes |
| --- | --- | --- | --- |
| `GET /api/v1/onboarding` | `settings:read` | `GetOnboarding` | `PERMISSION_DENIED`, `RATE_LIMITED`, `SETTINGS_UNAVAILABLE`, `TOKEN_EXPIRED`, `UNAUTHENTICATED` |
| `PUT /api/v1/onboarding/name` | `settings:write` | `SaveName` | `PERMISSION_DENIED`, `RATE_LIMITED`, `SETTINGS_UNAVAILABLE`, `TOKEN_EXPIRED`, `UNAUTHENTICATED`, `VALIDATION_FAILED` |
| `PUT /api/v1/onboarding/preferences` | `settings:write` | `SaveStep` | `ONBOARDING_NAME_REQUIRED`, `PERMISSION_DENIED`, `RATE_LIMITED`, `SETTINGS_UNAVAILABLE`, `TOKEN_EXPIRED`, `UNAUTHENTICATED`, `VALIDATION_FAILED` |
| `PUT /api/v1/onboarding/institutions` | `settings:write` | `SaveStep` | `ONBOARDING_NAME_REQUIRED`, `PERMISSION_DENIED`, `RATE_LIMITED`, `SETTINGS_UNAVAILABLE`, `TOKEN_EXPIRED`, `UNAUTHENTICATED`, `VALIDATION_FAILED` |
| `PUT /api/v1/onboarding/income` | `settings:write` | `SaveStep` | `ONBOARDING_NAME_REQUIRED`, `PERMISSION_DENIED`, `RATE_LIMITED`, `SETTINGS_UNAVAILABLE`, `TOKEN_EXPIRED`, `UNAUTHENTICATED`, `VALIDATION_FAILED` |
| `PUT /api/v1/onboarding/fixed-expenses` | `settings:write` | `SaveStep` | `ONBOARDING_NAME_REQUIRED`, `PERMISSION_DENIED`, `RATE_LIMITED`, `SETTINGS_UNAVAILABLE`, `TOKEN_EXPIRED`, `UNAUTHENTICATED`, `VALIDATION_FAILED` |
| `PUT /api/v1/onboarding/budget-plan` | `settings:write` | `SaveStep` | `ONBOARDING_NAME_REQUIRED`, `PERMISSION_DENIED`, `RATE_LIMITED`, `SETTINGS_UNAVAILABLE`, `TOKEN_EXPIRED`, `UNAUTHENTICATED`, `VALIDATION_FAILED` |
| `PUT /api/v1/onboarding/goals` | `settings:write` | `SaveStep` | `ONBOARDING_NAME_REQUIRED`, `PERMISSION_DENIED`, `RATE_LIMITED`, `SETTINGS_UNAVAILABLE`, `TOKEN_EXPIRED`, `UNAUTHENTICATED`, `VALIDATION_FAILED` |
| `POST /api/v1/onboarding/complete` | `settings:write` | `CompleteOnboarding` | `ONBOARDING_NAME_REQUIRED`, `PERMISSION_DENIED`, `RATE_LIMITED`, `SETTINGS_UNAVAILABLE`, `TOKEN_EXPIRED`, `UNAUTHENTICATED` |
| `GET /api/v1/settings` | `settings:read` | `GetSettings` | `PERMISSION_DENIED`, `RATE_LIMITED`, `SETTINGS_UNAVAILABLE`, `TOKEN_EXPIRED`, `UNAUTHENTICATED` |
| `PUT /api/v1/settings/display-currency` | `settings:write` | `SetDisplayCurrency` | `PERMISSION_DENIED`, `RATE_LIMITED`, `SETTINGS_UNAVAILABLE`, `TOKEN_EXPIRED`, `UNAUTHENTICATED`, `VALIDATION_FAILED` |
| `PUT /api/v1/settings/language` | `settings:write` | `SetLanguage` | `PERMISSION_DENIED`, `RATE_LIMITED`, `SETTINGS_UNAVAILABLE`, `TOKEN_EXPIRED`, `UNAUTHENTICATED`, `VALIDATION_FAILED` |
| `PUT /api/v1/settings/home-period` | `settings:write` | `SetHomePeriod` | `PERMISSION_DENIED`, `RATE_LIMITED`, `SETTINGS_UNAVAILABLE`, `TOKEN_EXPIRED`, `UNAUTHENTICATED`, `VALIDATION_FAILED` |
| `PUT /api/v1/settings/time-zone` | `settings:write` | `SetTimeZone` | `PERMISSION_DENIED`, `RATE_LIMITED`, `SETTINGS_UNAVAILABLE`, `TOKEN_EXPIRED`, `UNAUTHENTICATED`, `VALIDATION_FAILED` |
| `PUT /api/v1/settings/notifications` | `settings:write` | `SetNotification` | `PERMISSION_DENIED`, `RATE_LIMITED`, `SETTINGS_UNAVAILABLE`, `TOKEN_EXPIRED`, `UNAUTHENTICATED`, `VALIDATION_FAILED` |
| `POST /api/v1/settings/tours-seen` | `settings:write` | `MarkTourSeen` | `PERMISSION_DENIED`, `RATE_LIMITED`, `SETTINGS_UNAVAILABLE`, `TOKEN_EXPIRED`, `UNAUTHENTICATED`, `VALIDATION_FAILED` |
| `PUT /api/v1/settings/push-token` | `settings:write` | `KeepPushToken` | `PERMISSION_DENIED`, `RATE_LIMITED`, `SETTINGS_UNAVAILABLE`, `TOKEN_EXPIRED`, `UNAUTHENTICATED`, `VALIDATION_FAILED` |
| `DELETE /api/v1/settings/push-token` | `settings:write` | `ForgetPushToken` | `PERMISSION_DENIED`, `RATE_LIMITED`, `SETTINGS_UNAVAILABLE`, `TOKEN_EXPIRED`, `UNAUTHENTICATED` |
| `GET /api/v1/options` | `settings:read` | `ListOptions` | `PERMISSION_DENIED`, `RATE_LIMITED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED` |

The two push token routes take the session from the accepted token too, and answer `data: null`:
the answer never quotes the token.

`barras-api` wires the ports in `apps/api/src/settings.rs`: the Postgres adapter's three
repositories, the device tokens' on identity's `SessionLifetimes::STANDARD`, and `AccountDetails`
bridged to identity's `SetAccountDetails`. Its `offline()`
answers `SETTINGS_UNAVAILABLE` on every route but `GET /api/v1/options`, which reads no store
(BAR-19 plan S13).

## Use cases

Each holds its ports as public fields and has one `execute`. Every failure of a store or of the
account is `SETTINGS_UNAVAILABLE`, and a failure of the push service before it took any request
`PUSH_UNAVAILABLE`, or `PUSH_REFUSED` when it refused our credentials. Each
one that writes, but `SetNotification` and `ForgetPushToken`, also holds the kernel's `Clock`,
reads it once and hands the time to the store; so do `SendNotification` and `PruneDeviceTokens`,
which read the live sessions at that time, and `ReadPushReceipts`, which finds the tickets due by it.

- `GetOnboarding`: the progress and the answers of steps 2 to 7, `None` where not answered; step
  2's display currency as stored. Budgets reads it through a bridge, for where a first budget starts
  (BAR-45 plan R8).
- `SaveName`: step 1. Keeps the name and the phone number through `AccountDetails`, then moves the
  progress to step 1 with `OnboardingStore::mark_named`: two steps, each whole. When the first
  fails, the second never runs; when the second fails, the name stays kept, and saving the step
  again moves the progress.
- `SaveStep`: steps 2 to 7, one use case for the six, whose input is the step's `StepAnswer`. The
  answer replaces the one saved before, an answer of `None`s clears it, and step 2 sets or clears
  the display currency. Before step 1, `ONBOARDING_NAME_REQUIRED`, and nothing is written. After
  the finish a save changes the answer alone.
- `CompleteOnboarding`: finishes onboarding at the time of the kernel's `Clock`; before step 1,
  `ONBOARDING_NAME_REQUIRED`; a second finish answers the time of the first.
- `GetSettings`: the display currency, the language, Home's period, the time zone, the tours seen,
  the switches of the notifications and the progress; `Settings::new_person()` for a person who has
  saved none. `barras-api` hands its time zone to capital, which counts the person's months in it,
  and its time zone and display currency to goals.
- `SetDisplayCurrency`, `SetLanguage` and `SetHomePeriod`: set or clear the setting, and answer
  the settings.
- `SetTimeZone`: sets or clears the time zone, and answers the settings. A name Postgres does not
  hold is `TIME_ZONE_UNKNOWN`, and nothing is written.
- `MarkTourSeen`: adds a tour to those seen, after the others, and keeps a tour seen already once.
- `SetNotification`: turns one kind of notification on or off, and answers the settings. It holds
  no clock: a switch keeps no time.
- `KeepPushToken`: keeps the push token of the session that asks, replacing the one it had and
  moving it from any other session that held it, the same phone signed in again. A session that is
  gone writes nothing and is no failure.
- `ForgetPushToken`: removes the push token of the session that asks; a session that holds none
  answers the same. It holds no clock.
- `ListOptions`: the catalogs and the currencies, each in its order, without the retired codes,
  and the default display currency. It takes no port and cannot fail.
- `SendNotification`: sends one notification, its kind and its `NotificationTexts`, to a person
  (BAR-97 spec §3.16; BAR-31 plan S3). It reads the targets once; a kind switched off, by the
  person or by its default, answers `KindOff`, and no token `NoToken`, both sending nothing. Else
  it sends one message per token, in one call, with the text of the person's language, Spanish
  while they have chosen none, and deletes the tokens the service no longer knows in one
  `forget_tokens` call. Once the service took the request it answers `Sent`, never an error: a
  deletion that fails is counted in `unregistered_left`, and the next send meets those tokens
  again. The service failing before it took any request, or answering a number of deliveries
  other than the messages', is `PUSH_UNAVAILABLE`, and nothing is deleted. It keeps the ticket of
  each message taken, for its receipt; those it cannot keep are counted in `tickets_left`. It checks no plan: the
  stage that sends a Pro kind checks it. No route reaches it: `barras-ingest` calls it, for the price
  alerts reached, and `barras-ingest notify`, with a fixed test notification (BAR-31 plan S9; BAR-57 plan R10).
- `ReadPushReceipts`: asks for the receipt of each message taken from 15 minutes to 24 hours ago, 1,000
  at a time, and forgets each ticket whose receipt it read, and those older. It deletes the token of each
  session whose phone no longer has the app, unless the session kept one since the send. A receipt not
  ready is asked for by the next run. `barras-ingest`'s job `read_push_receipts` calls it (BAR-57 plan R11).
- `PruneDeviceTokens`: deletes the tokens of the sessions no longer live, and the tickets of 24 hours ago
  and more, which nothing else does where Expo is not configured, and answers how many of each. No
  route reaches it: `barras-ingest`'s job `prune_device_tokens` calls it every day (BAR-31 plan
  S10).

## Ports

- `OnboardingStore`: `read`, the onboarding, in one query; `save_step`, in one step under a lock
  on the progress, moves it with `progress::advance`, then writes the answer and, for step 2, the
  display currency; `mark_named`, in one step that makes the person's row when they have none,
  then moves the progress under the same lock with `progress::advance`, to step 1 unless it is
  past it; `complete`, in one step under the same lock, with `progress::complete`.
- `SettingsStore`: `read`, in one query; `set_display_currency`, `set_language` and
  `set_home_period`, each one upsert that answers the settings; `set_time_zone`, one
  upsert too, which writes only a name `pg_timezone_names` holds; `mark_tour_seen`, one upsert that
  appends the tour unless the list holds it; `set_notification`, one upsert of the kind's switch,
  then the read: two statements, since a read in the upsert's statement would not see the row it
  writes. It shares its row with `OnboardingStore`: step 2's display currency is the setting, and
  the progress is the one the settings answer.
- Every write of the two stores but `set_notification` takes `now`, the time of its use case's
  `Clock`: a person's first write makes their row at it, and a write that changes the row records
  it as the last change. A tour marked again changes nothing, its time included.
- `DeviceTokenStore`: at most one token per session, and a token held by one session at a time.
  `keep`, in one transaction, deletes the token's row of any other session, then upserts the
  session's, at `now`, writing nothing for a session that is gone or not the person's; `forget`
  removes the session's; `targets`, in one query, the person's choice for a kind, their language
  and the tokens of their sessions live at `now`, of the `MOST_PHONES`, 10, used last; `forget_tokens` deletes, in one statement, the
  tokens the push service no longer knows; `forget_unchanged` deletes those of tickets' sessions, but
  one kept since the send; `prune` deletes those of sessions no longer live. A
  token is never read back but to send to it, and never logged or quoted in an error.
- `AccountDetails`: `set`, the name and the phone number, which identity keeps; the composition
  root bridges it to identity's `SetAccountDetails`, and turns any identity error into
  `SETTINGS_UNAVAILABLE`.
- `PushSender`: `send`, a batch of `PushMessage`s, each a token and its `Notification`, answering
  one `Delivery` per message, in order. It fails with `PUSH_REFUSED` when the service refuses our
  credentials, and with `PUSH_UNAVAILABLE` when it
  cannot be reached or refuses the request whole otherwise, before it took any; a message it refuses alone is
  a `Delivery`. So is a message it gave no answer for once it had taken an earlier request,
  refused `unanswered`, since a failure would invite a retry that sends twice (BAR-31 plan S3).
- `PushTicketStore`: `keep`, the tickets of the messages taken; `due`, a page of those sent by a time,
  the oldest first; `forget`, those whose receipt was read; `prune`, those too old to have one. None waits for a ticket that another
  transaction holds, as the purge of an account does.
- `PushReceipts`: `read`, the receipt of each ticket that has one, 1,000 tickets at most. The same
  adapter as `PushSender`.

The fakes of the seven, in memory and each able to fail, are in `src/testing.rs`, behind the
`testing` feature: `FakeStore`, the two stores on one row per person, which moves the progress
with `advance` and `complete` as the adapter does and keeps the times its writes were given,
which `times` answers, and knows every time zone but `UNKNOWN_TIME_ZONE`; `FakeAccountDetails`;
`FakeDeviceTokens`, whose `kept` answers a session's
token and `forgotten` the tokens of each `forget_tokens` call; `FakePushSender`, which answers
each message's `Delivery` as a test told it for the token, `Taken` otherwise, and whose `sends`
answers the messages of each send; `FakePushTickets` and `FakePushReceipts`; and `Fakes`, which builds the use cases on them and on a
`FixedClock` at the Unix epoch.

## Domain

- The catalogs of fixed codes, each an enum that implements the kernel's `FixedCode` (ADR-0042):
  `Crypto`, `StockInterest`, `ExpenseKind`, `BudgetPlan`, `Goal`, `Language`, `HomePeriod`,
  `Tour` and `NotificationKind`, and the kernel's `Institution` and `InstitutionGroup`, which settings validates. A code
  is public API, 1 to 32 characters of `a-z 0-9 _`, the first a letter. The kernel's `fixed_code`
  reads them: `read` takes any code of a catalog, a retired one included, as a stored answer is
  read; `choose` refuses a retired one too, as a save does; `offered` lists those not retired, in
  the catalog's order. No code is retired yet. Each catalog's test holds it to its codes with the
  kernel's `assert_catalog`.
- The kernel's `CURRENCIES`, COP, USD, EUR and VES, the currencies a person may show their money
  in, chosen with its `listed`, which settings validates; `DEFAULT_DISPLAY_CURRENCY`, settings'
  own, USD, is shown until the person picks one. Their codes are ISO 4217's, so they are a list,
  not a catalog. The list only chooses: a stored currency reads with the kernel's `Currency::new`,
  so one the list lacks still reads.
- The answers to steps 2 to 7, `StepAnswer`: `Picks`, codes without repeats; `Goals`, one to
  four; `Income`, `FixedExpenses` and `PlanChoice`, whose split is a fixed plan's own or the
  person's, in shares of 5 from 0 to 60 that add up to 100. `PlanChoice::new` holds a save to a
  fixed plan's split of today; `PlanChoice::read` reads a stored choice with the split it was
  stored with, whatever the plan, so a later change of a plan's split rewrites no answer.
- `Progress`, the highest step saved and the time onboarding was finished, which `advance` and
  `complete` move: every step waits for the name, the step never moves back, and a second finish
  keeps the first time.
- `Settings`: the display currency, the language, Home's period, the time zone, the tours seen in
  the order marked, the switches of the notifications and the progress. `display_currency_in_force` answers
  USD and `home_period_in_force` answers one day until the person picks one, and
  `time_zone_in_force` the kernel's `TimeZone::DEFAULT`, `America/Bogota`, until the app sends one.
- `Notifications`: a person's switch of each `NotificationKind`, `price_alerts`, `trends`, `news`
  and `goals`. A kind the person never moved follows its default, on but for `news`; `iter`
  answers the four in their order, and `choices` only those the person moved.
- `Onboarding`: the progress and the answers to steps 2 to 7, `Onboarding::new_person()` before
  any.
- `PushToken`: the address of one installation of the app, `ExponentPushToken[…]` or
  `ExpoPushToken[…]`, at most 200 characters. Whoever holds one can send to that phone, so its
  `Debug` hides it and only `as_str` hands it over.
- `Notification`, a title and a body, and `NotificationTexts`, the notification in Spanish and in
  English, whose `in_language` answers the person's, Spanish while they have chosen none.
- `Delivery`, the push service's word on one message: `Taken`, `Unregistered`, the token unknown
  to it, or `Refused` with a `PushRefusal`, whose stable code the logs print. `SendOutcome`, what a
  send came to: `KindOff`, `NoToken`, or `Sent` with each message's word counted.
- `PushTicket`: the service's id of a message it took, the session it went to and when, never the token.
  `Receipt`, what became of it: `Delivered`, to Apple or Google, which is as far as anyone tells,
  `Unregistered` or `Refused`.

## Errors

`SettingsError`, in `src/domain/errors.rs`: `ONBOARDING_NAME_REQUIRED`, a step or the finish before
the name is saved; `TIME_ZONE_UNKNOWN`, a time zone Postgres does not hold, which the route answers
as `VALIDATION_FAILED` at `timeZone`; `SETTINGS_UNAVAILABLE`; `PUSH_UNAVAILABLE`, the push service unreachable or
refusing the request whole before it took any; and `PUSH_REFUSED`, its refusing our credentials. No route answers
these two. A domain type's constructor returns its own
error, with no code, naming the rule broken and never the input: `CodeError`, `NotListed`,
`PicksError`, `GoalsError`, `IncomeError`, `FixedExpensesError`, `PlanChoiceError`,
`ProgressError` and `PushTokenError`.

## Tables

It owns six ([schema](../../../docs/schema/barras-schema.md#settings)). The Postgres adapter's
`SettingsRepository` and `OnboardingRepository` reach all but `barras.currencies` and
`barras.device_tokens` and `barras.push_tickets`, which is `PushTicketRepository`'s; `DeviceTokenRepository` writes `barras.device_tokens` and reads, for a
notification's targets, `barras.notification_preferences`, `barras.user_settings` and identity's
`barras.sessions`, which say whose sessions are live, on the read pool; every other query runs on
the primary pool.

- `barras.user_settings`: one row per person, made by their first write: the display currency,
  the language, Home's period, the time zone, onboarding's progress and the tours seen.
- `barras.financial_profiles`: one row per person, made by their first save of a step from 2 to
  7: what they declared in those steps. Each CHECK holds the whole rule of the domain type it
  stores, so that every row the table takes reads.
- `barras.notification_preferences`: one row per switch a person moved, keyed by the person and
  the kind, with whether it is on; a kind without a row follows its default, which lives in code.
  It keeps no time.
- `barras.device_tokens`: the push token of each session, at most one: the session, which takes
  it along when it is deleted, the person, the token, unique, and when it last changed.
- `barras.push_tickets`: the messages taken whose receipt is still to be read, forgotten from 24
  hours after the send on: the
  service's id, the session, which takes it along when it is deleted, and when it was sent.
- `barras.currencies`: the currencies a person may pick, which a migration writes and the
  currencies of the two tables reference; no query reads it, and `int_settings` keeps it equal to
  the kernel's `CURRENCIES`.

Each row of a person goes with their account (`ON DELETE CASCADE`).
Locally, `seeds/20261213144851_demo_user.sql` gives the demo user a row in each of the first
two: COP shown, and onboarding completed with every step answered (BAR-19 plan S14).
