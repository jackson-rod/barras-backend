# ADR-0057: A receipt is read on the phone, and by our own rules

Status: Accepted
Date: 2026-12-24

## Context

- A person photographs a receipt and expects an expense they only have to confirm (BAR-49). An outside model that reads the photo costs money on each reading and receives a picture that may show a name, an identity number or part of a card.
- The owner asked for the cheapest way, or a free one.

## Decision

- **The phone turns the photo into lines of text,** each with its four corners. The photo never leaves it.
- **The server finds the merchant, the date and the total** in those lines with a pure function of capital's domain. What it cannot tell stays empty, never a guess.
- **The result is a draft.** It counts nowhere until the person confirms it, whole, as they left it.
- **The lines are never stored or logged.** The draft keeps what was read, until it is confirmed or discarded, or for 30 days, and after that a keyed fingerprint alone.
- An outside model is reconsidered only if a test on real receipts reads too few of them.

## Consequences

- A reading costs nothing, and a better rule reaches everyone without a new version of the app.
- Crumpled or faded paper reads badly. The manual form is always there.
- A second photo of one receipt may read differently, so the fingerprint misses it. The draft names a transaction that looks the same, and the person decides.
