---
paths:
  - "crates/modules/settings/**"
  - "**/src/settings/**"
  - "apps/ingest/src/notify.rs"
  - "apps/ingest/src/device_tokens.rs"
  - "apps/ingest/src/push_receipts.rs"
  - "**/expo_push.rs"
  - "**/tests/**/*settings*.rs"
  - "**/src/settings.rs"
  - "**/tests/**/*device_tokens*.rs"
  - "**/tests/**/*push*.rs"
---

# Settings and push notifications

## Outside systems

- Settings' `PushSender` is `ExpoPushSender` of `crates/adapters/providers/src/expo_push.rs`, the provider `expo_push`, which posts the notifications to Expo's push service at its URL with the access token of an Expo robot user, through the template's `post_json`: at most 100 messages a request, each `{"to", "title", "body"}`, a longer list in requests of 100, one after the other. It reads each message's result, in order, by its `status` and `details.error` alone: `ok` is taken; `DeviceNotRegistered` is unregistered, and the use case deletes that token; `MessageTooBig`, `MessageRateExceeded`, `MismatchSenderId` and `InvalidCredentials` are refusals of their own, any other code `other`. The result's `message` is never read, since it quotes the token. A count of results other than the count of messages is `PROVIDER_UNEXPECTED_RESPONSE`. A `ProviderError` of the first request makes the send `PUSH_UNAVAILABLE`, or `PUSH_REFUSED` when it is a 401 or a 403, with it as its source. One of a later request sends nothing more, logs `a request of the push notifications failed after an earlier one was taken` at `warn` with its `code`, and leaves its messages and those after it refused `unanswered`: the service took the earlier requests, and an error would invite a retry that sends them twice (ADR-0044; BAR-31 plan S3, S6).
- `ExpoPushSender` is settings' `PushReceipts` too: it posts at most 1,000 tickets to `getReceipts`, beside the send's path, and reads each receipt by its `status` and `details.error` alone, as a send's results, never its `message`. A ticket with no receipt is left out: Expo does not tell one not ready from one it no longer keeps. A ticket is no credential, and is kept in `barras.push_tickets` with the session, never with the token (BAR-57 plan R11).
- `barras-ingest notify <user id> <kind>`, of `apps/ingest/src/notify.rs`, is the operator's test of the push notifications: it sends one person a fixed test notification, in their language, through settings' `SendNotification`, to the push tokens of their live sessions, the 10 used last as of any notification (`MOST_PHONES`), unless they turned the kind off. The user id is a canonical UUID and the kind one of the four codes of a notification, `price_alerts`, `trends`, `news` or `goals`; anything else, or another count of arguments, is the usage error, exit 2. Its configuration, `NotifyConfig`, reads `APP_ENV`, `INGEST_DATABASE_URL`, `INGEST_EXPO_PUSH_URL` and `INGEST_EXPO_ACCESS_TOKEN`, by the rules of the service's `IngestConfig`: one line per problem on standard error, naming the variable, never the value, and exit 1. With `APP_ENV` `production` it exits 1 with `notify is refused in production`, before it connects to anything. It builds a pool of one connection, `DeviceTokenRepository` with identity's lifetimes, and `ExpoPushSender` with the user agent `barras-ingest/<version>` and a registry of its own, which nothing serves, so `expo_push`'s metrics are counted and never read. It prints one line to standard output and exits 0: `sent: <n> taken, <n> refused (<codes>), <n> unregistered`, the codes only when any was refused, each refusal's own, `message_too_big`, `message_rate_exceeded`, `mismatch_sender_id`, `invalid_credentials`, `other` or `unanswered`, joined by `, `, then `, <n> unregistered not deleted` when the store could not delete them, and `, <n> taken whose receipt will not be read` when it could not keep their tickets; `nothing sent: the kind is turned off`; or `nothing sent: no live session has a push token`. A failure prints `the notification was not sent: <code>` to standard error and exits 1, as a standard output it cannot write to does. No line names a token, an address or the person. Staging runs it as a one-off task of the ingest family, as `infra/README.md` says (BAR-31 plan S8, S9, S13).

## Jobs

They run under the runner of `jobs.md`.

- The push tokens' job, of `apps/ingest/src/device_tokens.rs`: `prune_device_tokens`, daily at 03:30, after `prune_ingest_runs`, with `RetryPolicy::STANDARD` and `STANDARD_DEADLINE`, runs settings' `PruneDeviceTokens` on its store, `DeviceTokenRepository` with identity's lifetimes, and its clock. It deletes the push tokens of the sessions no longer live, which a notification no longer reaches, logs `the push tokens of ended sessions were deleted` at `info` with how many, never whose, and fails `SETTINGS_UNAVAILABLE` when the store does (BAR-31 plan S10). It forgets the tickets of 24 hours ago and more too, `old_tickets` in that line, since it runs whether Expo is configured or not (BAR-57 plan R11).
- The receipts' job, of `apps/ingest/src/push_receipts.rs`: `read_push_receipts`, every 15 minutes, with `RetryPolicy::STANDARD` and `STANDARD_DEADLINE`, runs `ReadPushReceipts` while Expo is configured. It asks for the receipts of 15 minutes to 24 hours after the send, and deletes the token of a phone that no longer has the app, unless its session kept one since. It logs `the receipts of the notifications were read` at `info` with its counts and `notifications sent were not delivered` at `warn` by `code`, never whose, and fails `PUSH_UNAVAILABLE`, `PUSH_REFUSED` or `SETTINGS_UNAVAILABLE` (BAR-57 plan R11).
