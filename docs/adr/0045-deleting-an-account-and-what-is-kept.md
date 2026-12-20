# ADR-0045: Deleting an account, and what is kept

Status: Accepted
Date: 2026-12-20

## Context

- Apple and Google require that a person can delete their account from the app. Ley 1581 of 2012 gives them the right to ask for it, and 15 working days to be answered, plus 8 with a reason (art. 15).
- The owner decided on 30 days to change one's mind, after which everything is deleted.
- Decree 1377 of 2013 asks to keep proof of the authorisation the person gave (art. 8), and to keep personal data no longer than needed unless the law asks for it (art. 11).
- Every module has tables with a user's rows, each stage adds more, and a module knows nothing of the others (ADR-0003). Identity's own tables did not cascade, since no account could be deleted.
- A spike showed that deleting a person while the daily snapshots write makes their whole batch fail on its foreign key.

## Decision

- **The person picks when:** 30 days later, which the app offers first, or 24 hours later. The request asks for a recent sign-in, ends every session and deletes nothing yet.
- **The person can come back** until then: they sign in as always and say they keep the account. Signing in alone cancels nothing. No answer tells that a deletion is pending before the sign-in is proved.
- **The owner is warned before the account is deleted.** The job sends the warning, not the request: an email queued in `barras-api` is lost when the process stops. The account goes 24 hours after the warning left, at the earliest, and at the time asked for if that is later. The one exception is an address that takes no email: it holds the account for 7 days from the request at most, which then goes without its warning.
- **`barras-ingest` deletes, every 15 minutes,** one transaction per account, under a lock on the person's row. An email says it is done.
- **The database does the deleting.** Every foreign key to `barras.users` is `ON DELETE CASCADE`, in every module, and an `int_` test that reads Postgres's catalog fails one that is not. So no module has to be told that a person left.
- **A batch that writes rows for many people locks them** with `FOR KEY SHARE` when it reads them, as the snapshots do, so that a deletion and a batch never break each other.
- **Two things are kept:** the versions of the consent the person accepted and when, and a record of the deletion with the HMAC digest of their address, without which the proof could be tied to no one. Nothing else in the database. The terms are BAR-60's.
- **The digest has a key of its own,** `API_RETENTION_KEY`, which only `barras-api` holds and which never changes. A command of `barras-api` finds the proof of an address.
- **The logs keep a trail** of each deletion asked for, cancelled and completed, and of each passkey removed, by id alone, for as long as the logs live. They must live longer than the automatic backups.
- **A restored backup does not serve, nor does the job run on it,** until the trail has been applied again, every session has been ended, and every pending deletion has been given a new warning and 7 days at least.

## Consequences

- A person's data leaves the database by itself, at the time the warning told them or minutes later.
- A table about a person that must outlive them cannot have a foreign key to the user, and needs a reason in an ADR.
- The kept digest is still data about a person, so the app and the privacy policy say that it is kept.
- `API_HMAC_KEY`, which the sign-in uses, can change the day it leaks. `API_RETENTION_KEY` cannot: if it is lost, the proofs match no one, so it is backed up apart.
- The automatic backups hold the data for 7 more days, and a snapshot made by hand until someone deletes it. One older than the trail is never restored to serve. BAR-61 writes the steps.
- A person who asked for 24 hours cannot come back after their account is deleted. Whoever holds their mailbox can hide the warning from them.
- `barras-ingest` gains the mail server's secret and deletes people, so its database user loses its rights on the refresh tokens and the passkeys, which no job reads. A cascade does not need them.
- Barras keeps no token of Apple's, so it cannot revoke the person's sign-in with Apple by itself: the app shows them how, until BAR-61 adds the revocation.
