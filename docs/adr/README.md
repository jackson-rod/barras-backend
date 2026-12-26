# Architecture decision records

An architecture decision record (ADR) records one decision: the forces behind it, the rule it sets and what it costs. An ADR outranks `CLAUDE.md`: if they disagree, the ADR wins. To add one, take the next free number, create `NNNN-title.md` in this folder with the sections Context, Decision and Consequences and a `Status:` line, and add a row to the table below in the same pull request.

The statuses are `Proposed`, `Accepted` and `Superseded by ADR-NNNN` (a **Call**, see ADR-0001). A new ADR is `Proposed` until the owner accepts it. A decision is changed by a new ADR: the ADR it replaces gets the status `Superseded by ADR-NNNN` and its Decision is not rewritten.

When something is not covered: if the decision for an area does not exist, stop and ask, or propose an ADR. Do not invent a new pattern in one module.

| ADR | Title | Status |
| --- | --- | --- |
| [0001](0001-record-architecture-decisions.md) | Record architecture decisions | Accepted |
| [0002](0002-two-repositories-openapi-contract.md) | Two repositories with OpenAPI as the contract | Accepted |
| [0003](0003-hexagonal-layers-enforced-by-crates.md) | Hexagonal layers enforced by crates | Accepted |
| [0004](0004-two-deployables-one-workspace.md) | Two deployables from one workspace | Accepted |
| [0005](0005-http-contract.md) | The HTTP contract | Accepted |
| [0006](0006-errors-as-typed-results.md) | Errors as typed results | Accepted |
| [0007](0007-data-access.md) | Data access with sqlx and hand-written SQL | Accepted |
| [0008](0008-money-time-and-ids.md) | Money, time and ids | Accepted |
| [0009](0009-authentication.md) | Authentication | Superseded by ADR-0038 |
| [0010](0010-authorisation-and-entitlements.md) | Authorisation and entitlements | Accepted |
| [0011](0011-realtime-gateway.md) | The realtime gateway | Accepted |
| [0012](0012-outside-systems-are-ports.md) | Every outside system is a port | Accepted |
| [0013](0013-ingestion-jobs.md) | Ingestion jobs under advisory locks | Accepted |
| [0014](0014-performance-budgets.md) | Performance budgets and the dashboard read path | Accepted |
| [0015](0015-observability.md) | Logging, health and metrics | Accepted |
| [0016](0016-configuration.md) | Configuration | Accepted |
| [0017](0017-definition-of-done.md) | Definition of done | Accepted |
| [0018](0018-git-workflow.md) | Git workflow and ticket ids | Accepted |
| [0019](0019-frontend-stack-and-anatomy.md) | Frontend stack and feature anatomy | Accepted |
| [0020](0020-market-data-sources.md) | Market data sources | Superseded by ADR-0050 |
| [0021](0021-news-headline-and-link.md) | News as headline and link | Accepted |
| [0022](0022-informational-suggestions.md) | Informational suggestions and chatbot | Accepted |
| [0023](0023-subscriptions-through-the-stores.md) | Subscriptions through the stores | Superseded by ADR-0060 |
| [0024](0024-enforcement-of-the-layer-rule.md) | Enforcement of the layer rule | Accepted |
| [0025](0025-tickets-cards-and-merges.md) | Tickets, cards and merges | Proposed |
| [0026](0026-process-start-up-crate.md) | The process start-up crate | Accepted |
| [0027](0027-test-tiers-and-coverage.md) | Test tiers and coverage | Accepted |
| [0028](0028-openapi-pipeline.md) | The OpenAPI pipeline | Accepted |
| [0029](0029-http-contract-details.md) | Details of the HTTP contract | Accepted |
| [0030](0030-database-foundation.md) | Database foundation | Accepted |
| [0031](0031-request-timeout-and-shared-readiness.md) | Request timeout and shared readiness | Accepted |
| [0032](0032-valkey-in-place-of-redis.md) | Valkey 9 in place of Redis 8 | Accepted |
| [0033](0033-realtime-gateway-protocol-and-limits.md) | The realtime gateway's protocol, limits and wiring | Accepted |
| [0034](0034-agent-skills-and-local-quality-tools.md) | Agent skills and local quality tools | Accepted |
| [0035](0035-the-ingest-foundation.md) | The ingest foundation | Accepted |
| [0036](0036-tls-to-the-data-stores-and-the-clients-address.md) | TLS to the data stores and the client's address | Accepted |
| [0037](0037-hosting-and-the-deploy.md) | Hosting and the deploy | Superseded by ADR-0052 |
| [0038](0038-sign-in-without-passwords.md) | Sign-in without passwords | Accepted |
| [0039](0039-identity-consent-codes-tokens-sessions-and-access.md) | Identity: the consent, the email code, the tokens, the sessions and the access | Accepted |
| [0040](0040-email-over-smtp-and-the-providers-adapter-in-barras-api.md) | Email over SMTP, and the providers adapter in barras-api | Accepted |
| [0041](0041-passkeys-on-webauthn-rs.md) | Passkeys on webauthn-rs | Accepted |
| [0042](0042-fixed-codes-for-the-lists-a-person-picks-from.md) | Fixed codes for the lists a person picks from | Proposed |
| [0043](0043-valuation-conversion-and-rounding-of-money.md) | Valuation, conversion and rounding of money | Accepted |
| [0044](0044-push-notifications-through-expo.md) | Push notifications through Expo's service | Accepted |
| [0045](0045-deleting-an-account-and-what-is-kept.md) | Deleting an account, and what is kept | Accepted |
| [0046](0046-security-events-in-logs-and-metrics.md) | Security events in the logs and the metrics | Accepted |
| [0047](0047-security-writes-check-their-session.md) | The writes on an account's security check their session | Accepted |
| [0048](0048-a-stream-and-xml-in-the-providers-template.md) | A stream and XML in the providers template | Accepted |
| [0049](0049-an-investment-valued-at-its-market-price.md) | An investment valued at its market price | Accepted |
| [0050](0050-the-market-data-sources-as-tried.md) | The market data sources, as tried | Superseded by ADR-0051 |
| [0051](0051-bitstamp-for-crypto.md) | Bitstamp for crypto | Accepted |
| [0052](0052-staging-on-one-machine.md) | Staging on one machine | Accepted |
| [0053](0053-rules-by-area.md) | Rules by area | Accepted |
| [0054](0054-a-balance-kept-with-its-transactions.md) | A balance kept with its transactions | Superseded by ADR-0055 |
| [0055](0055-a-balance-follows-every-move-of-money.md) | A balance follows every move of money | Accepted |
| [0056](0056-a-record-is-made-once-under-the-id-the-app-gives-it.md) | A record is made once, under the id the app gives it | Accepted |
| [0057](0057-a-receipt-is-read-on-the-phone-and-by-our-own-rules.md) | A receipt is read on the phone, and by our own rules | Accepted |
| [0058](0058-money-for-a-goal-is-set-aside-never-moved.md) | Money for a goal is set aside, never moved | Accepted |
| [0059](0059-what-a-person-asked-to-repeat-records-itself.md) | What a person asked to repeat records itself | Accepted |
| [0060](0060-pro-follows-the-account-whatever-sold-it.md) | Pro follows the account, whatever sold it | Accepted |
| [0061](0061-the-chatbot-reads-a-persons-numbers-only-with-their-permission.md) | The chatbot reads a person's numbers only with their permission | Accepted |
| [0062](0062-one-person-has-a-few-requests-at-once.md) | One person has a few requests at once, counted in the node | Accepted |
