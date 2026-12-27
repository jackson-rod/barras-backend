# BAR-54: the plan

Date: 2026-12-26. Spec: [BAR-53](../specs/BAR-53-pro.md), §3.1 to §3.8, §3.17 and §3.18. Decision: ADR-0060.

## Rules

- **R1. Identity asks for the plan through a port, `Plans`.** `of(user)` answers the kernel's `Entitlements`, and `barras-api` bridges it to billing's use case `GetPlan`. `Account::me` takes them, so no caller can forget to ask. It is asked wherever a `Me` is made: the three sign-ins, the refresh, `GET /me`, the acceptance of a consent and the cancel of a deletion.
- **R2. A plan that cannot be read never costs a session or a code.** By the time the plan is asked for, a refresh has rotated its token and a sign-in has spent its code, so an error there could sign somebody out. Those steps go on with Lite, log a warning without saying whose, and the next refresh, 15 minutes later at most, brings the plan back: Lite deletes nothing (spec §3.1). `GET /me` and the other two, which spend nothing, answer 503 `IDENTITY_UNAVAILABLE`. The plan is read from the primary, so that a refresh right after `sync` sees Pro.
- **R3. One pure function says the plan:** `plan_of(subscriptions, now)`, in billing's domain. Each subscription that gives access counts until its end, plus 24 hours when it will renew. The one that ends last wins, and one without an end wins over all. The access token carries that end.
- **R3b. The days a store allows for a failed payment.** RevenueCat's document does not say whether the end it gives counts them. So while it says that a subscription in that state gives access, the end is at least 24 hours after the reading.
- **R3c. When a person is read again** is one pure function of the domain, `next_read(subscriptions, read_at)`, whose answer the row of `billing_customers` keeps as `next_read_at` for the hourly job: at its end for one that gives access and has one, or a week after the reading if that comes first, so that a refund or a transfer whose notice was lost costs a week and not a year; again 12 hours after a reading past that end, while it still gives access; 12 hours after the reading for one with a failed payment; a week after it for one that gives access without an end, so that no lost notice is Pro for ever; never for the rest. A reading that a notice started is read once more, an hour after it started at most, in case the notice came before RevenueCat could tell the change: the job's own reading asks for no other. One that the job could not read is put off for an hour, so that those who always fail do not fill every run.
- **R4. A reading replaces all of a person's subscriptions.** It carries the time at which it started. The step locks the row of `billing_customers` and writes nothing when that row already holds a later reading. No lock and no connection is held while RevenueCat answers.
- **R5. The subscription's row is what RevenueCat said**, not what we decided: whether it gives access, its end, whether it renews, its state, store, environment and link. `plan_of` decides on each read, so a change of the 24 hours needs no migration.
- **R6. Test purchases are dropped when they are read**, before the store, where the configuration does not take them. So is, always, one that the customer did not buy: only the ownership `purchased` counts, and one shared by a family, assigned, or in a word we do not know is dropped. An answer that leaves the ownership out is unexpected, and the reading fails.
- **R7. A state or a store that we do not know is no error.** RevenueCat says that it adds some. `gives_access` decides the plan, and the unknown is kept as `unknown`.
- **R7b. RevenueCat does not know a customer who never opened its library,** and answers 404. That is somebody without subscriptions, unless what we hold still puts them on Pro by `plan_of` when the reading starts: then the reading fails and changes nothing, since a wrong project in the configuration must not take Pro from everybody. Once that Pro has run out, the answer is taken, and so it is 14 days after the reading that found one without an end, so that nobody stays due for ever.
- **R7c. The next page is asked for by the id of the last subscription,** not by the address RevenueCat gives, so no address of an answer is ever followed. Ten pages of 100 at most. A page whose `next_page` is absent or null is the last, but a page of 100 that says nothing of another is not whole, and the reading fails.
- **R8. A notice names people in five fields:** `app_user_id`, `original_app_user_id`, `aliases`, `transferred_from` and `transferred_to`. The union of them is looked up among our random ids in one query, and each person found is read, at most 4, or the answer is 503. `TEST` and a notice about nobody of ours answer 200. The notice's id is stored last, after the readings. A repeated id answers 200 and reads nothing. Two of the same at once read twice, which is harmless by R4.
- **R8b. A reading fits in the 5 seconds of a request.** RevenueCat's client has 1.5 seconds for each attempt, two attempts, and the use case 3.5 seconds for all that one request reads; past them it answers 503 `BILLING_UNAVAILABLE`. A wait for the person's turn or for a connection comes on top, so a request may still pass the 5 seconds and answer `REQUEST_TIMEOUT`. If its reading was stored by then, what is lost is the event `entitlements.changed`, and the next refresh brings the plan. Everybody together may ask for 240 readings a minute with `sync`, beside the 20 an hour of each person, so that notices keep a share of what RevenueCat allows. A job gives each customer 20 seconds, its retries and its wait included, and starts none after 8 minutes, so that a run ends within its 10; a run of the hourly job that stops there with people still due says so in its report and logs a warning. The two jobs that ask RevenueCat share one client, at 4 requests a second: RevenueCat allows 480 a minute.
- **R8c. The random id of a customer is treated as a credential:** no log, error or `Debug` shows it.
- **R9. The webhook's signature is checked by the adapter `crypto`** through a port of billing, over the bytes as they came, before anything reads them. The door takes at most 256 KiB. Nothing of the body is logged or kept but the id and the type.
- **R10. The event is sent after the commit**, when the plan or its end changed. If Valkey is down, it is lost and logged, and the next refresh brings the plan.
- **R11. The purge leaves the random id in `billing_removals`**, alone: without the person, and without a time, which would meet that of the deletion and say whose the id was. It does so in the same transaction that deletes them, as it does with `retained_consents`. A job of `barras-ingest` asks RevenueCat to delete that customer. RevenueCat queues a deletion after its 200, so a 200 keeps the row, and the next day asks again. A 404 whose body says `resource_missing` means that it is gone, and the row goes; any other fails, and the id stays. The run logs how many it asked for and how many were gone.
- **R12. Without its configuration billing is off, whole:** no key or no signing secret is an error of configuration when the others are there. Off, `GET /subscription` still answers Lite from the database, and `customer`, `sync` and the webhook answer 503 `BILLING_UNAVAILABLE`.

## Tasks

1. Kernel and identity: the port, `Account::me`, the fakes, `GET /me` with the plan in force, the bridge that answers Lite until task 6.
2. The module `billing`, from the scaffold of `xtask`: the domain, `plan_of`, `next_read`, the ports, the use cases `GetPlan`, `GetSubscription`, `GetCustomer`, `SyncSubscription`, `HandleNotice`, `RenewSubscriptions`, `RemoveCustomers` and `PruneNotices`, with their fakes.
3. The migration, the repositories, the purge, `int_cascade`, the rights in `roles.sql` with `int_roles`.
4. RevenueCat's reader in `providers`, with a DELETE in the client. Its recordings are written from RevenueCat's document, and say so.
5. The routes and the webhook's door, which `TestClient` and `http.md` learn; the signature in `crypto`.
6. The wiring of `barras-api`: the configuration, `.env.example`, staging's compose, the limits of readings, the event `entitlements.changed` in `x-realtime`, the e2e tests of the spec's §6.
7. The jobs `renew_subscriptions`, hourly, `remove_billing_customers` and `prune_billing_notices`, daily, in `barras-ingest`.
8. The documents: the module's README, a rules file `billing.md`, the schema, which loses `plans`, the glossary.
9. One code review and one security audit of the branch; `just quality`; the pull request, which says that R2, R3b and R7b were decided after the spec was approved.

## What changed while it was built

- **A 404 counts only with the type `resource_missing` in its body,** when reading (R7b) and when deleting (R11), so that a wrong address is not taken for a customer who is gone.
- **The routes ask for `account:read` and `account:write`,** which every person has: buying is for those on Lite.
- **`barras_api` has no right on `billing_removals`,** which only the purge and its job need.
- **RevenueCat's variables are the first that a binary can go without** (R12): all or none, and one alone stops the start. Whether test purchases count may be left out too, in both binaries, which means `ignored`; production refuses `counted`.
- **Each binary has a key of its own.** `barras-api`'s only reads subscriptions; `barras-ingest`'s also writes customers, which the removal needs. A key or a secret shorter than 16 characters, or with white space around it, stops the start.
- **Nothing says that every removal of a run was gone without having been asked,** as a wrong project would answer. To know it, a row would have to keep that it was asked, which dates the deletion it came from. The counts of each run are in the log.
- **RevenueCat's address is a constant,** not a variable. A machine without a key calls nobody.
- **A retry that would not fit the time left is not waited for,** in every provider: the last real failure returns at once.
- **The renewal sends no event** (R10): `barras-ingest` may not write to a person's channel.
- **The pruning runs with billing off** (R12): a server that stops selling still forgets.

## What only the real accounts can tell

What RevenueCat answers for a customer it does not know and for a second deletion; whether the end counts the store's extra days; whether a notice can arrive before the change can be read; and whether a wrong project also answers `resource_missing`, which must be checked before the removal is switched on, since it would forget ids that were never deleted. Until then the ticket is not done.

Family Sharing stays off in App Store Connect: Pro is for who buys it (R6).

Buying in the test store of each phone waits for the accounts of Apple, Google and RevenueCat (spec §7).
