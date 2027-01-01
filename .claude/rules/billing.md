---
paths:
  - "crates/modules/billing/**"
  - "**/src/billing/**"
  - "**/src/billing.rs"
  - "**/src/revenuecat.rs"
  - "apps/api/src/{plans,plan_events}.rs"
  - "apps/ingest/src/subscriptions.rs"
  - "**/tests/**/*{billing,subscriptions}*.rs"
---

# Billing

- Pro follows the Barras account, whatever sold it: somebody is Pro while one of their subscriptions gives access. The plans live in code, with no table (ADR-0060; BAR-53 spec §3.1).
- `plan_of`, in the domain, is the one place that says a plan and its end. `subscriptions` keeps what RevenueCat said, never what we decided, so a change of the rule needs no migration. Never judge a plan in SQL (BAR-54 plan R3, R5).
- Whoever asks for a plan calls `GetPlan`, which reads the primary and never waits for RevenueCat. Identity does so through its port `Plans`, bridged in `apps/api/src/plans.rs` with 1 second of patience (`identity.md`). A job that asks for many people calls `GetPlans`, one query by the same rule (BAR-57 plan R8); it leaves out a person whose rows cannot be read, and logs how many, where `GetPlan` fails.
- A notice says that something changed, never what: nothing of its body decides anything but whom to read again. A reading replaces all of a person's subscriptions; one that started earlier than the one held writes nothing. No lock and no connection is held while RevenueCat answers (BAR-53 spec §3.4; BAR-54 plan R4).
- RevenueCat not knowing a customer, a 404 whose body says `resource_missing`, never takes Pro from somebody whom `plan_of` still puts on it: that reading fails. For a Pro without an end that lasts 14 days from the reading held (BAR-54 plan R7b).
- A state or a store we do not know is kept as `unknown`, and `gives_access` decides. An address of an answer is never followed (BAR-54 plan R7, R7c).
- **The customer's random id is a credential.** No log, error, metric or `Debug` shows it. It goes to its owner in `POST /subscription/customer`, and in the path of a request to RevenueCat, nowhere else. Of a notice, only its id and type are kept, and nothing of its body is logged (BAR-54 plan R8c, R9).
- The webhook checks the signature over the bytes as they came, before anything reads them. It answers 200 only once the readings are stored, and stores the notice's id last, so that a failure in between is tried again. A notice that names more than 4 people of ours answers 503 (BAR-54 plan R8, R9).
- A request gives RevenueCat 3.5 seconds in all, in two attempts of 1.5 at most, and then answers 503 `BILLING_UNAVAILABLE`. A wait for the person's turn or for a connection comes on top and may end in `REQUEST_TIMEOUT`: when the reading was stored by then, only the event is lost, and the next refresh brings the plan. A job gives each customer 20 seconds, its retries and its wait for the pace included, and starts none after 8 minutes. The jobs share one client, at 4 requests a second, of the 480 a minute that RevenueCat allows. `sync` takes 20 an hour from each person and 240 a minute from everybody together, so that notices keep a share (BAR-54 plan R8b).
- The jobs, of `apps/ingest/src/subscriptions.rs`: `renew_subscriptions`, every hour, reads whoever `next_read_at` says; `remove_billing_customers`, at 04:30, asks RevenueCat to delete the ids that the purge left in `billing_removals`, where a 200 only means that it will, so the row stays until a later run gets the 404; `prune_billing_notices`, at 03:45, forgets the notices of 90 days ago. A customer that cannot be read is put off for an hour, one that cannot be removed stays for the next run, and either fails the run: `SUBSCRIPTION_RENEWAL_FAILED`, `BILLING_REMOVAL_FAILED`. A renewal that stops at its 8 minutes with people still due logs a warning (BAR-54 plan R3c, R11).
- Whoever has access is read again a week after the last reading at most, and whoever a notice made us read, once more within the hour: `next_read` and `decide` (BAR-54 plan R3c).
- A plan or an end that changes sends `entitlements.changed`, without data, after the commit. The app answers it with a refresh of its session, never with a `sync`: what changed is stored already, and a reading for each event would spend RevenueCat's limit. If Valkey is down it is lost and logged. The jobs send none: `barras-ingest` may not write to a person's channel, and the next refresh brings the plan (BAR-53 spec §3.6; BAR-54 plan R10).
- Without RevenueCat's configuration billing is off, whole: `GET /subscription` still answers from the database, `customer`, `sync` and the webhook answer 503 `BILLING_UNAVAILABLE`, and only the pruning runs (`configuration.md`; BAR-54 plan R12).
- Test purchases are dropped when they are read, before the store, where the configuration ignores them. Both binaries must be given the same setting, or the hourly job undoes what a notice stored. A subscription whose ownership is not `purchased` is always dropped (BAR-53 spec §3.7; BAR-54 plan R6).
- `barras_api` has no right on `billing_removals`, and nothing in it says whose an id was. Give it no time: `account_deletions.completed_at` would match it to a person (`staging.md`; BAR-54 plan R11).
- The recordings of RevenueCat are written by hand from its document, and say so in their `origin`, until a real account can make them (BAR-54 plan).
