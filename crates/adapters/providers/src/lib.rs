//! The outbound adapters of Barras: one provider for each outside source (ADR-0012), each built
//! from one template (BAR-6 spec §4.3).
//!
//! - [`ProviderClient`] is the template's HTTP client: HTTP/1.1 over rustls, on `ring`, with the
//!   operating system's root certificates; a connect timeout of 2 seconds and a request timeout of
//!   10 seconds unless the provider sets its own ([`ClientSettings`]); the [`UserAgent`] of the
//!   binary that runs it, as `barras-ingest/<version>`, naming no person and no company; no
//!   proxy; no redirect followed; a body of at most 8 MiB; only `https` URLs, or `http` ones on a
//!   loopback host, as a recorded source's.
//! - A GET, idempotent, is made again after a timeout, a connection error, a 5xx or a 429: at most
//!   three attempts in all, each after a wait of full jitter up to 250 ms, doubled for each retry.
//!   A 429's `Retry-After` is waited for up to 30 seconds; a longer one goes back to the caller at
//!   once.
//! - A POST of JSON ([`ProviderClient::post_json`]) carries a [`BearerToken`], whose header is
//!   marked sensitive and whose `Debug` shows `******`, and the same bytes on every attempt. It may
//!   act twice, so it is made again, by the same rule, only when the provider cannot have taken
//!   it: no connection, a 5xx or a 429; an answer that did not come in time, or an exchange that
//!   broke off once the connection was open, goes back to the caller at once.
//! - [`ProviderError`] says why a request failed, with a stable code: `PROVIDER_TIMEOUT`,
//!   `PROVIDER_UNAVAILABLE`, `PROVIDER_RATE_LIMITED`, `PROVIDER_REJECTED`,
//!   `PROVIDER_UNEXPECTED_RESPONSE` or `PROVIDER_INSECURE_ORIGIN`. Its sentence quotes no body, no
//!   query, no header and no URL.
//! - [`StreamClient`] is the template's stream: a websocket over the same TLS, which a source that
//!   speaks 1.2 alone joins too; only `wss` URLs ([`StreamUrl`]), or `ws` ones on a loopback host;
//!   a connect timeout of 2 seconds and 10 for the handshake; a message of at most 64 KiB; and an
//!   end after 30 seconds without a frame, `PROVIDER_TIMEOUT`, unless the provider sets its own
//!   ([`StreamSettings`]). Each connection counts once in the metrics, and connecting again is the
//!   caller's.
//! - Each provider declares the [`Attribution`] its source requires. Those of the rates,
//!   [`TRM_ATTRIBUTION`] and [`USD_PAIRS_ATTRIBUTION`], the headlines',
//!   [`EL_ESPECTADOR_ATTRIBUTION`], the official figures', [`OECD_ATTRIBUTION`], and the banks',
//!   [`BANK_RATES_ATTRIBUTION`], are read without a provider too, by the app that shows them and
//!   fetches none.
//! - The metrics live in the registry the composition root hands in ([`ProviderMetrics`]):
//!   `provider_requests_total`, by provider and outcome, and `provider_request_seconds`, by
//!   provider. Each attempt counts as a request.
//! - [`SmtpMailer`] sends email over SMTP, as the provider `smtp`, to the server of an
//!   [`SmtpUrl`]: TLS from the first byte for `smtps://`; STARTTLS for `smtp://`, which only a
//!   loopback host may go without, when its server offers none. It builds each [`OutgoingEmail`]
//!   once, with a `Message-ID` of its own, and sends the same bytes on every attempt: at most three,
//!   each within the send's deadline of its [`SmtpSettings`], after a reply 4xx, a session that
//!   ended early or a deadline passed; a reply 5xx is `PROVIDER_REJECTED` at once.
//! - [`KeySetSource`] reads the key set that signs Apple's or Google's ID tokens, as the provider
//!   `apple_keys` or `google_keys`, from the set's whole URL, which [`SourceUrl`] reads by the
//!   rule of every provider's URL: [`PublishedKeys`], every key as published, its members as
//!   [`JsonWebKey`]. Which keys a token may be verified with is the crypto adapter's decision, not
//!   this one's.
//! - [`TrmProvider`] reads the 30 latest periods of the TRM, as the provider `datos_gov_co`, from
//!   the dataset of datos.gov.co at its [`SourceUrl`]: each row the indicators module's
//!   `TrmPeriod`, in pesos, its days at midnight and its value an exact decimal, or the document
//!   is refused.
//! - [`UsdPairsProvider`] reads the latest rates of the dollar, as the provider `open_er_api`, from
//!   the document of ExchangeRate-API at its [`SourceUrl`]: [`UsdRates`], the document's time and
//!   the units per dollar of each currency asked for that it carries, each read from its text into
//!   a decimal, never through a float.
//! - [`OecdProvider`] is indicators' `SeriesSource`, as the provider `oecd`: it reads a series of
//!   DANE's as the OECD republishes it, in SDMX-JSON 1.0, under the API at its [`SourceUrl`]. A
//!   document of another series, or whose values it cannot place in their periods, is refused; a
//!   period that is no month, or a value the source leaves out, is the module's to judge.
//! - [`BankRatesProvider`] is indicators' `BankRateSource`, as the provider `bank_rates`: it reads
//!   the rows of the banks and the accounts Barras keeps from the dataset of datos.gov.co at its
//!   [`SourceUrl`], and refuses an answer that reaches its limit of 2,000 rows, gives a rate twice or
//!   labels an account otherwise. A row of another bank or account is passed over.
//! - [`ElEspectadorProvider`] is news' `HeadlineSource`, as the provider `el_espectador`: it reads the
//!   RSS feed of El Espectador at its [`SourceUrl`], in XML, a body of at most 2 MiB, and keeps the
//!   title, the link and the date of each item, never the text of an article (ADR-0021).
//! - [`BitstampRest`] reads the prices of crypto from Bitstamp's REST API at its [`SourceUrl`], as
//!   the provider `bitstamp_rest`: the ticker, a [`BitstampTicker`] for every pair, and a pair's
//!   bars by the page, [`BitstampBars`], of which a 404 is an answer, the pair unknown. Its
//!   attempts start at least 250 ms apart, whoever shares it.
//! - [`BitstampStream`] reads the trades from Bitstamp's websocket at its [`StreamUrl`], as the
//!   provider `bitstamp_stream`: each connection's [`BitstampTrades`], whose own task sends the
//!   source's heartbeat every 10 seconds. Both hand every number over as the text the source wrote.
//! - [`ExpoPushSender`] is settings' `PushSender`, as the provider `expo_push`: it posts the
//!   notifications to Expo's push service at its [`SourceUrl`], with the robot user's access token
//!   as a [`BearerToken`], in requests of at most 100 messages, one after the other, and reads each
//!   message's result, in order, by its code alone, since the service's text quotes the token. The
//!   first request failing makes the send `PUSH_UNAVAILABLE`, or `PUSH_REFUSED` for a 401 or a 403; a later one leaves its messages and
//!   those after it refused `Unanswered`, and sends nothing more.
//!
//! Behind the `testing` feature, [`sample::SampleProvider`] reads one JSON document: the template's
//! shape, for the tests of the crates that run a provider.

mod attribution;
mod bank_rates;
mod bearer;
mod bitstamp;
mod client;
mod el_espectador;
mod error;
mod exact;
mod expo_push;
mod key_sets;
mod metrics;
mod oecd;
mod pace;
mod retry;
mod revenuecat;
#[cfg(any(test, feature = "testing"))]
pub mod sample;
mod smtp;
mod source_url;
mod stream;
mod trm;
mod usd_pairs;

pub use attribution::Attribution;
pub use bank_rates::{ATTRIBUTION as BANK_RATES_ATTRIBUTION, BankRatesProvider};
pub use bearer::{BearerToken, NotABearerToken};
pub use bitstamp::{
    ATTRIBUTION as BITSTAMP_ATTRIBUTION, BitstampBar, BitstampBars, BitstampFrame, BitstampRest,
    BitstampStep, BitstampStream, BitstampTicker, BitstampTickers, BitstampTrade, BitstampTrades,
};
pub use client::{BuildError, ClientSettings, NotAUserAgent, ProviderClient, UserAgent};
pub use el_espectador::{ATTRIBUTION as EL_ESPECTADOR_ATTRIBUTION, ElEspectadorProvider};
pub use error::{Cause, ProviderError};
pub use expo_push::ExpoPushSender;
pub use key_sets::{JsonWebKey, KeySetSource, PublishedKeys};
pub use metrics::ProviderMetrics;
pub use oecd::{ATTRIBUTION as OECD_ATTRIBUTION, OecdProvider};
pub use revenuecat::{RevenueCat, RevenueCatProject};
pub use smtp::{
    NotAnAddress, OutgoingEmail, SmtpBuildError, SmtpMailer, SmtpSettings, SmtpUrl, SmtpUrlError,
};
pub use source_url::{SourceUrl, SourceUrlError, StreamUrl};
pub use stream::{StreamClient, StreamConnection, StreamMessage, StreamSettings};
pub use trm::{ATTRIBUTION as TRM_ATTRIBUTION, TrmProvider};
pub use usd_pairs::{ATTRIBUTION as USD_PAIRS_ATTRIBUTION, UsdPairsProvider, UsdRates};

// Taken for its features, not code; named so that cargo never reports it as an unused dependency.
use workspace_hack as _;

#[cfg(test)]
mod tests;
