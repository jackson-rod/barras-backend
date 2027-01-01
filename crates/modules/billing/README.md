# billing

The module `barras-billing`: who is on Pro, until when, and how the server finds out (BAR-53 spec
§3.1 to §3.8, ADR-0060). Pro is sold in the stores through RevenueCat. A notice from RevenueCat
says that something changed, never what, so the module reads the person's subscriptions again and
keeps what that reading says. The rules of the area are in `.claude/rules/billing.md`.

## What decides

Each is one pure function of the domain:

- `plan::plan_of`: the plan and its end, from the last reading. A subscription that gives access
  counts until its end, plus 24 hours when it will renew; with a failed payment, for at least 24
  hours after the reading. The one that ends last wins, and one without an end wins over all.
- `next_read::next_read`: when the hourly job reads the person again, within a week for one who has
  access.
- `reading::decide`: what the store does with a new reading. One that started earlier than the one
  held changes nothing. A customer whom RevenueCat does not know has no subscriptions, unless the
  one held still puts them on Pro: then the reading fails, for 14 days where that Pro has no end.
  What a notice made us read is read again an hour later at most.
- `summary::summary_of`: what a person is told, of the subscription that gives them Pro, or else of
  one whose payment failed.

## Routes

In the HTTP adapter's `src/billing/`, under `account:read` for the `GET` and `account:write` for the
rest, on Lite too:

- `GET /api/v1/subscription`: the plan and its end, the state, when it renews or ends, the store and
  its link to manage it.
- `POST /api/v1/subscription/customer`: the id with which the app sets up RevenueCat.
- `POST /api/v1/subscription/sync`: reads the person again, and answers as the `GET` does.
- `POST /api/v1/webhooks/revenuecat`: RevenueCat's notices, by a door of its own, without a session
  and out of `openapi.json`.

## Jobs

In `apps/ingest/src/subscriptions.rs`, as `barras_ingest`:

| Job | When | Without RevenueCat's configuration |
| --- | --- | --- |
| `renew_subscriptions` | every hour | does not run |
| `remove_billing_customers` | every day at 04:30 in Bogotá | does not run |
| `prune_billing_notices` | every day at 03:45 in Bogotá | runs |

## Use cases

| Use case | What it does |
| --- | --- |
| `GetPlan` | The plan of a person and its end, from what is held; it never waits for RevenueCat |
| `GetPlans` | The plan of each of many people, in one query, for the job that fires the price alerts; one whose subscriptions cannot be read is left out |
| `GetSubscription` | What a person is told of their subscription, from what is held |
| `GetCustomer` | The random id by which RevenueCat knows a person, made the first time |
| `SyncSubscription` | Reads a person at once, at most 20 times an hour and 240 a minute for everybody, and answers their subscription |
| `HandleNotice` | Checks a notice's signature over its bytes, reads everybody it names, at most 4, and keeps its id last |
| `RenewSubscriptions` | Hourly: reads those whose `next_read_at` has passed, for 8 minutes at most, and puts off for an hour whoever could not be read |
| `RemoveCustomers` | Daily: asks RevenueCat to delete whoever deleted their account, and forgets the id of each one it no longer knows |
| `PruneNotices` | Daily: forgets the notices older than 90 days |

`CustomerReader` is the reading that `SyncSubscription`, `HandleNotice` and `RenewSubscriptions`
share: it drops the test purchases where they do not count, keeps the rest, and says whether the plan
changed. `SyncSubscription` and `HandleNotice` then send the event; the job sends none.

`BillingSwitch::Off`, for a server without billing's configuration, makes `GetCustomer`,
`SyncSubscription` and `HandleNotice` unavailable. `GetPlan`, `GetPlans` and `GetSubscription` still answer.

A module has no timer. The use cases of a request share 3.5 seconds, measured on the clock, and hand
each reading the time that is left; `SubscriptionSource` must give up when it has passed.

## Ports

| Port | Methods | Role |
| --- | --- | --- |
| `SubscriptionStore` | `reading`, `readings`, `customer`, `keep_customer`, `named`, `keep`, `due`, `postpone` | The customers and the last reading of each |
| `NoticeStore` | `is_handled`, `keep`, `prune` | The id and the type of each notice handled |
| `RemovalStore` | `pending`, `forget` | The random ids to delete at RevenueCat, which the purge of an account leaves |
| `SubscriptionSource` | `read` | Reads a customer at RevenueCat |
| `CustomerRemover` | `remove` | Asks RevenueCat to delete a customer, and says whether it still knew them |
| `NoticeSignatures` | `check` | Tells RevenueCat's notices from forged ones |
| `PlanEvents` | `plan_changed` | Sends `entitlements.changed` to a person; it has no answer |
| `SyncLimit` | `sync` | How often a person, and everybody together, may ask for a reading |
| `CustomerIds` | `draw` | The operating system's random source |

## Errors

| Code | Kind | When |
| --- | --- | --- |
| `BILLING_UNAVAILABLE` | unavailable | A port did not answer, or not in time; RevenueCat's answer cannot be believed; or billing is off |
| `RATE_LIMITED` | rate limited | More readings than the limit allows |
| `NOTICE_SIGNATURE_INVALID` | unauthenticated | A notice whose signature is missing, wrong or too old |

The random id of a customer is treated as a credential: its `Debug` hides it, it has no `Display`,
and no error holds it.

## Tables

`billing_customers`, `subscriptions`, `subscription_events` and `billing_removals`, as the
[schema](../../../docs/schema/barras-schema.md#billing) says. A person's rows go with them, and the
purge leaves their random id in `billing_removals`.
