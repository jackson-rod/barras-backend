# ADR-0059: What a person asked to repeat records itself

Status: Accepted
Date: 2026-12-26

## Context

- Until now every income and expense was recorded by its person, or confirmed by them when Barras read it from a receipt. No program changed a balance on its own.
- A rent or a salary is the same every month. A person who must write it again, or confirm it, forgets, and their balance and month are then wrong.
- `barras-ingest` runs the scheduled jobs (ADR-0013), and its role in the database has had no right on anyone's transactions.

## Decision

- **What a person turned on to repeat every month is recorded on its day without asking again.** Nothing else is: what Barras reads or guesses still waits for its person.
- **Its row says which day comes next,** and the step that records moves it on. So each month is recorded once, whatever is run twice, runs late or is deleted since.
- **It goes through the step that records a transaction by hand,** with the same balance rule (ADR-0055) and limits, and says that it was repeated.
- **The job runs in `barras-ingest`,** whose role gains the rights this needs and no other: it may add a transaction, and never change, delete or read one's content.

## Consequences

- The balance may move with the person away. The app shows which transactions repeated, and each may be edited or deleted.
- A person whose rent changed sees the old amount until they correct it.
- An intruder in `barras-ingest` could add false transactions, which they could not before. Balances they could move already. The role also reads the amount and the note of each repetition, since it must record them.
- A repetition records with the app closed and no signal, since the server does it.
