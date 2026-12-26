# BAR-50: Goals

Date: 2026-12-25. Status: proposed. The owner answers §9; merging it approves it.

Ticket: BAR-50 (G-01), <https://trello.com/c/E8NKGinp>. The spec of stage 7 of the [work plan](../backlog/work-plan.md), Goals. It governs the contract of BAR-51 (G-02), the backend, which BAR-52 (G-03) shows. It builds on the accounts and investments of the [BAR-22 spec](BAR-22-home.md), and on the balances and the ids of the [BAR-43 spec](BAR-43-capital.md).

**Call** marks a decision of this spec that the owner did not confirm one by one: approving the spec accepts them.

## 1. Intent

A person names something they save for, sets how much and, if they want, by when. They set money aside for it, see how far they are and where that money is, and close it when it no longer matters.

## 2. Scope

In scope, all in BAR-51: the `goals` module; creating, editing, listing and closing a goal; setting money aside, taking it back and undoing either; progress, time left and what to set aside each month; achieved goals.

Out of scope:

- The app's screens (BAR-52), which wait for the designs.
- Pausing a goal, which the wireframe shows: a goal sends no reminder and charges nothing, so a paused one would be no different (§9 Q3).
- A push notification when a goal is reached or its date nears. The notification kind `goals` exists and stays unused until a ticket sends one.
- Contributions that repeat by themselves, which follow BAR-115.
- Goals shared by two people.

## 3. Decisions

### 3.1 Money is set aside, not moved

- A contribution says that part of the money in an account is for a goal. **It changes no balance, month, budget or figure of Home:** the money is still in the account, as the wireframe says when a goal is closed («El dinero ahorrado sigue en tu cuenta»).
- Moving money to another account in order to save it is a transfer (BAR-114). The person records it, and then sets it aside there.
- An expense paid with that money is an expense like any other. The person takes it back from the goal, or leaves the goal as it is.

### 3.2 A goal

- Its name, 1 to 60 characters; its target, over 0; its currency, one of those an account may have, which never changes; and its date, a day after today in the person's time zone, or none.
- The name, the target and the date can be edited. A date that has gone by may stay as it is: only a new one must be after today. Two goals may have one name.
- A person has at most 50 active goals, and 1,000 in all, the achieved and the closed included: `GOAL_LIMIT_REACHED` (**Call**). An edit or an undone contribution that would make one active again past the 50 is refused with it too. No plan limits them: design §5 gives goals to both.

### 3.3 Contributions

- A contribution **adds** money to a goal or **takes it back**: a kind, `add` or `take_back`; an amount over 0; where the money is; and when. Its date follows the rule of a transaction's: not in the future, nor before 1900.
- **Where the money is held** is one of the person's accounts or investments: the wireframe shows savings in a CDT and in Bitcoin (§9 Q1). The place that receives money, by an `add` or the second half of a move, must be active: an archived one answers `GOAL_PLACE_NOT_FOUND`. Money may be taken back or moved out of an archived one. A credit card is refused, for money taken back too, since what it holds is a debt: `GOAL_PLACE_NOT_ALLOWED`.
- **Its amount is in the goal's currency.** When the place has another, the person also writes what it is there, as in a transfer between two currencies, and only then: `CONVERTED_AMOUNT_NOT_VALID`. Barras does not guess a rate.
- What a goal has in a place never goes below 0, in the goal's currency or in the place's. A `take_back`, a move or the deletion of an `add` that would do so is refused: `GOAL_MONEY_NOT_THERE`. It is the total that counts, whatever the dates. It is over 0 in both currencies or 0 in both: a write that would leave only one at 0 is refused with the same code. But taking back all that is left in the goal's currency takes, and stores, all that is left in the place's, whatever was written, so a rate that changed leaves nothing behind.
- What a goal has saved, and what it has in a place in either currency, stays under 10^18, as every amount does. An `add`, a move or a deletion that would pass it is refused: `GOAL_MONEY_OUT_OF_RANGE`.
- Moving a goal's money to another place, the wireframe's «Mover dinero», is a `take_back` and an `add` in one step, `POST /goals/{id}/moves`. It never changes what is saved. Deleting either of the two deletes both. It takes two ids, `takeBackId` and `addId`, `from`, `to`, `amount`, and `fromAmount` and `toAmount`, each only when that place's currency is not the goal's. Two equal places or two equal ids answer `VALIDATION_FAILED`.
- **The money of a goal is in at most 20 places,** accounts and investments together, since every answer lists them all: `GOAL_PLACE_LIMIT_REACHED` (added in BAR-51).
- A contribution is not edited: it is deleted, and made again.
- «Ya tengo ahorrado», on the form of a new goal, is a first contribution, which the app sends right after the goal.
- A person keeps at most 10,000 contributions: `CONTRIBUTION_LIMIT_REACHED` (**Call**).

### 3.4 Progress, never stored

Computed on every read:

- **`saved`**: what was added less what was taken back, in the goal's currency. For money held in an investment it is what the person set aside, not what the market says today: a goal does not go up and down with Bitcoin (**Call**).
- **`percent`**: `saved` over the target, whole and rounded down, so that 100 is only said when it is reached. It may pass 100, and travels as a string, as a budget's does. It, the sums of the summary and those of `isCovered` are `Figure`s, which may pass what a column holds.
- **`remaining`**: what is left, 0 once reached.
- **`monthly`**: `remaining` divided by the months left until the date, the current one and the date's included, rounded as all money is. `null` unless the goal is active, has a date that has not passed, and `remaining` is over 0. It is arithmetic on the person's own figures, as `GET /budgets/start` is, and says nothing of where to put the money (ADR-0022).
- **`heldIn`**: each place with what the goal has there, the largest first.
- **`isCovered`**, on each place: whether it holds at least what all the person's active and achieved goals set aside there, in the place's currency. An account's balance falls with every expense, so it may stop being true. Barras says so and refuses nothing (§9 Q4). An archived place holds nothing, so it is not covered.
- For an investment, `isCovered` compares with its value as Home gives it. When the prices cannot be read the route answers `GOALS_UNAVAILABLE`, as Home fails whole.

### 3.5 Its states

```text
active ---- saved reaches the target, or the person says so ----> achieved
   \                                                                 |
    ----------------------- the person closes it --------------------+--> closed
```

- **Achieved.** The contribution that reaches the target marks it, in the same step. The person may also mark it by hand short of the target, as the wireframe shows (§9 Q2). `achievedAt` is always the server's time of the step that achieved it, never the date written on a contribution, which may be before the goal was made. How long it took runs from the goal's creation to it.
- An achieved goal takes no other `add`, and gives money back, since that is what it was saved for: it stays achieved.
- An active goal becomes achieved whenever a write leaves `saved` at or over the target, the edit of the target and the deletion of a `take_back` included. An achieved one becomes active again only when an edit raises its target above `saved`, or when the deletion of an `add` that is not half of a move leaves `saved` under the target; the deletion never does so to a goal marked by hand. Becoming active clears `achieved_at` and `achieved_by_hand`.
- **Closed.** The person stops following it. Its money is no longer set aside, and nothing else changes. It takes no edit and no contribution, and is not opened again: `GOAL_CLOSED`. It leaves the active and the achieved lists, and the person can still read it among the closed (§9 Q6).
- `GET /goals?state=active`, `achieved` or `closed`, newest first, in pages of 50, so all the active ones come in one. An achieved goal says when, and how long it took.

### 3.6 The summary

`GET /goals` also answers the summary of the active goals: how many, and the sum of what is saved and of the targets, with its percent, in the person's display currency, at the rates Home uses. A goal whose currency has no rate stays out of both sums, and `unconverted` lists its currency with what is saved and the targets in it, so no sum passes for whole (ADR-0043). The percent says at most 99, since each active goal is short of its target though the rounded sums may be equal. Both sums are `null` when the display currency itself has no rate.

### 3.7 A record is made once

Goals, contributions and moves take the `id` that the app makes, by the rules of ADR-0056 and BAR-43 spec §3.16: 201 first, 200 to a repeat, `RECORD_ID_TAKEN`, `RECORD_DELETED`. A move carries the ids of its two contributions.

- `barras.record_claims` gains the kinds `goal` and `contribution`. A migration widens the CHECK of its `kind`. The claim, its kinds, its content and the pure decision are capital's today. A module depends on no other, so BAR-51 moves the whole rule to the kernel, as BAR-45 moved `Figure`: the decision, the age an id may have, the 91 days, the content's format and the limit of deleted records, with an error of its own that each module maps to its codes. `adapters/postgres` keeps one `claims`, which both modules call. None of it is copied: a second copy with a shorter window would clear capital's claims and let a deleted expense be recorded again.
- The content of each is its kind, the goal its path names and every field sent, so a contribution sent to another goal under the same id is not a repeat. A test pins each.
- A move's content names both of its ids. It claims both in one step, by id, and is a repeat only when both are: any mix is `RECORD_ID_TAKEN`. Deleting either half finds the other first, then claims both, by id.
- The limit of 100,000 records deleted in 91 days counts these too, under `CONTRIBUTION_LIMIT_REACHED`. It is one limit on purpose: it bounds the rows the deletion of an account must clear, over 1,000 deletions a day, which no person reaches by hand. A goal is never deleted, only closed.

### 3.8 Between the modules

- The `goals` module reads no table of capital's. A port, `Places`, asks for the person's accounts and investments with their currency, their kind, what they hold and whether they are archived. The composition root bridges it to capital, as budgets' `Spending` is. The rates, the person's time zone and their display currency come through ports too, the last two bridged to settings.
- An account and an investment are archived, never deleted, so a contribution never loses its place.
- **Archiving or emptying an account is never refused by a goal** (**Call**). The goal keeps saying that the money was there, not covered, until the person moves it or takes it back.
- Each write holds the person first, then the claims, by id, then, on a create, an edit or the deletion of a contribution, a lock that orders the person's goals, so two at once cannot pass the 50, then the goal's row, then the places it names, `FOR KEY SHARE`, the investments by id and then the accounts by id: the order of capital's writes, so that it and the purge never wait for each other.
- No user event is sent: each write answers the goal as it now is, which is enough for the phone that made it (**Call**). Another phone sees it on its next read.

### 3.9 The routes

Every route is signed in, under two new permissions, `goals:read` and `goals:write`. Each also answers `GOALS_UNAVAILABLE`, 503, and those with a body or a query `VALIDATION_FAILED`.

| Route | Access | Answer | Its own codes |
| --- | --- | --- | --- |
| `GET /api/v1/goals` | `goals:read` | `Goals`: the summary, and a page of the goals of a state | |
| `POST /api/v1/goals` | `goals:write` | `Goal`, 201 or 200 | `GOAL_DATE_NOT_VALID`, `GOAL_LIMIT_REACHED`, `RECORD_ID_TAKEN`, `RECORD_DELETED` |
| `GET /api/v1/goals/{id}` | `goals:read` | `Goal` | `GOAL_NOT_FOUND` |
| `PUT /api/v1/goals/{id}` | `goals:write` | `Goal` | `GOAL_NOT_FOUND`, `GOAL_CLOSED`, `GOAL_DATE_NOT_VALID`, `GOAL_LIMIT_REACHED` |
| `POST /api/v1/goals/{id}/achieve` | `goals:write` | `Goal` | `GOAL_NOT_FOUND`, `GOAL_CLOSED` |
| `POST /api/v1/goals/{id}/close` | `goals:write` | `NoData` | `GOAL_NOT_FOUND` |
| `GET /api/v1/goals/{id}/contributions` | `goals:read` | `Page<Contribution>`, newest first | `GOAL_NOT_FOUND` |
| `POST /api/v1/goals/{id}/contributions` | `goals:write` | `Goal`, 201 or 200 | `GOAL_NOT_FOUND`, `GOAL_CLOSED`, `GOAL_ACHIEVED`, `GOAL_PLACE_NOT_FOUND`, `GOAL_PLACE_NOT_ALLOWED`, `GOAL_MONEY_NOT_THERE`, `GOAL_MONEY_OUT_OF_RANGE`, `GOAL_PLACE_LIMIT_REACHED`, `CONVERTED_AMOUNT_NOT_VALID`, `CONTRIBUTION_DATE_NOT_VALID`, `CONTRIBUTION_LIMIT_REACHED`, `RECORD_ID_TAKEN`, `RECORD_DELETED` |
| `POST /api/v1/goals/{id}/moves` | `goals:write` | `Goal`, 201 or 200 | those of a contribution, but `GOAL_ACHIEVED` |
| `DELETE /api/v1/goals/{id}/contributions/{contributionId}` | `goals:write` | `Goal` | `GOAL_NOT_FOUND`, `GOAL_CLOSED`, `CONTRIBUTION_NOT_FOUND`, `GOAL_MONEY_NOT_THERE`, `GOAL_MONEY_OUT_OF_RANGE`, `GOAL_PLACE_LIMIT_REACHED`, `GOAL_LIMIT_REACHED` |

- 404: the codes that end in `_NOT_FOUND`. 422: `GOAL_DATE_NOT_VALID`, `CONTRIBUTION_DATE_NOT_VALID`, `CONVERTED_AMOUNT_NOT_VALID` and `GOAL_PLACE_NOT_ALLOWED`. 409: the rest.
- Achieving an achieved goal and closing a closed one answer as the first time did.
- A deletion reads the places before it writes, so one that cannot be answered is not made. If they fail right after it, it answers 503 though it was made, and the next try answers `CONTRIBUTION_NOT_FOUND`.
- An id of another person's answers the same 404 as one that does not exist, in the path and in the body.

### 3.10 The tables

Amounts are `numeric(20,2)`, over 0 and under 10^18 by a CHECK.

- **`barras.goals`**: `id`, `user_id`, `name`, `target` over 0, `currency`, `due_on` or null, `achieved_at` or null, `achieved_by_hand`, `closed_at` or null, `created_at`, `updated_at`. An index on `(user_id, created_at)`.
- **`barras.goal_contributions`**: `id`, `user_id`, `goal_id`, `kind`, `amount` over 0, `account_id` or `investment_id`, exactly one by a CHECK, `place_amount` or null, `move_id` or null, which the two of a move share, `occurred_at`, `created_at`. Each key carries the `user_id`, so the database refuses another person's row, and has an index led by the parent's id. An index on `(goal_id, occurred_at DESC, id DESC)` serves the list.
- `goals` is unique by `(id, user_id)`, for the key of its contributions. All of it goes with the person, by cascade. `barras-ingest` has no right on either table (`infra/staging/sql/roles.sql`).
- A goal's name and its figures are personal data: never logged, and their `Debug` shows `******`.

## 4. Changes by crate

- `kernel`: the two permissions, and the rule of the claims, moved from capital.
- `modules/goals`: new. `modules/capital`: a query of the person's places.
- `adapters/postgres`, `adapters/http`: the repository, the migrations, the routes and the DTOs.
- `apps/api`: the bridges and the wiring. `apps/ingest`: nothing.
- `infra/staging/sql/roles.sql`: both tables join those revoked from `barras_ingest`, with their case in `int_roles.rs`.

## 5. Configuration

None. Nothing is bought, and no outside service is added.

## 6. Tests

Besides the definition of done:

- **States:** each arrow of §3.5, and each refusal, on the domain alone.
- **Progress:** the target met to the cent, missed by one, and passed; `monthly` on the last day of a month, in February and across a year, by the person's zone; a date gone by.
- **Money:** a property test runs random contributions, moves and deletions, then compares `saved` with the sum of `heldIn`, and no place below 0. No balance, month, budget or figure of Home changes.
- **At once:** two `take_back` that together pass what is there leave one; two contributions that each reach the target achieve it once; a contribution beside a close and beside the purge; a move beside a transfer between the same two accounts; both halves of a move deleted at once; two creates at 49 active goals.
- **Sent again:** each write repeated, one after the other and at once; one id sent to two goals; a move with one id used before.
- **Privacy:** another person's goal, account and investment, by the path and by the body.
- **e2e:** a whole life: create, set aside from two places, move, reach the target, take the money back, close.
- **Speed:** the list for a person with 1,000 goals and 10,000 contributions, within the budget of a read.

## 7. Done when

- The cards' done-when hold. A contribution names the account or the investment that holds the money, which widens BAR-51's «always names the account».
- The app can build the Metas tab from this contract alone.

## 8. Decisions to record

- **ADR-0058, with BAR-51:** money for a goal is set aside, never moved; and goals and contributions join the records that ADR-0056 covers, which it extends and does not supersede.
- All that follows goes in BAR-51 too. **Glossary:** goal and contribution, corrected; set aside; covered.
- **Schema and design:** the tables of §3.10, and the row of goals in the design's schema.

## 9. Questions for the owner

Each states the answer this spec is written on. Merging it accepts them; a different answer changes the spec first.

1. **Where may a goal's money be?** In accounts and in investments, as the wireframe shows. The card says accounts only.
2. **When is a goal achieved?** By itself when it reaches the target, and also by hand before that.
3. **Pause a goal?** Not now. The wireframe has the option, but nothing would change while no reminder exists.
4. **What if the account holds less than what was set aside?** Barras warns, and refuses nothing. The other way, refusing to set aside more than the account has free, would be undone by the next day's expense.
5. **Does the app say how much to set aside each month?** Yes, as the wireframe shows: a division of the person's own figures, and no advice on where to put the money.
6. **What happens to a closed goal?** It is kept, and the person can read it, but not open it again. The other way is to delete it with its contributions.

## 10. Risks

- **A person expects the money to move.** The app should say, on the form, that it stays where it is.
- **What is set aside grows stale** when the person spends it and does not say so. `isCovered` is there to show it.
- **Moving the claims to the kernel** touches the code that keeps money from being recorded twice. Its tests move with it and keep their cases; only the list of kinds grows, by two.
