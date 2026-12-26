# ADR-0061: The chatbot reads a person's numbers only with their permission

Status: Proposed
Date: 2026-12-26

## Context

- The chatbot explains the market, the news and the person's own numbers (ADR-0022), with a model of an outside provider (ADR-0012).
- Until now Barras has sent no person's finances to anybody: a receipt is read on the phone (ADR-0057).
- A question about one's own spending cannot be answered without those figures.

## Decision

- **Using the chatbot needs the person's permission,** since what they write leaves for the provider.
- **Reading their own numbers needs another, which starts off.** They can take back either at any time.
- **The model gets totals, never the records:** no name, email, phone, bank, note, single transaction or id, nor the names the person gave to things.
- It reads through functions of the server that only read, each for the signed-in person. The model does not choose whose data it reads.
- Nothing said in a conversation is logged.

## Consequences

- With the switch off the chatbot knows only the market, and says so.
- It cannot answer about one purchase, nor call a goal by its name.
- A person may write anything in a question, and it leaves as written. The screen says so.
- The text of the permission and the sending of data abroad belong to the legal review, L-01, before production.
