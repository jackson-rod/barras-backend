# Work plan

The order of work. It mirrors the Trello board BARRAS. `BAR` is the Trello card number and the ticket id used in branch names and commit subjects.

The Trello board BARRAS has status columns: ACT - DEV, ACT - DISEÑO, EN PROCESO, EN PRUEBA, APROBADA, PRODUCCIÓN. Cards are created in ACT - DEV, and design cards in ACT - DISEÑO, in the order below. Each title starts with its stage and repository so the order survives moving between columns. Ticket titles are in English, like the branches made from them.

Repository tags: BE backend, FE frontend, DOC docs, DS design, OWN the owner.

| BAR | # | Stage | Repo | Ticket |
| --- | --- | --- | --- | --- |
| 1 | F-01 | Foundations | DOC | Seed `docs/` in both repositories: plan, standards, ADR index and first ADRs, schema, data-source analysis |
| 2 | F-02 | Foundations | BE | Workspace skeleton: toolchain, crates, lints, justfile, hooks, cargo-deny, xtask checks, CI, CLAUDE.md, README |
| 3 | F-03 | Foundations | BE | Core contract: errors, envelope, validation, configuration, logging, health, metrics, OpenAPI pipeline, e2e harness |
| 4 | F-04 | Foundations | BE | Database foundation: pools, migrations, `barras` schema, seed and reset, offline metadata check |
| 5 | F-05 | Foundations | BE | Redis and realtime foundation: pub/sub, websocket gateway, channels, replay |
| 6 | F-06 | Foundations | BE | Ingest foundation: job runner, advisory locks, `ingest_runs`, adapter template with contract tests |
| 7 | F-07 | Foundations | FE | App skeleton: Expo, router, TypeScript 7 typecheck, oxlint, bun, architecture check, Jest, Maestro, CI, CLAUDE.md, README |
| 8 | F-08 | Foundations | FE | Core contract: API client, generated types, query client with persistence, realtime client, i18n, configuration, secure storage |
| 9 | F-09 | Foundations | DS | Design system and screen designs delivered by the owner's designer; mapped to theme tokens |
| 10 | F-10 | Foundations | DOC | Spike: data licensing (Colombian stocks vendor, Binance and Buda display terms, El Espectador permission) |
| 11 | F-11 | Foundations | FE | Spike: candlestick chart library and its performance on a mid-range Android |
| 12 | F-12 | Foundations | BE | Hosting and environments ADR; container images; staging deploy |
| 13 | F-13 | Foundations | OWN | Accounts and identifiers: Apple Developer, Google Play, Expo, RevenueCat, bundle id, domain |
| 92 | F-14 | Foundations | BE | Harden the repository checks (fixes deferred from BAR-2) |
| 93 | F-15 | Foundations | BE | Agent skills: ub-mode and pr |
| 94 | F-16 | Foundations | BE+FE | Proprietary licence for both repositories |
| 102 | F-17 | Foundations | DOC | Passwordless ADR and the nine stages in the plan docs |
| 103 | F-18 | Foundations | BE | Valkey 9.1 everywhere, and a refused certificate named as such |
| 104 | F-19 | Foundations | BE | Make the `int_pools` timeout test deterministic |
| 105 | F-20 | Foundations | BE | Staging live: part B of BAR-12, once hosting and the domain are decided |
| 106 | F-21 | Foundations | BE | Least privilege for the api and ingest database roles |
| 107 | F-22 | Foundations | DOC | Record ADR-0039, ADR-0040 and ADR-0041 as accepted |
| 108 | F-23 | Foundations | BE | A limit per person on the requests of the signed-in routes, reads and writes, with its own spec and ADR, before launch |
| 109 | F-24 | Foundations | BE | Keep a dropped request from leaving a transaction open on its connection, by sqlx 0.9.1 |
| 110 | F-25 | Foundations | DOC | Make CLAUDE.md a short index, with rules by path |
| 111 | F-26 | Foundations | BE | Make the dropped-at-each-wait tests deterministic |
| 113 | F-27 | Foundations | BE | Restartable test containers never lose their port |
| 120 | F-28 | Foundations | BE | A limit on the sign-ins and refreshes that run at once, with its own spec, before launch |
| 121 | F-29 | Foundations | BE | Split the tests of CI over jobs that run at once, to answer in the 10 minutes of ADR-0014 |
| 14 | A-01 | Sign up and sign in | DOC | Identity spec |
| 15 | A-02 | Sign up and sign in | BE | Users, roles and permissions; sign-up and sign-in with an email code; data consent; token refresh; sign-out |
| 16 | A-03 | Sign up and sign in | BE | Sign in with Apple and Google; account linking |
| 17 | A-04 | Sign up and sign in | BE | Authorisation: permission catalog, route guards, entitlements in the token |
| 95 | A-06 | Sign up and sign in | BE | Passkeys: register, sign in, recover with the email code; the domain's association files |
| 18 | A-05 | Sign up and sign in | FE | Welcome, data consent, sign-up, email code, passkey offer and sign-in screens; session and token refresh |
| 96 | O-03 | Onboarding | DOC | Onboarding and financial profile spec |
| 19 | O-01 | Onboarding | BE | Settings, the declared financial profile, the onboarding draft and the lists it needs: currencies, banks, exchanges, cryptos |
| 20 | O-02 | Onboarding | FE | Onboarding steps, summary and first-visit tours per section |
| 21 | H-01 | Home | BE | TRM and currency-rate ingestion, the bolívar at the official BCV rate; currency conversion |
| 22 | H-02 | Home | DOC | Home spec: accounts, investments, valuation, snapshots and the dashboard read model |
| 23 | H-03 | Home | BE | Banks, exchanges and accounts |
| 24 | H-04 | Home | BE | Investments and movements by class; valuation |
| 25 | H-05 | Home | BE | Daily capital snapshots |
| 26 | H-06 | Home | BE | Dashboard read model and its performance test |
| 27 | H-07 | Home | FE | Home: capital card with currency switch, change, breakdown, latest activity, live updates |
| 97 | P-05 | Profile and menu | DOC | Profile and menu spec |
| 28 | P-01 | Profile and menu | BE | Passkeys, sessions, consents and security events |
| 112 | P-06 | Profile and menu | BE | Delete the account: 30 days or 24 hours, and what is kept |
| 29 | P-02 | Profile and menu | FE | Side menu, opened from the user's photo, with its profile, security and privacy screens |
| 30 | P-03 | Profile and menu | FE | Side menu screens: currency, language, notifications |
| 31 | P-04 | Profile and menu | BE+FE | Push notifications: device tokens, preferences, sender |
| 32 | T-01 | Trends | DOC | Markets, news and indicators spec |
| 33 | T-02 | Trends | BE | Instruments and exchanges catalog |
| 34 | T-03 | Trends | BE | Crypto ingestion: ticks, latest quotes, 1-minute bars |
| 35 | T-04 | Trends | BE | Colombian stocks end-of-day ingestion (only if F-10 ends with a licence) |
| 36 | T-05 | Trends | BE | Markets API: list, detail, bars, favourites, realtime channels |
| 37 | T-06 | Trends | BE | News ingestion and API, with the Lite limit |
| 38 | T-07 | Trends | BE | Trend scoring and suggestions API, with the Lite limit and the disclaimer |
| 39 | T-08 | Trends | BE | DANE and bank-rate ingestion; indicators API |
| 40 | T-09 | Trends | FE | Tendencias list: live prices, favourites, filters |
| 41 | T-10 | Trends | FE | Instrument detail: bars chart, news, favourite |
| 42 | T-11 | Trends | FE | News and suggestions with the Lite limit; official figures |
| 43 | C-01 | Capital | DOC | Capital spec: income, expenses, budgets, receipts, bank statements, wallet payments |
| 44 | C-02 | Capital | BE | Income, expenses and categories |
| 45 | C-03 | Capital | BE | Budgets per category and their progress |
| 46 | C-04 | Capital | FE | Capital overview; register an investment and its movements |
| 47 | C-05 | Capital | FE | Register an expense or income; categories |
| 48 | C-06 | Capital | FE | Budgets: create per category, progress |
| 49 | C-07 | Capital | BE+FE | Scan a receipt into an expense draft |
| 98 | C-08 | Capital | BE | Spike: the bank statement formats of the main Colombian banks |
| 99 | C-09 | Capital | BE+FE | Import bank statements into income and expense drafts |
| 100 | C-10 | Capital | FE | Spike: what Apple Pay and Google Wallet let an app in Colombia learn of a payment |
| 101 | C-11 | Capital | BE+FE | Wallet payments into expense drafts |
| 114 | C-12 | Capital | BE+FE | Transfers, credit cards and buys that move an account: its backend before C-03 |
| 115 | C-13 | Capital | BE+FE | Repeat an expense or an income every month |
| 116 | C-14 | Capital | BE+FE | Never record the same money twice when the signal is lost: right after C-03, before C-07 |
| 117 | C-15 | Capital | BE | Limit all the investments a person makes, the archived ones included |
| 118 | C-16 | Capital | BE | Delete the largest person without making anybody else wait |
| 50 | G-01 | Goals | DOC | Goals spec |
| 51 | G-02 | Goals | BE | Goals: create, contribute from an account or an investment, progress and time, close, achieved |
| 52 | G-03 | Goals | FE | Metas screens |
| 53 | S-01 | Pro | DOC | Billing and assistant spec |
| 54 | S-02 | Pro | BE | Plans, store webhook, subscription state, entitlement change event |
| 55 | S-03 | Pro | FE | Paywall, Pro trial offer after onboarding, purchase and restore, switch to Lite, gated features |
| 56 | S-04 | Pro | BE+FE | Full history for bars and trends |
| 57 | S-05 | Pro | BE+FE | Custom stock tracker: watchlists and price alerts |
| 58 | S-06 | Pro | BE | Chatbot: conversations, streaming, context, guardrails, quotas |
| 59 | S-07 | Pro | FE | Chatbot in Tendencias |
| 60 | L-01 | Launch | DOC | Terms, privacy policy, disclaimers; legal review of suggestions and the chatbot |
| 61 | L-02 | Launch | BE+FE | Load test against the budgets; store listings and submission |

Notes on the order (**Calls**):

- **Home comes before Capital in the flow, but it reads capital data.** So the backend for accounts, investments and snapshots is built in the Home stage (H-02 to H-05), before the dashboard read model. The screens that record that data stay in the Capital stage. Until they land, Home shows its empty state and developers use the demo seed.
- **Home gains market-driven change when Trends lands.** Before that, investments are valued at the last price the user entered.
- **Colombian stock prices are conditional.** If F-10 ends without a licence, the first version ships with crypto, news and official figures. Stocks stay in the catalog so the user can record them, valued at the last price the user entered.
- **News is firm.** Headline and link need no permission.
- **The Pro trial is offered at the end of onboarding.** Until the Pro stage lands, onboarding skips the offer.
- **F-09 is an outside dependency.** The designs come from the owner's designer; frontend screen tickets from A-05 onward wait for the screens they need.
- **F-13 belongs to the owner.** Sign in with Apple and Google (A-03), store builds (F-07), hosting (F-12) and the store webhook (S-02) cannot be finished without those accounts, and Apple enrolment takes time.
- **Passkeys need the domain.** A-06 cannot be tried on a phone until the app's domain (F-13) serves the two association files, and the app needs a native build to use them ([ADR-0038](../adr/0038-sign-in-without-passwords.md)).
- **Spikes come first.** C-08 ends before C-09 starts, and C-10 before C-11.
- **The financial profile never becomes advice.** Onboarding stores what the user declares, and Home and Capital read it to fill the first accounts and the first budget. It serves budgets, goals and explanations, never a suggestion to buy or sell: changing that needs the legal review of L-01 and a new ADR ([ADR-0022](../adr/0022-informational-suggestions.md)).

## Stages and their specs

Each stage starts with one backend spec, on its DOC card, which covers every backend ticket of the stage and governs its contract, `openapi.json`. The frontend spec of the stage lives in `barras-frontend`, links the backend spec, and is written when the stage's designs are ready. A Foundations ticket has a spec of its own. Each ticket has its own implementation plan ([design §12](../specs/2026-11-15-barras-foundation-design.md)).

| Stage | Spec | Backend | Frontend |
| --- | --- | --- | --- |
| 1. Sign up and sign in | BAR-14 | BAR-15, 16, 17, 95 | BAR-18 |
| 2. Onboarding and financial profile | BAR-96 | BAR-19 | BAR-20 |
| 3. Home | BAR-22 | BAR-21, 23 to 26 | BAR-27 |
| 4. Profile and menu | BAR-97 | BAR-28, 31 | BAR-29, 30, 31 |
| 5. Trends | BAR-32 | BAR-33 to 39 | BAR-40 to 42 |
| 6. Capital | BAR-43 | BAR-44, 45, 49, 98, 99, 101 | BAR-46 to 49, 99, 100, 101 |
| 7. Goals | BAR-50 | BAR-51 | BAR-52 |
| 8. Pro | BAR-53 | BAR-54, 56 to 58 | BAR-55, 56, 57, 59 |
| 9. Launch | BAR-60 | BAR-61 | BAR-61 |

## Design cards

The owner's designer works these in ACT - DISEÑO; F-09 tracks their delivery, and each frontend screen ticket waits for the designs it needs.

| BAR | # | Stage | Repo | Ticket |
| --- | --- | --- | --- | --- |
| 64 | D-01 | Brand | DS | Brand brief and visual direction |
| 66 | D-02 | Brand | DS | Logo and wordmark |
| 65 | D-03 | Brand | DS | App icon and launch artwork |
| 67 | D-04 | Brand | DS | Colour and typography |
| 68 | D-05 | Brand | DS | Iconography and illustration style |
| 69 | D-06 | Brand | DS | Visual identity guidelines |
| 70 | D-07 | Foundations | DS | Information architecture and user flows |
| 71 | D-08 | Foundations | DS | Light and dark design tokens |
| 72 | D-09 | Foundations | DS | Core UI components and states |
| 73 | D-10 | Sign up and sign in | DS | Authentication screens |
| 74 | D-11 | Onboarding | DS | Setup and first-visit guides |
| 75 | D-12 | Home | DS | Dashboard and capital summary |
| 76 | D-13 | Profile and menu | DS | Profile and account management |
| 77 | D-14 | Profile and menu | DS | Preferences and notifications |
| 78 | D-15 | Trends | DS | Markets list and discovery |
| 79 | D-16 | Trends | DS | Instrument detail and bars chart |
| 80 | D-17 | Trends | DS | News, suggestions and official indicators |
| 81 | D-18 | Capital | DS | Overview and investment management |
| 82 | D-19 | Capital | DS | Income and expense entry |
| 83 | D-20 | Capital | DS | Category budgets |
| 84 | D-21 | Capital | DS | Receipt scan and draft review |
| 85 | D-22 | Goals | DS | Goals and contributions |
| 86 | D-23 | Pro | DS | Paywall, trial and purchase recovery |
| 87 | D-24 | Pro | DS | Extended history and locked states |
| 88 | D-25 | Pro | DS | Watchlists and price alerts |
| 89 | D-26 | Pro | DS | Assistant conversation in Trends |
| 90 | D-27 | Launch | DS | Usability and accessibility review |
| 91 | D-28 | Launch | DS | Store listing visual assets |
