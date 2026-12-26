# BAR-54: the plan

Date: 2026-12-26. Spec: [BAR-53](../specs/BAR-53-pro.md), §3.1 to §3.8, §3.17 and §3.18. Decision: ADR-0060.

## Rules

- **R1. Identity asks for the plan through a port, `Plans`.** `of(user)` answers the kernel's `Entitlements`, and `barras-api` bridges it to billing's use case `GetPlan`. `Account::me` takes them, so no caller can forget to ask. It is asked wherever a `Me` is made: the three sign-ins, the refresh, `GET /me`, the acceptance of a consent and the cancel of a deletion.
- **R2. A plan that cannot be read is an error, never Lite.** The answer is 503 `IDENTITY_UNAVAILABLE`: a Pro person must not lose what they paid for because a query failed. A refresh has rotated its token by then, and the grace of a rotation lets the app send it again.
- **R3. One pure function says the plan:** `plan_of(subscriptions, now)`, in billing's domain. Each subscription that gives access counts until its end, plus 24 hours when it will renew. The one that ends last wins, and one without an end wins over all. The access token carries that end.
- **R3b. The days a store allows for a failed payment.** RevenueCat's document does not say whether the end it gives counts them. So while it says that a subscription in that state gives access, the end is at least 24 hours after the reading, and the hourly job reads it again before then.
- **R4. A reading replaces all of a person's subscriptions.** It carries the time at which it started. The step locks the row of `billing_customers` and writes nothing when that row already holds a later reading. No lock and no connection is held while RevenueCat answers.
- **R5. The subscription's row is what RevenueCat said**, not what we decided: whether it gives access, its end, whether it renews, its state, store, environment and link. `plan_of` decides on each read, so a change of the 24 hours needs no migration.
- **R6. Test purchases are dropped when they are read**, before the store, where the configuration does not take them.
- **R7. A state or a store that we do not know is no error.** RevenueCat says that it adds some. `gives_access` decides the plan, and the unknown is kept as `unknown`.
- **R7b. RevenueCat does not know a customer who never opened its library,** and answers 404. That is somebody without subscriptions, unless we hold one of theirs that gives access: then the reading fails and changes nothing, since a wrong project in the configuration must not take Pro from everybody.
- **R7c. The next page is asked for by the id of the last subscription,** not by the address RevenueCat gives, so no address of an answer is ever followed. Ten pages of 100 at most.
- **R8. The webhook stores the notice's id last**, after the readings of everybody it names. A repeated id answers 200 and reads nothing. Two of the same at once read twice, which is harmless by R4.
- **R9. The webhook's signature is checked by the adapter `crypto`** through a port of billing, over the bytes as they came, before anything reads them. The door takes at most 256 KiB. Nothing of the body is logged or kept but the id and the type.
- **R10. The event is sent after the commit**, when the plan or its end changed. If Valkey is down, it is lost and logged, and the next refresh brings the plan.
- **R11. The purge leaves the random id in `billing_removals`**, in its own transaction, without the person. A job of `barras-ingest` deletes that customer at RevenueCat and then the row.
- **R12. Without its configuration billing is off, whole:** no key or no signing secret is an error of configuration when the others are there. Off, `GET /subscription` still answers Lite from the database, and `customer`, `sync` and the webhook answer 503 `BILLING_UNAVAILABLE`.

## Tasks

1. Kernel and identity: the port, `Account::me`, the fakes, the bridge that answers Lite until task 6.
2. The module `billing`: the domain, `plan_of`, the ports, the use cases `GetPlan`, `GetSubscription`, `GetCustomer`, `SyncSubscription`, `HandleNotice`, `RenewSubscriptions` and `RemoveCustomers`, with their fakes.
3. The migration, the repositories, the purge, `int_cascade`, the rights in `roles.sql`.
4. RevenueCat's reader in `providers`, with a DELETE in the client, against recorded answers.
5. The routes and the webhook's door; the signature in `crypto`.
6. The wiring of `barras-api`: the configuration, the limit of 20 readings an hour, the event, the e2e tests of the spec's §6.
7. The jobs `renew_subscriptions`, hourly, and `remove_billing_customers`, daily, in `barras-ingest`.
8. The documents: the module's README, a rules file `billing.md`, the schema, the glossary, the row of BAR-120 in the work plan.
9. One code review and one security audit of the branch; `just quality`; the pull request.

Buying in the test store of each phone waits for the accounts of Apple, Google and RevenueCat (spec §7).
