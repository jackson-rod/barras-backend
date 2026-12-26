# BAR-108: a limit on what one person asks of the API

Date: 2026-12-26. Status: approved by the owner on 2026-12-26, with ADR-0062.

Ticket: BAR-108 (F-23), <https://trello.com/c/Y8U7JRMo>. It is a Foundations ticket, so it has a spec of its own. ADR-0062 records its decision.

## 1. Intent

No signed-in person can keep everybody else waiting, by mistake or on purpose. Somebody who uses the app as it is meant never notices the limit.

## 2. What happens today

- 92 operations need a signed-in person: 35 read and 57 write. Two of them have a limit of their own: reading a receipt and the options of a new passkey.
- `barras-api` has 10 connections to the database (`.env.example:17`). A request that finds none in 2 seconds fails (`crates/adapters/postgres/src/pools.rs`).
- Some requests take several connections at once. Home takes two (`crates/modules/capital/src/application/get_dashboard.rs:41`), so five Home requests of one person take all ten. The list of goals takes up to four: the accounts, the investments, what is set aside and the rates (`crates/modules/goals/src/application/list_goals.rs:66`, with `services/measuring.rs:80` and capital's `services/kept_places.rs:46`). No other route takes more.
- A write that waits for a lock keeps its connection for up to 5 seconds. Ten writes of one person on the same investment, or while their own account is being deleted, take all ten (audits of BAR-24 and BAR-118).

## 3. Design

### 3.1 At most 2 requests at once for each person

- The third **waits its turn**. It is not refused. While it waits it holds no connection.
- It is what protects the others: 2 of the heaviest requests take 8 of the 10 connections, and 2 writes that wait for a lock take 2. With 3 at once, three lists of goals would ask for twelve.
- One that gets no turn in 2 seconds, as long as a request waits for a connection today, answers 429 `RATE_LIMITED` with `Retry-After: 1`. Not a 503: it is not a failure of the server, and nobody must be able to fill the log with failures.
- The cost: an app that opens with eight reads at once gets them in four rounds. Each read takes a few milliseconds, and the ticket measures it (§5).
- A turn ends when its request is answered. When the phone hangs up or the time runs out first, it ends 5 seconds later: the query that was running goes on in Postgres for up to that long, and keeps its connection (found by the audit of this ticket).

### 3.2 At most 300 reads and 120 writes a minute for each person

- They are counted apart, so somebody who refreshed Home too often can still save an expense. `GET` and `HEAD` are reads and everything else is a write.
- Every request that the guard lets in counts, also one that is then refused.
- Past the limit the answer is 429 `RATE_LIMITED`, with `Retry-After` until the next minute.
- The minute is measured by the node's own steady clock, not the app's, which the tests hold still.
- **Calls:** five reads a second is far above what a screen asks. 120 writes leave room for somebody who records a month by hand, and for a phone that sends what it kept without a signal. An import of a bank statement (BAR-98) is taken to be one request with many rows; its own spec says.

### 3.3 Where it counts

- **In the node's memory, not in Valkey.** This departs from the card, which said Valkey. The API answers today without Valkey, and a count there would add a trip to every request and a new way to fail. The connections being protected are the node's own, too.
- The price: with several nodes, a person has the limit once in each, and a restart starts the count again. Neither lets them take another person's connections.
- Memory: one small entry for each person seen in the last minute. Only a verified token makes an entry.

### 3.4 One place for all of them

- The bearer guard applies both, after it lets the token in and before the body is read or the handler runs. A new route gets them without asking.
- The order: token, permission, plan, count, turn.
- `ApiRouter::route` adds `RATE_LIMITED` and its 429 to every signed-in route, as it adds `PERMISSION_DENIED`. So `openapi.json` changes in every one of them.
- The limits already there stay as they are: sign-in, passkeys, receipts and the realtime connection, which does not pass the guard, so an open one holds no turn.

### 3.5 What stays out

- **The routes without a session.** Sign-in has its limits by address. Refreshing a session and signing out have none, and a limit by address would hit people who share one, as many do on a mobile network. They need another design (§7).
- **A cap on archived accounts and investments**, which the card asked to decide. It exists since BAR-117: 200 ever made of each.

## 4. Changes

| Crate | Change |
| --- | --- |
| `crates/adapters/http` | The limits, by person; the guard asks them; `ApiRouter::route` documents the 429 |
| `apps/api` | No variable: the numbers are constants, the same in every test through the routes |
| `openapi.json`, `.claude/rules/http.md` | The code on every signed-in route |

No table, no variable and no crate is added.

## 5. Tests

- The limits alone, with a clock of the test: the count of each kind, the next minute, two people apart, the turn of a dropped request given back 5 seconds later, a wait of 2 seconds that ends in a refusal.
- `e2e_`: on every signed-in route, the request past the limit is refused, and one of another person is not. Requests that were refused by their route count too.
- `e2e_`: with every request of one person stuck on a lock, another person is answered.
- `e2e_`: with one person who asks and hangs up again and again, another person is answered.
- `e2e_`: with 2 lists of goals of one person running, another person is answered.
- `e2e_`: ten reads at once of one person are all answered.
- `just load-dashboard` keeps its budget. It sends each request as another person, so the limit does not stop it. A second measurement, eight reads at once of one person, goes to the pull request.

## 6. Decision to record

ADR-0062: one person has 2 requests at once and a number a minute, counted in the node.

## 7. Risks

- **Several people together can still fill the pool.** Two or three who try at once are enough. This limit stops one, not an organised attack, which is a matter for what stands in front of the API.
- **Refreshing a session and signing in stay outside.** Somebody with a valid session can send many refreshes at once, and they wait for each other with a connection each. A sign-in is limited to 60 a minute for each address, not to a few at once. Both also wait for the deletion of a large account, so this ticket closes most of what the audit of BAR-118 found, not all. The rest needs a ticket before launch.
- **The app must respect `Retry-After`.** One that tries again at once only gets another refusal.
