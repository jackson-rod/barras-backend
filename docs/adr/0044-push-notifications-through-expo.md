# ADR-0044: Push notifications through Expo's service

Status: Accepted
Date: 2026-12-20

## Context

- Later stages tell a person about prices, trends, news and goals with a push notification. The design left the provider to the settings spec (design §15).
- iOS and Android each have their own service, APNs and FCM, with its own protocol, keys and format. The app is built on Expo, whose service takes one token and one request for both, and holds the credentials of the two.
- The providers' template only makes GET requests, each safe to repeat (ADR-0035). Sending a push is neither.
- A push has text written by the server, while the app owns every other text (ADR-0005). ADR-0039 made the one exception, for the emails and the consent.
- A spike showed that Expo's service answers 200 even when a message fails, with one result for each message, whose text quotes the push token.

## Decision

- **Expo's push service sends the notifications**, behind the port `PushSender` of settings. Only its adapter knows the provider. The service's enhanced security is on, so a send also needs the access token of `INGEST_EXPO_ACCESS_TOKEN`. It is a robot user's, with the least role that can send, never a person's, which acts on everything that person can reach.
- **One use case sends.** `SendNotification` checks the person's preference, picks the language and reads the tokens. A stage that has something to tell reaches it through a port of its own and a bridge, and never sends by itself.
- **A push token belongs to a session.** Only the tokens of live sessions are used, and a daily job deletes those of the sessions that ended. A token is never logged, quoted or returned.
- **The template gains a POST of JSON.** It tries again a connection that could not be opened, a 429 and a 5xx, with the template's waits. It never tries again a timeout, or an exchange that breaks off once the connection is open: the service may have taken the message, and one notification twice is worse than one lost.
- **The adapter reads the result of each message** and keeps its code alone. `DeviceNotRegistered` deletes the token.
- **Receipts wait** for the first stage that sends. It came: the [BAR-57 plan](../plans/BAR-57-lists-and-alerts.md), R11, says how they are read.
- **The server writes the text**, in Spanish and English, Spanish while the person has chosen no language. The Spanish text of a notification joins the exception of ADR-0039.
- **A notification says nothing private.** It shows on a locked screen: never what the person owns or how much, and never advice (ADR-0022).

## Consequences

- One integration reaches both systems, and the server holds no key of Apple's or Google's.
- The service is free and promises no level of service. A notification can be lost or late, so the app always shows the same thing inside.
- Expo reads the text of each notification on its way, outside Colombia, which the privacy policy must say and a contract must cover (BAR-60).
- Leaving Expo means a new adapter, and new tokens from every phone.
- Until receipts are read, a token of an app that was removed stays until a day after its session ends, and a session ends after 30 days unused at most.
- The testkit's recorded source must also check the body of a request.
