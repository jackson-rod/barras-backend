# ADR-0038: Sign-in without passwords

Status: Proposed
Date: 2026-12-12

## Context

- ADR-0009 let a person sign in with an email and a password, hashed with argon2id, or with Apple or Google. The owner decided on 2026-12-12 that Barras keeps no passwords: a person signs up with Apple, Google or a code sent to their email, and signs in from then on with a passkey.
- A passkey is a WebAuthn credential that the phone keeps, and may sync to the person's other devices through their platform account, and that biometrics or the screen lock unlock. The biometrics never leave the device; the server receives the credential's public key and its id, never a private key or a biometric.
- A passkey is bound to the domain it was registered for, its relying party id. It works only while the app uses that domain and the domain serves the app's association files, so the domain must be kept for as long as its passkeys are in use.
- iOS and Android hand an app a passkey for a domain only when that domain publishes the app's association files under `/.well-known/` at its root: `apple-app-site-association` and `assetlinks.json`. The app needs a native build to use them; Expo Go cannot.
- Apple's App Review Guidelines ask an app that offers a third-party or social login, such as Google's, to offer an equivalent login that limits the data collected to the name and the email and lets the person keep the email private (4.8), which Sign in with Apple meets; and an app that lets a person create an account must let them delete it from the app (5.1.1(v)).
- Colombia's personal data law, Ley 1581 de 2012, requires the person's prior and informed authorisation to process their personal data (Art. 9).

## Decision

- Barras owns identity, without passwords. Three ways in prove who a person is: a code sent to their email, Apple, and Google. Once in, a person can register a passkey, which then signs them in.
- **Sign-up:** Apple, Google or the email code; the person's consent to the processing of their personal data; then the offer to register a passkey; then onboarding (stage 2). No personal data is kept before the consent is given. Whether the consent screen comes before the identity step or right after it is settled by the stage 1 spec (BAR-14), with the legal review of the launch (L-01).
- **Daily sign-in:** the passkey first; Apple and Google; the email code as the fallback.
- **Recovery:** the email code signs the person in, and they register a new passkey.
- No password exists: none is stored, reset or changed, and argon2id leaves the design.
- The server keeps a passkey's public key and its credential id, never a biometric.
- The passkeys' domain is the app's domain (BAR-13), chosen once. Its two association files are served under `/.well-known/` at the root of that domain, outside `/api/v1`: the one public path outside it, an exception to ADR-0005.
- These decisions of ADR-0009 stand, restated here:
  - Apple and Google sign-in verify the provider's ID token against the provider's keys: issuer, audience, nonce and expiry. The same verified email links to one user; the email code verifies the address it was sent to.
  - The app sends `Authorization: Bearer <access token>`. Access tokens are signed JWTs that live 15 minutes.
  - Refresh tokens rotate on every use and are stored hashed. Reuse of an old one revokes the session.
  - No cookies and no CSRF.
- Left to the stage 1 spec (BAR-14) and the passkeys ticket (BAR-95): the codes' length, lifetime, attempts and storage; the routes and the tables; the WebAuthn library and its licence; how long an idle session lives; and what serves the two association files, `barras-api` through a door of its own or the hosting in front of it.

## Consequences

- Gain: the database holds no password to steal or crack, and there is no reset flow to secure.
- Cost: every sign-up or sign-in with the email code sends an email, so the email provider is on the path to signing in. An email code is a way in, so its sending and its attempts are limited (BAR-14 spec).
- One-way door: the passkeys' domain cannot change without every user registering a new passkey, and it must stay registered and serve its files for as long as its passkeys are in use. Passkeys cannot be tried on a phone until the domain serves its two files (BAR-13).
- A person who loses every passkey and access to their email, and has neither Apple nor Google sign-in, cannot get back in alone.
- Every adapter to Apple or Google has a contract test with recorded responses (ADR-0012).
- Tokens are never logged (ADR-0015) and never appear in a URL (ADR-0011).
- Entitlements travel in the token (ADR-0010).
- ADR-0009 is superseded by this record; its Decision is not rewritten (ADR-0001).
