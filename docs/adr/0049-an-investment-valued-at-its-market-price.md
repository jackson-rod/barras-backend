# ADR-0049: An investment valued at its market price

Status: Accepted
Date: 2026-12-21

## Context

- ADR-0043 stores an investment's value: its quantity times its last price, rounded, written with each movement, until a market quote values it.
- Stage 5 brings market quotes: each crypto of the catalog gets a price a second, kept in force for 7 days (BAR-32 spec §3.5). An investment can be linked to an instrument of the catalog (BAR-32 spec §3.3).
- A value written at each quote would be a write per holding per second, and would make the snapshots and Home read a figure that moved without a movement.
- Home must still answer in one request within its budget (ADR-0014).

## Decision

- **Read, never written.** A linked investment whose instrument has a quote in force is worth its quantity at the quote's price, in the instrument's currency, which is the investment's, when it is read; the product is rounded once, at the end, with `round_money` (ADR-0043). Without a quote in force it keeps its stored value, which stays the fallback. A market price never becomes a movement or a price update.
- **Each holding says which.** `valuedBy` is `market` or `entered`, with `quoteAt` for a market one.
- **One batch.** Capital declares the port `MarketPrices`, which the composition root bridges to markets' use case: in one query, each instrument's price in force and its closes on the baseline days. Home reads it as one more explicit batch, beside the rates.
- **The change** of a linked investment compares the market price now with the instrument's close of the baseline day, from its hourly bars, or with its unit price there when the instrument has no close that day.
- **The capital of a day** values a linked investment at its instrument's close of that Bogotá day, from its 1-minute bars, or at its stored value when there is none. A day already written stays as it is.
- **The close of a day** is that of the last bar that starts in the 7 days that end with the day, as long as a quote is in force. So a day without a bar, as when the source or the feed is down, closes at the price before it: Home still values the holding at the market that day, and a snapshot at the entered value would show a gain or a loss that never happened.

## Consequences

- A person's crypto moves with the market on Home without a write.
- The dashboard reads one more batch, which its load test holds within the budget.
- An investment's figure depends on the bars being kept: the hourly ones two years, the 1-minute ones 30 days. A snapshot older than the 1-minute window cannot be rebuilt, as ADR-0043 already says of every snapshot.
- Without a source, Home is what it was: the stored values.
