# ADR-0060: Pro follows the account, whatever sold it

Status: Proposed
Date: 2026-12-26

## Context

- ADR-0023 sells Pro through the stores alone, with RevenueCat, and says that it cannot be sold outside them. The stores keep a part of each sale, 15 % for a small seller.
- The owner decided on 2026-12-26 to launch with the stores and RevenueCat, and to sell on the web afterwards.
- In Colombia, an iPhone app may use a subscription bought on the web if it sells it inside too, and may not link to the web's payment. Google Play asks for its own payment inside the app, and forbids the link as well.
- RevenueCat's notices arrive twice, out of order or not at all.

## Decision

- **Pro belongs to the Barras account.** Somebody is Pro while one of their subscriptions gives access, wherever they bought it.
- **At launch Pro is sold in the App Store and Google Play, through RevenueCat.** The web comes later, as one more origin of a subscription.
- **A notice says that something changed, never what.** The server reads the subscription again from who sold it, and keeps what it read, with its end.
- The app never unlocks Pro, and never links to a payment outside its store where the store forbids it.
- The trial is the store's own offer.
- A person who leaves Pro goes back to Lite when what they paid ends, and loses nothing they saved.

## Consequences

- Selling on the web needs a new gateway and its notices, and no change to who is Pro.
- Each notice costs a request to RevenueCat, and a purchase waits while RevenueCat is down.
- A person may pay twice, in a store and on the web. The screen of the subscription has to show where each one is managed.
- This supersedes ADR-0023. What it said of the plans, the events and the change of plan goes on here and in the BAR-53 spec.
