//! Why a request to a provider failed: a fixed sentence and a stable code for each case, and, for
//! the logs, what lay behind it in the adapter's own words.

use std::fmt;
use std::time::{Duration, SystemTime};

use reqwest::StatusCode;
use reqwest::header::{HeaderMap, RETRY_AFTER};
use thiserror::Error;

/// Why a request to a provider failed (ADR-0012), or a send to the SMTP server. Each case has a
/// stable code, which a job's run keeps; its sentence is fixed and quotes nothing that the request
/// carried or the source sent: no body, no query, no header, no address, no reply's text.
#[derive(Debug, Error)]
pub enum ProviderError {
    /// No answer in time: no connection within the connect timeout, or no whole answer within the
    /// request timeout; for the mailer, no answer to the message within the send's deadline.
    #[error("the provider did not answer in time")]
    Timeout(#[source] Cause),
    /// The provider could not be reached, the exchange broke off, or it answered with a 5xx; for
    /// the mailer, a reply 4xx, or a session that ended before the server took the message.
    #[error("the provider is unavailable")]
    Unavailable(#[source] Cause),
    /// The provider limited the rate of requests, with a 429.
    #[error("the provider limited the rate of requests")]
    RateLimited {
        /// How long the provider asked to wait, when its `Retry-After` said.
        retry_after: Option<Duration>,
    },
    /// The provider refused the request with a 4xx other than 429, or the SMTP server with a reply
    /// 5xx: asking again would not help.
    #[error("the provider refused the request with the status {status}")]
    Rejected {
        /// The status of the answer.
        status: u16,
    },
    /// The provider answered what the adapter cannot read: a status it does not expect, a body
    /// over the limit, or one that is not the document expected. A request whose own body cannot
    /// be written as JSON, a fault of the code that asks, is refused with it too, before any
    /// attempt, so that it needs no code of its own.
    #[error("the provider answered what the adapter cannot read")]
    UnexpectedResponse(#[source] Cause),
    /// The URL is not `https`, or `wss` for a stream, nor `http` or `ws` on a loopback host: refused
    /// before any attempt, since it would carry the request, a key in its query included, in the
    /// clear.
    #[error(
        "the request was not sent: its URL is not https or wss, nor http or ws on a loopback host"
    )]
    InsecureOrigin,
}

impl ProviderError {
    /// The error's stable `SCREAMING_SNAKE_CASE` code, which a run's record keeps: public API, so
    /// renaming one is a breaking change.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Timeout(_) => "PROVIDER_TIMEOUT",
            Self::Unavailable(_) => "PROVIDER_UNAVAILABLE",
            Self::RateLimited { .. } => "PROVIDER_RATE_LIMITED",
            Self::Rejected { .. } => "PROVIDER_REJECTED",
            Self::UnexpectedResponse(_) => "PROVIDER_UNEXPECTED_RESPONSE",
            Self::InsecureOrigin => "PROVIDER_INSECURE_ORIGIN",
        }
    }
}

/// What lay behind a [`ProviderError`], in a phrase of the adapter's own. The HTTP client's error
/// is never kept, since its text names the URL, query included, where a key can sit; nor is the
/// JSON parser's, which quotes the body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cause(Kind);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// No connection within the connect timeout, this long.
    NoConnectionWithin(Duration),
    /// No whole answer within the request timeout, this long.
    NoAnswerWithin(Duration),
    /// No connection: refused, no address for the host, or no TLS handshake.
    ConnectionFailed,
    /// The exchange broke off before the whole answer arrived.
    ExchangeFailed,
    /// An answer with this status.
    Status(u16),
    /// A body longer than this many bytes, the limit.
    TooLarge(usize),
    /// A body that is not JSON, from this line and column.
    NotJson { line: usize, column: usize },
    /// JSON, but not the document expected, from this line and column.
    NotTheDocument { line: usize, column: usize },
    /// JSON, but a value the caller asked for is not an exact decimal: not a number, or one of
    /// more digits than a decimal holds. Its place is not kept, since the caller reads it after
    /// the document.
    NotAnExactDecimal,
    /// A body that ends before the document does.
    CutShort,
    /// A body that is not XML, from this byte, or that names there an entity XML does not define.
    NotXml { byte: u64 },
    /// XML, but not an RSS feed: it has no channel.
    NotAFeed,
    /// An SMTP session that ended before the server took the message, with no reply to say why:
    /// no connection, no TLS, no STARTTLS where it is required, or the connection lost.
    SessionEnded,
    /// A request's body that cannot be written as JSON, as a map whose keys are not strings.
    BodyNotJson,
    /// JSON, but its results do not count the messages of the request: one result per message,
    /// in order, is the document a sender reads.
    ResultsMiscounted,
    /// A subscription, or a list of them, that is not whole: one that Barras cannot read, one that
    /// comes twice, or pages that lead nowhere or never end.
    NotTheSubscriptions,
    /// JSON, but not the one series asked for.
    NotTheSeries,
    /// JSON, but a value of the series names no period, or two name one.
    PeriodsMisnumbered,
    /// JSON, but as many rows as the request allows: others may be missing.
    RowsAtTheLimit,
    /// JSON, but an account has another label than the one its rates are kept under.
    AccountRelabelled,
    /// JSON, but it gives a rate twice.
    RateTwice,
    /// A stream that sent no frame for this long, the limit.
    SilentFor(Duration),
    /// A stream's message, or a frame of one, longer than this many bytes, the limit.
    MessageTooLong(usize),
    /// A stream's message that is not text.
    NotText,
    /// An answer or a frame that is not the websocket protocol's.
    NotAWebSocket,
}

impl Cause {
    pub(crate) fn new(kind: Kind) -> Self {
        Self(kind)
    }

    /// What lay behind the error, which decides whether a request that must not reach the
    /// provider twice may be made again.
    pub(crate) fn kind(&self) -> Kind {
        self.0
    }
}

impl fmt::Display for Cause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Kind::NoConnectionWithin(timeout) => write!(f, "no connection within {timeout:?}"),
            Kind::NoAnswerWithin(timeout) => write!(f, "no whole answer within {timeout:?}"),
            Kind::ConnectionFailed => f.write_str("the connection could not be opened"),
            Kind::ExchangeFailed => f.write_str("the exchange broke off before the whole answer"),
            Kind::Status(status) => write!(f, "the answer had the status {status}"),
            Kind::TooLarge(limit) => write!(f, "the body is longer than {limit} bytes"),
            Kind::NotJson { line, column } => {
                write!(f, "the body is not JSON, from line {line}, column {column}")
            }
            Kind::NotTheDocument { line, column } => write!(
                f,
                "the body is not the document expected, from line {line}, column {column}"
            ),
            Kind::NotAnExactDecimal => f.write_str(
                "the body is not the document expected: a value asked for is not an exact decimal",
            ),
            Kind::CutShort => f.write_str("the body ends before the document does"),
            Kind::NotXml { byte } => write!(f, "the body is not XML, from byte {byte}"),
            Kind::NotAFeed => {
                f.write_str("the body is not the document expected: it is no RSS feed")
            }
            Kind::BodyNotJson => f.write_str("the request's body could not be written as JSON"),
            Kind::NotTheSubscriptions => f.write_str(
                "the body is not the document expected: it is not the whole list of subscriptions",
            ),
            Kind::ResultsMiscounted => f.write_str(
                "the body is not the document expected: its results do not count the messages sent",
            ),
            Kind::NotTheSeries => f.write_str(
                "the body is not the document expected: it holds not the one series asked for",
            ),
            Kind::PeriodsMisnumbered => f.write_str(
                "the body is not the document expected: a value names no period, or two name one",
            ),
            Kind::RowsAtTheLimit => f.write_str(
                "the body is not the document expected: it holds as many rows as were allowed",
            ),
            Kind::AccountRelabelled => {
                f.write_str("the body is not the document expected: an account has another label")
            }
            Kind::RateTwice => {
                f.write_str("the body is not the document expected: it gives a rate twice")
            }
            Kind::SilentFor(limit) => write!(f, "no frame within {limit:?}"),
            Kind::MessageTooLong(limit) => {
                write!(f, "a message is longer than {limit} bytes")
            }
            Kind::NotText => f.write_str("a message is not text"),
            Kind::NotAWebSocket => f.write_str("the source does not speak the websocket protocol"),
            Kind::SessionEnded => {
                f.write_str("the session ended before the server took the message")
            }
        }
    }
}

impl std::error::Error for Cause {}

/// The error that an answer with `status` and `headers` stands for, before its body is read; none
/// for a success. `now` is the time a `Retry-After` date counts from.
pub(crate) fn error_of_status(
    status: StatusCode,
    headers: &HeaderMap,
    now: SystemTime,
) -> Option<ProviderError> {
    let code = status.as_u16();
    if status.is_success() {
        None
    } else if status == StatusCode::TOO_MANY_REQUESTS {
        Some(ProviderError::RateLimited {
            retry_after: retry_after(headers, now),
        })
    } else if status.is_server_error() {
        Some(ProviderError::Unavailable(Cause::new(Kind::Status(code))))
    } else if status.is_client_error() {
        Some(ProviderError::Rejected { status: code })
    } else {
        // A redirect, which the client does not follow, or a status no source should answer.
        Some(ProviderError::UnexpectedResponse(Cause::new(Kind::Status(
            code,
        ))))
    }
}

/// The wait that a `Retry-After` header asks for (RFC 9110, §10.2.3): a number of seconds, the
/// longest wait when it is more than a duration holds, or a date, no wait when it is `now` or
/// past. None without the header, or with one that is neither.
fn retry_after(headers: &HeaderMap, now: SystemTime) -> Option<Duration> {
    let value = headers.get(RETRY_AFTER)?.to_str().ok()?.trim();
    if !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()) {
        let seconds = value.parse().unwrap_or(u64::MAX);
        return Some(Duration::from_secs(seconds));
    }
    let date = httpdate::parse_http_date(value).ok()?;
    Some(date.duration_since(now).unwrap_or(Duration::ZERO))
}

#[cfg(test)]
mod tests {
    use std::error::Error as _;

    use reqwest::header::HeaderValue;

    use super::*;

    /// A fixed time, a whole number of seconds after the epoch, as a `Retry-After` date is.
    fn now() -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000)
    }

    fn code_of(status: u16) -> Option<&'static str> {
        let status = StatusCode::from_u16(status).unwrap();
        error_of_status(status, &HeaderMap::new(), now()).map(|error| error.code())
    }

    fn retry_after(value: &'static str) -> Option<Duration> {
        let mut headers = HeaderMap::new();
        headers.insert(RETRY_AFTER, HeaderValue::from_static(value));
        match error_of_status(StatusCode::TOO_MANY_REQUESTS, &headers, now()) {
            Some(ProviderError::RateLimited { retry_after }) => retry_after,
            other => panic!("a 429 gave {other:?}"),
        }
    }

    /// The error and its sources, one sentence after another, as a log would write them.
    fn chain(error: &ProviderError) -> String {
        let mut sentences = vec![error.to_string()];
        let mut source = error.source();
        while let Some(cause) = source {
            sentences.push(cause.to_string());
            source = cause.source();
        }
        sentences.join(": ")
    }

    #[test]
    fn a_success_stands_for_no_error() {
        assert_eq!(code_of(200), None);
        assert_eq!(code_of(203), None);
    }

    #[test]
    fn a_5xx_means_the_provider_is_unavailable() {
        for status in [500, 502, 503, 504] {
            assert_eq!(code_of(status), Some("PROVIDER_UNAVAILABLE"), "{status}");
        }
    }

    #[test]
    fn a_429_means_the_rate_was_limited() {
        assert_eq!(code_of(429), Some("PROVIDER_RATE_LIMITED"));
    }

    #[test]
    fn another_4xx_means_the_request_was_refused_with_its_status() {
        for status in [400, 401, 403, 404, 410, 422] {
            let error = error_of_status(
                StatusCode::from_u16(status).unwrap(),
                &HeaderMap::new(),
                now(),
            );

            assert!(
                matches!(error, Some(ProviderError::Rejected { status: refused }) if refused == status),
                "{status} gave {error:?}"
            );
        }
    }

    #[test]
    fn a_redirect_or_another_status_is_an_answer_the_adapter_cannot_read() {
        for status in [301, 302, 304, 307, 308] {
            assert_eq!(
                code_of(status),
                Some("PROVIDER_UNEXPECTED_RESPONSE"),
                "{status}"
            );
        }
    }

    #[test]
    fn a_429_without_a_retry_after_says_no_wait() {
        let error = error_of_status(StatusCode::TOO_MANY_REQUESTS, &HeaderMap::new(), now());

        assert!(matches!(
            error,
            Some(ProviderError::RateLimited { retry_after: None })
        ));
    }

    #[test]
    fn a_retry_after_in_seconds_is_the_wait() {
        assert_eq!(retry_after("120"), Some(Duration::from_secs(120)));
        assert_eq!(retry_after("0"), Some(Duration::ZERO));
        assert_eq!(retry_after(" 7 "), Some(Duration::from_secs(7)));
    }

    #[test]
    fn a_retry_after_of_more_seconds_than_a_duration_holds_is_the_longest_wait() {
        assert_eq!(
            retry_after("99999999999999999999999"),
            Some(Duration::from_secs(u64::MAX))
        );
    }

    #[test]
    fn a_retry_after_date_is_the_wait_until_it() {
        let later = httpdate::fmt_http_date(now() + Duration::from_secs(90));

        let mut headers = HeaderMap::new();
        headers.insert(RETRY_AFTER, HeaderValue::from_str(&later).unwrap());
        let error = error_of_status(StatusCode::TOO_MANY_REQUESTS, &headers, now());

        assert!(matches!(
            error,
            Some(ProviderError::RateLimited { retry_after: Some(wait) }) if wait == Duration::from_secs(90)
        ));
    }

    #[test]
    fn a_retry_after_date_already_past_is_no_wait() {
        assert_eq!(
            retry_after("Sun, 06 Nov 1994 08:49:37 GMT"),
            Some(Duration::ZERO)
        );
    }

    #[test]
    fn a_retry_after_that_is_neither_seconds_nor_a_date_says_no_wait() {
        assert_eq!(retry_after("soon"), None);
        assert_eq!(retry_after("-5"), None);
        assert_eq!(retry_after("1.5"), None);
        assert_eq!(retry_after(""), None);
    }

    #[test]
    fn each_error_has_its_stable_code() {
        let codes = [
            ProviderError::Timeout(Cause::new(Kind::NoAnswerWithin(Duration::from_secs(10)))),
            ProviderError::Unavailable(Cause::new(Kind::ConnectionFailed)),
            ProviderError::RateLimited { retry_after: None },
            ProviderError::Rejected { status: 404 },
            ProviderError::UnexpectedResponse(Cause::new(Kind::CutShort)),
            ProviderError::InsecureOrigin,
        ]
        .map(|error| error.code());

        assert_eq!(
            codes,
            [
                "PROVIDER_TIMEOUT",
                "PROVIDER_UNAVAILABLE",
                "PROVIDER_RATE_LIMITED",
                "PROVIDER_REJECTED",
                "PROVIDER_UNEXPECTED_RESPONSE",
                "PROVIDER_INSECURE_ORIGIN",
            ]
        );
    }

    #[test]
    fn every_cause_is_a_fixed_phrase_naming_at_most_a_status_a_limit_or_a_place_in_the_body() {
        let phrases = [
            Kind::NoConnectionWithin(Duration::from_secs(2)),
            Kind::NoAnswerWithin(Duration::from_millis(200)),
            Kind::ConnectionFailed,
            Kind::ExchangeFailed,
            Kind::Status(503),
            Kind::TooLarge(1024),
            Kind::NotJson { line: 1, column: 2 },
            Kind::NotTheDocument { line: 3, column: 4 },
            Kind::NotAnExactDecimal,
            Kind::CutShort,
            Kind::NotXml { byte: 5 },
            Kind::NotAFeed,
            Kind::BodyNotJson,
            Kind::ResultsMiscounted,
            Kind::NotTheSubscriptions,
            Kind::NotTheSeries,
            Kind::PeriodsMisnumbered,
            Kind::RowsAtTheLimit,
            Kind::AccountRelabelled,
            Kind::RateTwice,
        ]
        .map(|kind| Cause::new(kind).to_string());

        assert_eq!(
            phrases,
            [
                "no connection within 2s",
                "no whole answer within 200ms",
                "the connection could not be opened",
                "the exchange broke off before the whole answer",
                "the answer had the status 503",
                "the body is longer than 1024 bytes",
                "the body is not JSON, from line 1, column 2",
                "the body is not the document expected, from line 3, column 4",
                "the body is not the document expected: a value asked for is not an exact decimal",
                "the body ends before the document does",
                "the body is not XML, from byte 5",
                "the body is not the document expected: it is no RSS feed",
                "the request's body could not be written as JSON",
                "the body is not the document expected: its results do not count the messages sent",
                "the body is not the document expected: it is not the whole list of subscriptions",
                "the body is not the document expected: it holds not the one series asked for",
                "the body is not the document expected: a value names no period, or two name one",
                "the body is not the document expected: it holds as many rows as were allowed",
                "the body is not the document expected: an account has another label",
                "the body is not the document expected: it gives a rate twice",
            ]
        );
    }

    #[test]
    fn every_error_is_a_fixed_sentence_then_its_cause() {
        let sentences = [
            ProviderError::Timeout(Cause::new(Kind::NoAnswerWithin(Duration::from_secs(10)))),
            ProviderError::Unavailable(Cause::new(Kind::Status(503))),
            ProviderError::RateLimited {
                retry_after: Some(Duration::from_secs(30)),
            },
            ProviderError::Rejected { status: 404 },
            ProviderError::UnexpectedResponse(Cause::new(Kind::TooLarge(1024))),
            ProviderError::InsecureOrigin,
        ]
        .map(|error| chain(&error));

        assert_eq!(
            sentences,
            [
                "the provider did not answer in time: no whole answer within 10s",
                "the provider is unavailable: the answer had the status 503",
                "the provider limited the rate of requests",
                "the provider refused the request with the status 404",
                "the provider answered what the adapter cannot read: the body is longer than 1024 \
                 bytes",
                "the request was not sent: its URL is not https or wss, nor http or ws on a loopback host",
            ]
        );
    }
}
