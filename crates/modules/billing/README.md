# billing

The module `barras-billing`: who is on Pro, until when, and how the server finds out (BAR-53 spec
§3.1 to §3.8, ADR-0060). Pro is sold in the stores through RevenueCat. A notice from RevenueCat
says that something changed, never what, so the module reads the person's subscriptions again and
keeps what that reading says. Nothing here is wired yet: BAR-54's next tasks bring the adapters.

## What decides

Each is one pure function of the domain:

- `plan::plan_of`: the plan and its end, from the last reading. A subscription that gives access
  counts until its end, plus 24 hours when it will renew; with a failed payment, for at least 24
  hours after the reading. The one that ends last wins, and one without an end wins over all.
- `next_read::next_read`: when the hourly job reads the person again.
- `reading::decide`: what the store does with a new reading. One that started earlier than the one
  held changes nothing. A customer whom RevenueCat does not know has no subscriptions, unless the
  one held still puts them on Pro: then the reading fails.
- `summary::summary_of`: what a person is told, of the subscription that gives them Pro, or else of
  one whose payment failed.

## Routes

None yet.

## Use cases

| Use case | What it does |
| --- | --- |
| `GetPlan` | The plan of a person and its end, from what is held; it never waits for RevenueCat |
| `GetSubscription` | What a person is told of their subscription, from what is held |
| `GetCustomer` | The random id by which RevenueCat knows a person, made the first time |
| `SyncSubscription` | Reads a person at once, at most 20 times an hour, and answers their subscription |
| `HandleNotice` | Checks a notice's signature over its bytes, reads everybody it names, at most 4, and keeps its id last |
| `RenewSubscriptions` | Hourly: reads those whose `next_read_at` has passed, for 8 minutes at most |
| `RemoveCustomers` | Daily: deletes at RevenueCat whoever deleted their account, then forgets their id |
| `PruneNotices` | Daily: forgets the notices older than 90 days |

`CustomerReader` is the reading that `SyncSubscription`, `HandleNotice` and `RenewSubscriptions` share: it drops the test purchases where they
do not count, keeps the rest, and says whether the plan changed. `SyncSubscription` and
`HandleNotice` then send the event; the job sends none.

`BillingSwitch::Off`, for a server without billing's configuration, makes `GetCustomer`,
`SyncSubscription` and `HandleNotice` unavailable. `GetPlan` and `GetSubscription` still answer.

A module has no timer. The use cases of a request share 3.5 seconds, measured on the clock, and hand
each reading the time that is left; `SubscriptionSource` must give up when it has passed.

## Ports

| Port | Methods | Role |
| --- | --- | --- |
| `SubscriptionStore` | `reading`, `customer`, `keep_customer`, `named`, `keep`, `due` | The customers and the last reading of each |
| `NoticeStore` | `is_handled`, `keep`, `prune` | The id and the type of each notice handled |
| `RemovalStore` | `pending`, `forget` | The random ids to delete at RevenueCat, which the purge of an account leaves |
| `SubscriptionSource` | `read` | Reads a customer at RevenueCat |
| `CustomerRemover` | `remove` | Deletes a customer at RevenueCat |
| `NoticeSignatures` | `check` | Tells RevenueCat's notices from forged ones |
| `PlanEvents` | `plan_changed` | Sends `entitlements.changed` to a person; it has no answer |
| `SyncLimit` | `sync` | How often a person may ask for a reading |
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

None yet. It will own `billing_customers`, `subscriptions`, `subscription_events` and
`billing_removals`.
