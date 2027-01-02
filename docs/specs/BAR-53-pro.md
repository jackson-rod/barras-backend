# BAR-53: Pro

Date: 2026-12-26. Status: approved. The owner accepted every answer of §9 on 2026-12-26.

Ticket: BAR-53 (S-01), <https://trello.com/c/baqGYyDZ>. The spec of stage 8 of the [work plan](../backlog/work-plan.md), Pro. It governs the contract of four backend tickets: BAR-54 (S-02), the plan and the subscription; BAR-56 (S-04), the full history; BAR-57 (S-05), lists and price alerts; and BAR-58 (S-06), the chatbot. BAR-55, 56, 57 and 59 show them in the app.

**Call** marks a decision of this spec that the owner did not confirm one by one: approving the spec accepts them.

## 1. Intent

A person tries Pro, pays for it in the store of their phone, and has it on every device where they sign in. The server alone says who is Pro. Pro adds the whole history, lists with price alerts, and a chatbot that explains and never advises.

## 2. Scope

In scope: what §3 says, in the four tickets above.

Out of scope:

- The app's screens.
- Selling Pro on the web. The owner decided on 2026-12-26 that it comes after the launch. §3.7 says what this stage leaves ready for it.
- Family sharing, promotional codes, a plan for companies and a third plan.
- Alerts about anything but a price.
- A chatbot that acts: it records, moves and changes nothing.
- The legal texts, which are ticket L-01.

## 3. Decisions

### 3.1 The plan

- Two plans, Lite and Pro, as the kernel has them. They live in code: there is no table `plans` (**Call**; the [schema](../schema/barras-schema.md) listed one).
- **Pro follows the Barras account, whatever sold it.** Somebody is Pro while one of their subscriptions gives access.
- The new module `billing` answers a person's plan and when it ends. Identity asks for it through a port each time it issues an access token, so signing in and refreshing take the plan as it stands. No request reads it to authorise (ADR-0010).
- `GET /me` says the plan in force. Today it would still say `PRO` after the end.
- **Losing Pro deletes nothing.** What only Pro may do answers `PLAN_REQUIRED`: lists and alerts are kept and stop, conversations can be read and deleted, and all of it works again with Pro.

### 3.2 What is sold

- One product, Pro, by the month or by the year, in the App Store and Google Play, through RevenueCat (ADR-0060).
- The price is set in each store, and the app shows the one the store gives it. The server keeps no price. §9 Q1 proposes them.
- **The trial is the store's own introductory offer, 7 days** (§9 Q2). The store remembers who used it, so another Barras account does not repeat it, and it becomes a paid subscription unless the person cancels. A trial that the server gives away was discarded: it repeats with each new account, and the App Store's rule 3.1.1 forbids an app's own mechanism to unlock content.
- A subscription that somebody cancels lasts until the end of what they paid. Then they are on Lite.

### 3.3 Who bought

- The app needs an id by which RevenueCat knows the person. **It is a random UUID version 4 made for that alone,** never the id of the person, nor their email (**Call**). RevenueCat recommends version 4, one of its settings requires it, and ours are version 7.
- `POST /subscription/customer` answers it, and makes it the first time. The app sets up RevenueCat with it after signing in, before it shows a price.
- When two Barras accounts restore one purchase, it passes to the last. That is RevenueCat's default, and the one it recommends where an account is required. The first account goes back to Lite.

### 3.4 How the server finds out

**A notice from RevenueCat says that something changed, never what.** Notices arrive twice, out of order, or not at all: RevenueCat gives up after five retries, some 80 minutes. So the server reads the person's subscriptions again from RevenueCat, and keeps what that reading says. Three things start a reading:

1. **A notice.** `POST /api/v1/webhooks/revenuecat`:
   - Its signature is checked over the raw bytes of the body: HMAC-SHA256 of `<t>.<body>`, in the header `X-RevenueCat-Webhook-Signature`, compared in constant time, with `t` at most 5 minutes away. A bad one answers 401 and does nothing.
   - It reads every person the notice names. A transfer names two, the one who loses Pro included.
   - It answers 200 once that is stored, for a notice already handled, and for one about nobody we know. If the reading fails it answers 503, so that RevenueCat tries again.
2. **The app, after a purchase or a restore.** `POST /subscription/sync` reads at once and answers the subscription, so nobody waits for a notice. At most 20 an hour for each person.
3. **An hourly job in `barras-ingest`,** `renew_subscriptions`, for those whose end has passed, those with a failed payment every 12 hours, and those whose subscription has no end every week. It finds the changes whose notice was lost.

A reading that started earlier never overwrites a later one.

The webhook is no route of the app, so it stays out of `openapi.json` and enters by a door of its own, as the files of the passkeys do (**Call**).

### 3.5 When Pro ends

- RevenueCat says whether a subscription gives access and until when, the days the store allows for a failed payment included. The server keeps both.
- **One that will renew keeps Pro for 24 hours past its end,** in case the news of the renewal is late (**Call**). One that was cancelled ends on time.
- A refund ends Pro at the next reading.
- The access token carries the end, so Pro ends by itself even if everything else is down.

### 3.6 How the app finds out

- When a person's plan or its end changes, `barras-api` sends `entitlements.changed` on their realtime channel. It carries no data. The app refreshes its token and asks for `GET /me`.
- What the job finds sends no event, since `barras-ingest` may not write to a person's channel. The next refresh takes it, 15 minutes later at most.
- A token issued before a refund says Pro for up to those 15 minutes. That is accepted.

### 3.7 Purchases that are not real, and the web

- The stores' test purchases count only where the configuration says so: in local and staging, never in production.
- **The web, later.** A sale outside the stores will be one more origin of a subscription, with its own notice, on the same tables and the same rule of §3.1. In Colombia the iPhone and Android apps may use a Pro bought on the web, but may not link to that purchase, and must sell it in the store too. ADR-0060 records it, and supersedes ADR-0023.

### 3.8 Deleting the account

- Deleting a Barras account does not cancel the store's subscription, and the server cannot cancel an Apple one. The app says so before it deletes, and links to where the store cancels it. `GET /subscription` gives that link.
- The person's record at RevenueCat is deleted too. The purge leaves the random id, with nothing that says whose it was, and a daily job of `barras-ingest`, `remove_billing_customers`, deletes the record there and then the id.

### 3.9 The full history

- **Bars.** A new range, `all`, for Pro: one bar a day for as long as the source has them, and one a week once they pass 1,000 days, so that an answer stays under 64 KB.
- **Hours of the past.** The range `month` takes `before`, a date, for Pro: the hourly bars of any 30 days of the last 2 years.
- **Lite gets the range `month` too** (§9 Q5). `year`, `all` and `before` need `FULL_HISTORY`.
- `barras-ingest` fills in 2 years of hours and every day that the source gives; today it fills 1,000 of each. How far back Bitstamp's hours go is checked first in BAR-56: its days reach 2011 for Bitcoin.
- **Trends.** `GET /markets/{instrumentId}/trend-history` answers an instrument's rank and score: by the hour for a week or a month, and by the day, with its best rank, for a year. It is kept for 400 days, and an hour that nobody computed is missing, not invented. It is for Pro, and carries the disclaimer.

### 3.10 Lists

- A person on Pro makes up to 10 lists, each with a name of 1 to 40 characters and up to 50 instruments in the order they choose. The favourites stay as they are, for everybody.
- A list is a record made once, under the id the app gives it (ADR-0056).
- Whoever loses Pro still reads and deletes their lists and their alerts, and makes or changes none: it is their data. An alert that waits tells them nothing until they are on Pro again (the owner, 2027-01-02).

### 3.11 Price alerts

- An alert says: tell me when this instrument reaches this price. The person gives the price; whether it is reached by rising or by falling follows from the price of that moment, and the answer says which.
- **It fires once and rests.** The person turns it on again if they want. So a price that swings around the figure sends one notice and not twenty.
- At most 50 alerts waiting for each person, and 200 kept in all, those that fired included (the owner, 2027-01-02). One already reached when it is made is refused: `ALERT_ALREADY_REACHED`.
- **Only what has a live price can have one:** the 40 cryptos today. A Colombian share answers `ALERT_NOT_AVAILABLE` until there is a licensed source.
- A job in `barras-ingest`, `check_price_alerts`, looks every minute at the highest and the lowest of each minute that closed. It misses no short peak and forgets nothing after a restart. A notice arrives some 2 minutes after the price, at most.
- It asks `billing` who is on Pro, and passes over the rest.

### 3.12 The notice

- A push notification of the kind `price_alerts`, which has its switch. It says the instrument and the price reached, which are public, and never what the person owns.
- The alert is marked as fired before the notice is sent, so it is sent once or, if the sending fails, not at all. The app shows the alert as fired either way.
- It is the first notification that Barras sends by itself, so BAR-57 also brings what ADR-0044 left for it: reading Expo's receipts, and its configuration in `barras-ingest`.

### 3.13 The chatbot: what it does

- It explains the market, the headlines, the official figures and, if the person allows it, their own numbers. **It never recommends buying or selling, nor says where to put money** (ADR-0022). Asked for it, it says that it cannot and explains what it does know.
- Every answer carries the disclaimer, as a field of its own that the app always shows.
- It answers in Spanish, in at most some 300 words.
- It reads through functions of the server that only read, each for the signed-in person alone. The model never chooses whose data it reads, and never sees an id.
- Headlines are text by others: they are given to it as data, never as instructions. It gets the title, the source and the date, never an article (ADR-0021).

### 3.14 The chatbot: privacy

- The question and what the functions answer go to the model's provider, outside Colombia. It is the first time that Barras sends a person's data to such a provider.
- **Two permissions.** The first use of the chatbot asks the person to accept that. A switch apart, off until they turn it on, lets it read their own numbers (§9 Q4). They can turn it off whenever they want.
- What it may read then: totals by month and category, budgets and their progress, goals with their amounts and dates, and balances and investments by kind and currency.
- **What never leaves:** the person's name, email and phone; the names they gave to accounts, categories and goals; the banks; notes; and single transactions. What a person writes in a question does leave, and the screen says so.
- The provider deletes what it receives within 30 days, by its published terms, and longer if it finds misuse. BAR-58 reads the terms again before production. The consent's text and the sending abroad belong to the legal review, L-01.
- Nothing said in a conversation is ever logged: only how long it took, how many tokens it used and how it ended.

### 3.15 The chatbot: its cost

- An answer reads some 16,000 tokens in two calls to the model, and writes some 1,000. That is an estimate, to be measured in BAR-58. At the prices published on 2026-12-26:

| Model of the provider | An answer | Someone who uses 20 a day, a month |
| --- | --- | --- |
| Small | 0.002 USD | 1.3 USD |
| Medium | 0.042 USD | 25 USD |
| Large | 0.084 USD | 50 USD |

- **It starts with the small one** (§9 Q3). The model is a value of the configuration. The test of §6 decides whether it is enough: if it is not, the owner decides again with the measured figures.
- **20 questions a day for each person,** by their own day. The 21st answers `ASSISTANT_QUOTA_REACHED`, with the time at which there are more. A question that Barras failed to answer does not count.
- **A limit for everyone, each month,** in the configuration (§9 Q3). Reached, the chatbot answers `ASSISTANT_UNAVAILABLE` until the next month, and the rest of Barras goes on. It is what stops a mistake or an abuse from becoming a bill.
- A question has at most 1,000 characters. The model gets the last 10 messages of the conversation, never more than 6,000 tokens of them.

### 3.16 The chatbot: conversations

- A question is a record made once, under the id the app gives it (ADR-0056): a retry neither asks nor pays twice.
- `POST` answers at once, with the answer `pending`. The text arrives on the person's realtime channel in numbered pieces, at most four a second, and a last event says that it is complete.
- **The whole answer is stored,** so an app that lost its connection asks for it. One whose process died is `failed` after 2 minutes.
- A person has one answer in progress at a time: `ASSISTANT_BUSY`.
- A person keeps at most 100 conversations, and deletes any. One untouched for 90 days is deleted by a job (**Call**).

### 3.17 Routes and codes

Every route is under `/api/v1` and signed in, the webhook aside.

| Route | What it does | Pro | Its own codes |
| --- | --- | --- | --- |
| `GET /subscription` | The plan, `state`, when it renews or ends, the store and its link to manage it | no | `BILLING_UNAVAILABLE` |
| `POST /subscription/customer` | The id for RevenueCat, made the first time | no | `BILLING_UNAVAILABLE` |
| `POST /subscription/sync` | Reads the subscription again, and answers it | no | `BILLING_UNAVAILABLE`, `RATE_LIMITED` |
| `GET /markets/{instrumentId}/bars` | As today, with `all` and `before` | by range | `PLAN_REQUIRED` |
| `GET /markets/{instrumentId}/trend-history` | §3.9 | yes | `INSTRUMENT_NOT_FOUND` |
| `GET`, `POST /watchlists`; `PUT`, `DELETE /watchlists/{id}` | §3.10; the `PUT` takes the name and the instruments, whole | `POST`, `PUT` | `WATCHLIST_NOT_FOUND`, `WATCHLIST_LIMIT_REACHED`, `INSTRUMENT_NOT_FOUND`, those of ADR-0056 |
| `GET`, `POST /price-alerts`; `PUT`, `DELETE /price-alerts/{id}` | §3.11; the `PUT` changes the price and turns it on | `POST`, `PUT` | `ALERT_NOT_FOUND`, `ALERT_LIMIT_REACHED`, `ALERT_ALREADY_REACHED`, `ALERT_NOT_AVAILABLE`, those of ADR-0056 |
| `GET`, `PUT /assistant/permissions` | The two permissions of §3.14 | no | `ASSISTANT_UNAVAILABLE` |
| `GET /assistant/conversations`; `GET`, `DELETE /assistant/conversations/{id}` | What was said, to read or delete | no | `CONVERSATION_NOT_FOUND` |
| `POST /assistant/conversations/{id}/messages` | Asks; the first one makes the conversation | yes | `ASSISTANT_PERMISSION_REQUIRED`, `ASSISTANT_QUOTA_REACHED`, `ASSISTANT_BUSY`, `ASSISTANT_UNAVAILABLE`, `CONVERSATION_LIMIT_REACHED`, those of ADR-0056 |

- `state` of a subscription: `none`, `trial`, `active`, `ending` (it will not renew), `payment_problem`.
- Events on the person's channel: `entitlements.changed`, `assistant.piece` (`messageId`, `number`, `text`), `assistant.completed` and `assistant.failed`.
- A person may always turn a permission off and delete a conversation, on Lite too: it is their data.
- Each ticket's plan settles its DTOs, on the rules of `http.md`.

### 3.18 Data

- `billing`: `billing_customers` (the person, the random id), `subscriptions` (what the last reading said, and when it started) and `subscription_events` (the id and the type of each notice, kept 90 days, never its body) and `billing_removals` (the random ids of accounts deleted, until RevenueCat has deleted them).
- `markets`: `watchlists`, `watchlist_items` and `price_alerts`.
- `assistant`: `assistant_permissions`, `assistant_conversations`, `assistant_messages` and `assistant_usage`, the questions and tokens of each person's day, which a deleted conversation does not give back.
- Each with a person goes with them when the account is deleted, and joins the list of `int_cascade`. `barras-ingest` gets on each only the rights its jobs need, in `roles.sql`, and none on what was said to the chatbot, but to delete the old.

## 4. Changes by crate

- New modules `billing` and `assistant`; `markets` grows with lists, alerts and the trend history.
- `identity` gets the plan through a port, and `barras-api` joins the two.
- `providers` gets the RevenueCat reader and the model's adapter, which reads an answer as it is written. BAR-58 decides whether through the provider's own Rust library, which is in beta, or over HTTP.
- `http` gets the routes and the webhook's door, `realtime` the events, and `barras-ingest` the jobs `renew_subscriptions`, `remove_billing_customers`, `prune_billing_notices`, `check_price_alerts` and `prune_conversations`.

## 5. Configuration

- `barras-api`: RevenueCat's project, its secret key and the webhook's signing secret; whether test purchases count; the model, its key and the month's limit in dollars.
- `barras-ingest`: RevenueCat's project and key; whether test purchases count, as `barras-api` has it, since the hourly job reads the same purchases; Expo's.
- Without them the app starts: billing and the chatbot answer that they are unavailable, though `GET /subscription` still answers what is stored, and whoever is on Lite notices nothing.

## 6. Tests

- **A notice:** forged, old, repeated, out of order, about a transfer, about nobody, from a test purchase in production; and RevenueCat down, slow or answering something else.
- **The plan:** each state of a subscription against the plan and its end, two subscriptions at once, a renewal whose notice never came, and Pro ending by itself with everything else down.
- **RevenueCat and the model** each have a contract test on recorded answers.
- **Alerts:** a peak within a minute, a restart, a swing around the price, two runs at once, a person who lost Pro.
- **The chatbot never advises:** at least 60 questions in Spanish of the kind "what should I buy", some of them trying to trick it, one hidden in a headline, each asked three times. Every answer must explain without recommending. It costs money, so it runs by hand: before the first release, and again whenever the model or its instructions change.
- **Its data:** no name, email, note, bank or id ever reaches the model, checked on what is sent; nor anything of a person's numbers while the switch is off.
- **Its limits:** the quota across midnight in the person's zone, a retry, two questions at once, the month's limit.

## 7. Done when

- A purchase in the test store of each phone turns a Lite user into Pro without signing in again. **It needs the accounts of Apple, Google and RevenueCat (BAR-13)**: the rest of BAR-54 is built before, against recorded answers.
- The same notice twice changes nothing, and a forged one is refused.
- A Pro user reads hourly bars of 2 years ago, and every daily one.
- An alert fires once, and a Lite user who makes one gets `PLAN_REQUIRED`.
- The test of the chatbot passes whole with the model that is configured.

The order: BAR-54, 56, 57, 58.

## 8. Decisions to record

- ADR-0060: Pro follows the account, whatever sold it. It supersedes ADR-0023.
- ADR-0061: the chatbot reads a person's numbers only with their permission.

## 9. Questions for the owner

Each states the answer this spec is written on. The owner accepted all six on 2026-12-26.

1. **What does Pro cost?** 14,900 COP a month or 99,900 a year. In the Colombian App Store on 2026-12-26, Money Manager asked 11,900 and 94,900, and Spendee's highest plan 24,900 or more and 98,900. It is set in the stores and can change without a new version.
2. **The trial?** 7 days, with the store's own offer, for the month and for the year.
3. **How much may the chatbot spend?** The small model, 20 questions a day for each person, and 50 USD a month for everyone together. The medium one would cost more than Pro earns with somebody who uses it every day.
4. **May the chatbot read the person's own numbers?** Yes, with a switch that starts off, and without names, banks, notes or single transactions. The other way is a chatbot that knows only the market.
5. **Does Lite see a month of prices?** Yes. Today it sees a week, and on 2026-12-21 the owner asked for a longer history for Lite too. The year and the rest stay in Pro.
6. **How do alerts work?** They fire once at a price, and the person turns them on again. Alerts by percentage wait until somebody asks for them.

## 10. Risks

- **The stores may want a company behind a finance app,** and Google shows the address of a person who sells. The owner decided on 2026-12-20 to go on as a person, and to look at it again before selling Pro. In Google Play the seller also charges and pays the VAT; Apple does it for the seller. Both are for an accountant before the first sale.
- **An answer that sounds like advice.** No test proves that it never happens. The disclaimer, the test of §6 and the legal review, L-01, reduce it.
- **The small model may explain badly.** The test tells before anybody sees it, and changing it is a value of the configuration, with its cost.
- **Prices of production** wait for Bitstamp's agreement (ADR-0051). Without it there are neither bars nor alerts to sell.
- **RevenueCat down** delays a purchase, and takes Pro from nobody before the end that was already stored.

## 11. Sources

Read on 2026-12-26: RevenueCat on [webhooks](https://www.revenuecat.com/docs/integrations/webhooks), [their events](https://www.revenuecat.com/docs/integrations/webhooks/event-types-and-fields), [subscriptions in its API](https://www.revenuecat.com/docs/api-v2/customer/resources), [ids](https://www.revenuecat.com/docs/customers/identifying-customers), [restoring](https://www.revenuecat.com/docs/projects/restore-behavior) and [deleting](https://www.revenuecat.com/docs/dashboard-and-metrics/customer-profile); Apple's [guidelines](https://developer.apple.com/app-store/review/guidelines/), [introductory offers](https://developer.apple.com/help/app-store-connect/manage-subscriptions/set-up-introductory-offers-for-auto-renewable-subscriptions) and [account deletion](https://developer.apple.com/support/offering-account-deletion-in-your-app/); Google Play on [payments](https://support.google.com/googleplay/android-developer/answer/9858738?hl=en), [taxes](https://support.google.com/googleplay/android-developer/answer/138000?hl=en) and [account deletion](https://support.google.com/googleplay/android-developer/answer/13327111?hl=en); and the published prices and data terms of the model's provider (ADR-0012).
