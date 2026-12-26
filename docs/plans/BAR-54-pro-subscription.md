# BAR-54: the plan

Date: 2026-12-26. Spec: [BAR-53](../specs/BAR-53-pro.md), §3.1 to §3.8, §3.17 and §3.18. Decision: ADR-0060.

## Rules

- **R1. Identity asks for the plan through a port, `Plans`.** `of(user)` answers the kernel's `Entitlements`, and `barras-api` bridges it to billing's use case `GetPlan`. `Account::me` takes them, so no caller can forget to ask. It is asked wherever a `Me` is made: the three sign-ins, the refresh, `GET /me`, the acceptance of a consent and the cancel of a deletion.
- **R2. A plan that cannot be read never costs a session or a code.** By the time the plan is asked for, a refresh has rotated its token and a sign-in has spent its code, so an error there could sign somebody out. Those steps go on with Lite, log a warning without saying whose, and the next refresh, 15 minutes later at most, brings the plan back: Lite deletes nothing (spec §3.1). `GET /me` and the other two, which spend nothing, answer 503 `IDENTITY_UNAVAILABLE`. The plan is read from the primary, so that a refresh right after `sync` sees Pro.
- **R3. One pure function says the plan:** `plan_of(subscriptions, now)`, in billing's domain. Each subscription that gives access counts until its end, plus 24 hours when it will renew. The one that ends last wins, and one without an end wins over all. The access token carries that end.
- **R3b. The days a store allows for a failed payment.** RevenueCat's document does not say whether the end it gives counts them. So while it says that a subscription in that state gives access, the end is at least 24 hours after the reading.
- **R3c. When a person is read again** is one pure function of the domain, `next_read(subscriptions, read_at)`, whose answer the row of `billing_customers` keeps as `next_read_at` for the hourly job: at its end for one that gives access and has one, and again 12 hours after a reading past that end, while it still gives access; 12 hours after the reading for one with a failed payment; a week after it for one that gives access without an end, so that no lost notice is Pro for ever; never for the rest.
- **R4. A reading replaces all of a person's subscriptions.** It carries the time at which it started. The step locks the row of `billing_customers` and writes nothing when that row already holds a later reading. No lock and no connection is held while RevenueCat answers.
- **R5. The subscription's row is what RevenueCat said**, not what we decided: whether it gives access, its end, whether it renews, its state, store, environment and link. `plan_of` decides on each read, so a change of the 24 hours needs no migration.
- **R6. Test purchases are dropped when they are read**, before the store, where the configuration does not take them.
- **R7. A state or a store that we do not know is no error.** RevenueCat says that it adds some. `gives_access` decides the plan, and the unknown is kept as `unknown`.
- **R7b. RevenueCat does not know a customer who never opened its library,** and answers 404. That is somebody without subscriptions, unless what we hold still puts them on Pro by `plan_of` when the reading starts: then the reading fails and changes nothing, since a wrong project in the configuration must not take Pro from everybody. Once that Pro has run out, the answer is taken, so that nobody stays due for ever.
- **R7c. The next page is asked for by the id of the last subscription,** not by the address RevenueCat gives, so no address of an answer is ever followed. Ten pages of 100 at most.
- **R8. A notice names people in five fields:** `app_user_id`, `original_app_user_id`, `aliases`, `transferred_from` and `transferred_to`. The union of them is looked up among our random ids in one query, and each person found is read, at most 4, or the answer is 503. `TEST` and a notice about nobody of ours answer 200. The notice's id is stored last, after the readings. A repeated id answers 200 and reads nothing. Two of the same at once read twice, which is harmless by R4.
- **R8b. A reading fits in the 5 seconds of a request.** RevenueCat's client has 1.5 seconds for each attempt, two attempts, and the use case 3.5 seconds for all that one request reads; past them it answers 503 `BILLING_UNAVAILABLE`, never `REQUEST_TIMEOUT`. A job gives each customer 20 seconds, its retries and its wait included, and starts none after 8 minutes, so that a run ends within its 10. The two jobs that ask RevenueCat share one client, at 4 requests a second: RevenueCat allows 480 a minute.
- **R8c. The random id of a customer is treated as a credential:** no log, error or `Debug` shows it.
- **R9. The webhook's signature is checked by the adapter `crypto`** through a port of billing, over the bytes as they came, before anything reads them. The door takes at most 256 KiB. Nothing of the body is logged or kept but the id and the type.
- **R10. The event is sent after the commit**, when the plan or its end changed. If Valkey is down, it is lost and logged, and the next refresh brings the plan.
- **R11. The purge leaves the random id in `billing_removals`**, without the person, in the same transaction that deletes them, as it does with `retained_consents`. A job of `barras-ingest` deletes that customer at RevenueCat and then the row. A 404 there whose body says `resource_missing` means that it is gone; any other fails, and the id stays for the next day.
- **R12. Without its configuration billing is off, whole:** no key or no signing secret is an error of configuration when the others are there. Off, `GET /subscription` still answers Lite from the database, and `customer`, `sync` and the webhook answer 503 `BILLING_UNAVAILABLE`.

## Tasks

1. Kernel and identity: the port, `Account::me`, the fakes, `GET /me` with the plan in force, the bridge that answers Lite until task 6.
2. The module `billing`, from the scaffold of `xtask`: the domain, `plan_of`, `next_read`, the ports, the use cases `GetPlan`, `GetSubscription`, `GetCustomer`, `SyncSubscription`, `HandleNotice`, `RenewSubscriptions`, `RemoveCustomers` and `PruneNotices`, with their fakes.
3. The migration, the repositories, the purge, `int_cascade`, the rights in `roles.sql` with `int_roles`.
4. RevenueCat's reader in `providers`, with a DELETE in the client. Its recordings are written from RevenueCat's document, and say so.
5. The routes and the webhook's door, which `TestClient` and `http.md` learn; the signature in `crypto`.
6. The wiring of `barras-api`: the configuration, `.env.example`, staging's compose, the limit of 20 readings an hour, the event `entitlements.changed` in `x-realtime`, the e2e tests of the spec's §6.
7. The jobs `renew_subscriptions`, hourly, `remove_billing_customers` and `prune_billing_notices`, daily, in `barras-ingest`.
8. The documents: the module's README, a rules file `billing.md`, the schema, which loses `plans`, the glossary.
9. One code review and one security audit of the branch; `just quality`; the pull request, which says that R2, R3b and R7b were decided after the spec was approved.

## What changed while it was built

- **A 404 counts only with the type `resource_missing` in its body,** when reading (R7b) and when deleting (R11), so that a wrong address is not taken for a customer who is gone.
- **The routes ask for `account:read` and `account:write`,** which every person has: buying is for those on Lite.
- **`barras_api` has no right on `billing_removals`,** which only the purge and its job need.
- **RevenueCat's variables are the first that a binary can go without** (R12): all or none, and one alone stops the start. Whether test purchases count is always required, in both binaries, and production refuses `counted`.
- **RevenueCat's address is a constant,** not a variable. A machine without a key calls nobody.
- **A retry that would not fit the time left is not waited for,** in every provider: the last real failure returns at once.
- **The renewal sends no event** (R10): `barras-ingest` may not write to a person's channel.
- **The pruning runs with billing off** (R12): a server that stops selling still forgets.

## What only the real accounts can tell

What RevenueCat answers for a customer it does not know and for a second deletion; whether the end counts the store's extra days; whether a notice can arrive before the change can be read. Until then the ticket is not done.

Buying in the test store of each phone waits for the accounts of Apple, Google and RevenueCat (spec §7).
