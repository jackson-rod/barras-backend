# ADR-0041: Passkeys on webauthn-rs

Status: Accepted
Date: 2026-12-15

## Context

- ADR-0038 makes the passkey the first way to sign in: a WebAuthn credential that the phone keeps, bound to the app's domain, of which the server keeps the public key and the id.
- Verifying a WebAuthn answer means reading CBOR and COSE keys, checking the client data, the relying party's hash, the flags, the signature and the counter. Barras does not write that itself.
- The BAR-14 spec weighed three Rust libraries. webauthn-rs 0.6.3 has no OpenSSL in its tree and no advisory; webauthn_rp carries three advisories with no fix in the majors it takes; passkey-auth is clean but months old, its releases days apart.
- webauthn-rs and four crates it brings, `webauthn-rs-core`, `webauthn-rs-proto`, `webauthn-attestation-ca` and `crypto-glue`, are under MPL-2.0, which `deny.toml`'s allowlist lacks. The owner allowed the exception for these five alone, on the condition that the rest of the tree is clean (BAR-14 spec, question 3).
- BAR-95's spike checked the tree: 41 new packages, none OpenSSL, `cargo deny` clean, second majors of `base64`, `nom`, `rand_chacha`, `sha1`, `synstructure` and `thiserror` with `thiserror-impl`, none with an advisory (BAR-95 plan S2, R10).
- The library keeps a passkey as a `Passkey`, which it writes and reads as JSON, and a ceremony's state as a value the server must keep between the options and the finish. It keeps no memory of a ceremony: a state used twice is accepted twice (BAR-95 plan S1).

## Decision

- **The library.** webauthn-rs, pinned to `=0.6.3`, with `default-features = false` and the features `conditional-ui`, for the discoverable sign-in, and `danger-allow-state-serialisation`, so that a ceremony's state can be kept in Valkey between its two requests.
- **Where it lives.** In `barras-adapter-crypto` alone, as identity's `PasskeyVerifier`: `Passkeys`, for the `RelyingParty` it is built with. `deny.toml` bans `webauthn-rs` outside that crate, and each of the four other crates outside its parents in the library, so that no crate reaches it past the ban.
- **The licence.** MPL-2.0 is allowed for the five crates alone, each through `[[licenses.exceptions]]`. MPL-2.0 is copyleft by file: a change to one of their files would be published under it; Barras links them unchanged. Another crate under MPL-2.0 is refused, and reviewed for itself.
- **The record.** A passkey is stored as the library's JSON of its `Passkey`, its credential id, public key and counter, which only the crypto adapter reads; the credential id is also a column of its own, for the lookup. A record and the test key that made it are committed in the crypto adapter's tests: a change of the library's version must still read that record and verify a signature of its key against it, or every stored passkey would be locked out.
- **The options and the answers.** The options the app receives are the `publicKey` member of the library's, in the W3C's JSON: registration's require a discoverable key (`residentKey` `required`), and sign-in's carry no `mediation`, which is the browser's. The app's answer reaches identity as bytes; the adapter rebuilds the library's types from them, and refuses a registration whose answer names another credential than the one attested.
- **Errors.** Every refusal of the library is `PASSKEY_INVALID`. A state or a record the library cannot read is `IDENTITY_UNAVAILABLE`, its cause a sentence of a fixed set, never the library's or serde's text, which can quote what it read.
- **A ceremony is spent before the reads of its finish.** Each finish takes the ceremony from Valkey first, once, success or failure, and every read of Postgres follows: so the reads are bounded by the options routes' limit, 60 a minute from one client (BAR-95 plan R2).
- **Registration needs a recent sign-in.** A passkey is registered only while the access token's session started at most 10 minutes ago, so that an access token stolen later in its session cannot add a passkey of its own. It narrows the gap and does not close it: a token stolen within its session's first 10 minutes still can, until the Perfil stage lists and removes passkeys (BAR-95 plan Q2).
- **The association files.** `barras-api` serves `/.well-known/apple-app-site-association` and `/.well-known/assetlinks.json` itself, through a door of its own outside `/api/v1`, built from its configuration; the domain routes the path to it, and never redirects (BAR-95 plan R8, R9).
- **Staging's relying party is its own API host**, with its `https://` origin. A passkey is bound to its relying party, so staging's never work on production, nor production's on staging. Production's is the root domain of ADR-0038 (BAR-95 plan Q3).

## Consequences

- An update of webauthn-rs is a decision: the pin stops it at review, and the committed record's test fails when the new version cannot read the old records.
- Five crates under MPL-2.0 are in the release build. An update that brings another, or a file of theirs changed in a fork, needs the owner again.
- The library logs with `tracing`, under targets that begin with `webauthn_rs`, `webauthn_rs_core`, `webauthn_attestation_ca` and `crypto_glue`; `webauthn-rs-proto` logs nothing. On an answer it refuses it logs `warn` and `error` events, most naming a length, a flag or an algorithm; but an authenticator data its parser refuses, a sign-in's or one inside a registration's attestation, is logged at `error` with the parser's error, whose `Debug` formats the bytes it had left to read: a part of the request's body, which ADR-0015 keeps out of the logs. So the logs drop every event and span under those targets, at every level and in both formats (`build_subscriber` of `barras-bootstrap`). What is lost is the library's reason for a refusal, for which the answer's `PASSKEY_INVALID` stands.
- At `debug` and `trace` the library's events also format a ceremony's state, the platform's answer and the credential's data. They are dropped with the rest, so no `LOG_LEVEL` writes them.
- The library's error for a registration of a credential its options excluded is the same as for an algorithm the options did not offer, so the use case checks that the credential is new itself, before the library (BAR-95 plan R4).
- A sign-in's counter guards hardware keys alone: iCloud Keychain and Google Password Manager keep it at 0, and two sign-ins at once with one synced passkey can both pass.
