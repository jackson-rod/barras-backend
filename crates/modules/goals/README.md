# goals

The module `barras-goals`: what a person saves for (BAR-50 spec; BAR-51 plan). A goal has a name, a
target, a currency that never changes and, if the person wants, a date. The person sets money aside
for it, which stays in the account or the investment that holds it: a contribution moves no money and
changes no balance, month, budget or figure of Home (ADR-0058).

Only the goals and their contributions are kept. What is saved, where it is and how far the goal is
are added up on every read.

## Routes

In the HTTP adapter's `src/goals/`, under `goals:read` for a `GET` and `goals:write` for the rest
(BAR-50 spec §3.9):

- `GET /api/v1/goals?state=&cursor=`: the summary, and a page of the goals of a state, `active` when
  none is asked for.
- `POST /api/v1/goals`, `GET` and `PUT /api/v1/goals/{id}`, `POST /api/v1/goals/{id}/achieve` and
  `POST /api/v1/goals/{id}/close`.
- `GET` and `POST /api/v1/goals/{id}/contributions`, and
  `DELETE /api/v1/goals/{id}/contributions/{contributionId}`.
- `POST /api/v1/goals/{id}/moves`, whose two ids are `takeBackId` and `addId`.

A write answers the goal as it now is, but a close, which answers no data. One that makes a record
answers 201, and 200 when it is sent again.

## Use cases

Each holds its ports as public fields and has one `execute`. Each that answers a goal answers it whole,
as `MeasuredGoal`: with its progress, and with each place that holds its money and whether that place
still covers it.

- `CreateGoal`: a goal, made once under the id the app gives it. Its date is after the person's
  current day in their time zone.
- `GetGoal`: one goal, whatever its state.
- `ListGoals`: the goals of a state, newest first, 50 a page, with the summary of the active ones in the
  person's display currency and whom the rates are owed to.
- `EditGoal`: another name, target and date. A date gone by may stay; the target may achieve the goal,
  or make it active again.
- `AchieveGoal`: the person says it is achieved, whatever is saved. The second time answers as the
  first.
- `CloseGoal`: the person stops following it, for good. The second time changes nothing.
- `RecordContribution`: money added, or taken back, made once under its id.
- `MoveMoney`: a take-back and an add in one step, made once under their two ids.
- `DeleteContribution`: a contribution undone, or both halves of a move.
- `ListContributions`: those of a goal, newest first, each with the currency of its place when that is
  not the goal's.

What a use case has against a first try, the age of its id, its date or its place, goes to the store in
`Attempt::judged`, so that a repeat is never refused by it (BAR-51 plan R11). A write that was kept may
still answer `GOALS_UNAVAILABLE`, when the places cannot be read after it: sent again, it is a repeat.

## Ports

- `GoalStore`: the goals, their contributions and their claims, and `day_in`, the calendar of the time
  zones. Each write is one step that decides by `domain::ledger` under the goal's lock.
- `Places`: the accounts and the investments of the person among some ids, each with its currency,
  whether it may hold a goal's money, what it holds and whether it is archived. Capital keeps them. It
  also answers their currencies alone, which need no price, for the list of contributions.
- `Conversion`: sums turned into one currency, at the rates Home uses. Capital has the one conversion
  (ADR-0043).
- `Person`: the person's time zone and display currency, in one read. Settings keeps them.

The composition root bridges the last three, in `goal_places.rs`, `goal_conversion.rs` and
`person_settings.rs` of `apps/api`, where a credit card is said to take no goal. The fakes, in memory and able to fail, are in
`src/testing.rs`, behind the `testing` feature.

## Domain

- `ledger`: the one place for the rules of the BAR-50 spec, §3.2 to §3.5. `open` makes a goal, and
  `apply` says what a `Write` leaves of a goal and of what it has in each place, with the contributions
  to keep, or refuses it. The store and the fakes call both (ADR-0039).
- `Goal`: `active`, `achieved` or `closed`. `Achievement` says when, by the server's clock, and whether
  by hand.
- `Held`: what a goal has in a place, over 0 in the goal's currency and in the place's, or nothing.
- `Contribution`: an `add` or a `take_back`, never edited. The two of a move share its `MoveId`.
- `Place` and `Coverage`: an archived place receives nothing, gives back what is there, and covers
  nothing. A credit card takes no part.
- `Progress`: what is saved, its percent, whole and rounded down, what remains, and what to set aside
  each month until the date.
- `Summary`: the active goals together. A currency without a rate stays out of the sums and is listed;
  every one is when the currency shown has none.
- `limits`: 50 active goals and 1,000 in all, `GOAL_LIMIT_REACHED`; 10,000 contributions, and the
  kernel's limit of deleted records, `CONTRIBUTION_LIMIT_REACHED`; the money of a goal in 20 places,
  `GOAL_PLACE_LIMIT_REACHED`.
- `content`: what each record was sent with, by which a repeat is told, every text pinned by a test.
- `GoalsError`: each failure, with its code.

A name, an amount and a figure are personal data: their `Debug` shows `******`, and no error says one.

## Tables

`barras.goals` and `barras.goal_contributions`, which go with their person by cascade; the claims are in
`barras.record_claims`, which capital's records share. `GoalRepository`, of the postgres adapter's
`src/goals/`, keeps them. Its writes take their locks in the order of capital's: the person, the claims
by id, the person's goals when the write may leave one more active, the goal, then the places by id, the
investments first. The module reads no table of capital's; the store holds the rows of the places it
names, and refuses one that is not the person's.

`seeds/20261225150000_demo_goals.sql` gives the demo user three: a trip with a date, set aside in two
accounts, with a take-back and a move; an emergency fund, part of it in an investment in dollars; and
headphones, achieved by their money.
