//! Why Valkey could not be used: for a command, a fixed sentence with what lay behind it in the
//! adapter's own words, for the logs; for the readiness check, a sentence of a fixed set alone.

use std::error::Error as StdError;
use std::fmt;

use redis::{ErrorKind, ParsingError, RedisError};
use thiserror::Error;

/// Why a command to Valkey failed. The sentence is fixed and quotes no value, and its source, a
/// [`Cause`], says what lay behind it in a phrase of the adapter's own.
#[derive(Debug, Error)]
pub enum ValkeyError {
    /// No answer within the command's limit, waiting for a connection included: Valkey is down,
    /// restarting, too busy, or refusing the client's password (plan, refinement 1).
    #[error("Valkey did not answer within 1 second")]
    NoAnswerInTime,
    /// The connection could not be opened, or broke.
    #[error("the connection to Valkey failed")]
    ConnectionFailed(#[source] Cause),
    /// Valkey answered with an error, as for a command it does not allow.
    #[error("Valkey refused the command")]
    Refused(#[source] Cause),
    /// Valkey answered what the adapter cannot read: the reply of another server, or data that
    /// something other than this adapter wrote.
    #[error("Valkey answered what the adapter cannot read")]
    Unreadable(#[source] Cause),
    /// The driver failed before anything reached Valkey.
    #[error("the Valkey client failed")]
    ClientFailed(#[source] Cause),
}

impl ValkeyError {
    /// An answer this adapter cannot read, for the reason given: a fixed phrase of its own, which
    /// quotes nothing of the answer.
    pub(crate) fn unreadable(reason: &'static str) -> Self {
        Self::Unreadable(Cause(Kind::Unexpected(reason)))
    }
}

#[cfg(any(test, feature = "testing"))]
impl ValkeyError {
    /// The error of a command Valkey refused with the error code `code`, such as `LOADING`, as
    /// the adapter makes it of the server's answer: for the tests of the crates that tell
    /// refusals apart by their code, which have no server to refuse them. A `code` that is not
    /// one word of upper-case letters is left out, as the server's would be.
    pub fn refused_with(code: &str) -> Self {
        let code = Some(code).filter(|code| is_error_code(code));
        Self::Refused(Cause(Kind::Server(code.map(str::to_owned))))
    }
}

impl From<ParsingError> for ValkeyError {
    fn from(_: ParsingError) -> Self {
        Self::Unreadable(Cause(Kind::UnexpectedType))
    }
}

impl From<RedisError> for ValkeyError {
    /// Keeps the kind of `error`, and the server's error code, never its text.
    fn from(error: RedisError) -> Self {
        match error.kind() {
            ErrorKind::Io => {
                let kind = if error.is_connection_refusal() {
                    Kind::ConnectionRefused
                } else if error.is_timeout() {
                    Kind::TimedOut
                } else if error.is_connection_dropped() {
                    Kind::Dropped
                } else {
                    Kind::InputOutput
                };
                Self::ConnectionFailed(Cause(kind))
            }
            ErrorKind::Server(_) | ErrorKind::Extension | ErrorKind::AuthenticationFailed => {
                let code = error.code().filter(|code| is_error_code(code));
                Self::Refused(Cause(Kind::Server(code.map(str::to_owned))))
            }
            ErrorKind::Parse | ErrorKind::UnexpectedReturnType => {
                Self::Unreadable(Cause(Kind::UnexpectedType))
            }
            ErrorKind::RESP3NotSupported => Self::ClientFailed(Cause(Kind::NoResp3)),
            _ => Self::ClientFailed(Cause(Kind::Driver)),
        }
    }
}

/// What lay behind a [`ValkeyError`], in a phrase of the adapter's own, with the server's error
/// code when it gave one. The driver's error is never kept: its text can quote the server's,
/// which can quote a command's arguments, a password among them, as Valkey's answer to a `HELLO`
/// it does not know does (`ERR unknown command 'HELLO', with args beginning with: '3' 'AUTH' …`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cause(Kind);

#[derive(Debug, Clone, PartialEq, Eq)]
enum Kind {
    ConnectionRefused,
    TimedOut,
    Dropped,
    InputOutput,
    /// The server's error code, when it is one.
    Server(Option<String>),
    UnexpectedType,
    Unexpected(&'static str),
    NoResp3,
    Driver,
}

impl Cause {
    /// The server's error code, such as `WRONGPASS` or `NOPERM`, when the server answered with
    /// one.
    pub fn code(&self) -> Option<&str> {
        match &self.0 {
            Kind::Server(code) => code.as_deref(),
            _ => None,
        }
    }
}

impl fmt::Display for Cause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            Kind::ConnectionRefused => f.write_str("the connection was refused"),
            Kind::TimedOut => f.write_str("the connection timed out"),
            Kind::Dropped => f.write_str("the connection dropped"),
            Kind::InputOutput => f.write_str("the connection failed"),
            Kind::Server(Some(code)) => write!(f, "Valkey answered with the error code {code}"),
            Kind::Server(None) => f.write_str("Valkey answered with an error"),
            Kind::UnexpectedType => f.write_str("the answer was not of the type expected"),
            Kind::Unexpected(reason) => f.write_str(reason),
            Kind::NoResp3 => f.write_str("the server does not speak RESP3"),
            Kind::Driver => f.write_str("the driver failed"),
        }
    }
}

impl StdError for Cause {}

/// Why the readiness check failed: one sentence of a fixed set, with the server's error code when
/// it gave one, never the driver's or the server's text (ADR-0031).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValkeyUnavailable {
    /// No answer within the command's limit of 1 second, which is what a server that cannot be
    /// reached, or that refuses the client's password, gives: the client retries its connection
    /// without end.
    NoAnswerInTime,
    /// The connection was refused: nothing listens at the URL's address.
    ConnectionRefused,
    /// The connection could not be opened, or broke, in another way.
    ConnectionFailed,
    /// The server answered with an error, with its code when it gave one, such as `NOPERM`.
    Refused { code: Option<String> },
    /// The server answered outside the protocol, or not `PONG`.
    ProtocolViolated,
    /// The driver failed before anything reached the server.
    ClientFailed,
}

impl From<&ValkeyError> for ValkeyUnavailable {
    fn from(error: &ValkeyError) -> Self {
        match error {
            ValkeyError::NoAnswerInTime => Self::NoAnswerInTime,
            ValkeyError::ConnectionFailed(Cause(Kind::ConnectionRefused)) => {
                Self::ConnectionRefused
            }
            ValkeyError::ConnectionFailed(_) => Self::ConnectionFailed,
            ValkeyError::Refused(cause) => Self::Refused {
                code: cause.code().map(str::to_owned),
            },
            ValkeyError::Unreadable(_) => Self::ProtocolViolated,
            ValkeyError::ClientFailed(_) => Self::ClientFailed,
        }
    }
}

/// Whether `code`, which the server sent, is an error code: one word of upper-case letters, as
/// `ERR`, `WRONGPASS` or `NOPERM` are. Anything else is left out, so that a sentence holds
/// nothing else the server wrote.
fn is_error_code(code: &str) -> bool {
    (1..=32).contains(&code.len()) && code.bytes().all(|byte| byte.is_ascii_uppercase())
}

impl fmt::Display for ValkeyUnavailable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoAnswerInTime => f.write_str("no answer within 1 second"),
            Self::ConnectionRefused => f.write_str("the connection was refused"),
            Self::ConnectionFailed => f.write_str("the connection failed"),
            Self::Refused { code: Some(code) } => write!(f, "the server refused it with {code}"),
            Self::Refused { code: None } => f.write_str("the server refused it"),
            Self::ProtocolViolated => f.write_str("the server answered outside the protocol"),
            Self::ClientFailed => f.write_str("the client failed"),
        }
    }
}

impl StdError for ValkeyUnavailable {}

#[cfg(test)]
mod tests {
    use std::io;

    use super::*;

    /// What the server's text or the driver's may hold, and no sentence may show.
    const SECRET: &str = "hunter2-secret";

    fn every_kind_of_error() -> Vec<ValkeyError> {
        let io_error = |kind| RedisError::from(io::Error::new(kind, SECRET));
        vec![
            ValkeyError::NoAnswerInTime,
            io_error(io::ErrorKind::ConnectionRefused).into(),
            io_error(io::ErrorKind::TimedOut).into(),
            io_error(io::ErrorKind::ConnectionReset).into(),
            io_error(io::ErrorKind::PermissionDenied).into(),
            redis::make_extension_error("WRONGPASS".to_owned(), Some(SECRET.to_owned())).into(),
            redis::make_extension_error(SECRET.to_owned(), None).into(),
            RedisError::from((
                ErrorKind::Server(redis::ServerErrorKind::ResponseError),
                "unknown command",
                format!("unknown command 'HELLO', with args beginning with: '3' 'AUTH' 'default' '{SECRET}'"),
            ))
            .into(),
            RedisError::from((
                ErrorKind::AuthenticationFailed,
                "Password authentication failed",
            ))
            .into(),
            RedisError::from((ErrorKind::UnexpectedReturnType, "type", SECRET.to_owned())).into(),
            redis::from_redis_value::<i64>(redis::Value::BulkString(SECRET.as_bytes().to_vec()))
                .map_err(ValkeyError::from)
                .unwrap_err(),
            ValkeyError::unreadable("the reply was not a list"),
            RedisError::from((ErrorKind::RESP3NotSupported, "no RESP3")).into(),
            RedisError::from((ErrorKind::InvalidClientConfig, "config", SECRET.to_owned())).into(),
        ]
    }

    /// Every text `error` shows: its sentence, its `Debug`, and each source's.
    fn shown(error: &dyn StdError) -> Vec<String> {
        let mut shown = vec![format!("{error:?}")];
        let mut next = Some(error);
        while let Some(error) = next {
            shown.push(error.to_string());
            next = error.source();
        }
        shown
    }

    #[test]
    fn each_error_of_the_driver_maps_to_its_sentence_for_the_readiness_check() {
        let kinds: Vec<ValkeyUnavailable> = every_kind_of_error()
            .iter()
            .map(ValkeyUnavailable::from)
            .collect();

        assert_eq!(
            kinds,
            [
                ValkeyUnavailable::NoAnswerInTime,
                ValkeyUnavailable::ConnectionRefused,
                ValkeyUnavailable::ConnectionFailed,
                ValkeyUnavailable::ConnectionFailed,
                ValkeyUnavailable::ConnectionFailed,
                ValkeyUnavailable::Refused {
                    code: Some("WRONGPASS".to_owned())
                },
                // Not a word of upper-case letters, so not an error code: left out.
                ValkeyUnavailable::Refused { code: None },
                ValkeyUnavailable::Refused {
                    code: Some("ERR".to_owned())
                },
                ValkeyUnavailable::Refused { code: None },
                ValkeyUnavailable::ProtocolViolated,
                ValkeyUnavailable::ProtocolViolated,
                ValkeyUnavailable::ProtocolViolated,
                ValkeyUnavailable::ClientFailed,
                ValkeyUnavailable::ClientFailed,
            ]
        );
    }

    #[test]
    fn each_kind_is_a_fixed_sentence() {
        for (kind, sentence) in [
            (
                ValkeyUnavailable::NoAnswerInTime,
                "no answer within 1 second",
            ),
            (
                ValkeyUnavailable::ConnectionRefused,
                "the connection was refused",
            ),
            (ValkeyUnavailable::ConnectionFailed, "the connection failed"),
            (
                ValkeyUnavailable::Refused {
                    code: Some("WRONGPASS".to_owned()),
                },
                "the server refused it with WRONGPASS",
            ),
            (
                ValkeyUnavailable::Refused { code: None },
                "the server refused it",
            ),
            (
                ValkeyUnavailable::ProtocolViolated,
                "the server answered outside the protocol",
            ),
            (ValkeyUnavailable::ClientFailed, "the client failed"),
        ] {
            assert_eq!(kind.to_string(), sentence);
        }
    }

    #[test]
    fn each_error_of_a_command_is_a_fixed_sentence_with_a_cause_in_the_adapter_s_words() {
        let chains: Vec<(String, Option<String>)> = every_kind_of_error()
            .iter()
            .map(|error| (error.to_string(), error.source().map(ToString::to_string)))
            .collect();

        let chain =
            |sentence: &str, cause: Option<&str>| (sentence.to_owned(), cause.map(str::to_owned));
        let failed = "the connection to Valkey failed";
        let refused = "Valkey refused the command";
        let unreadable = "Valkey answered what the adapter cannot read";
        let client = "the Valkey client failed";
        assert_eq!(
            chains,
            [
                chain("Valkey did not answer within 1 second", None),
                chain(failed, Some("the connection was refused")),
                chain(failed, Some("the connection timed out")),
                chain(failed, Some("the connection dropped")),
                chain(failed, Some("the connection failed")),
                chain(
                    refused,
                    Some("Valkey answered with the error code WRONGPASS")
                ),
                chain(refused, Some("Valkey answered with an error")),
                chain(refused, Some("Valkey answered with the error code ERR")),
                chain(refused, Some("Valkey answered with an error")),
                chain(unreadable, Some("the answer was not of the type expected")),
                chain(unreadable, Some("the answer was not of the type expected")),
                chain(unreadable, Some("the reply was not a list")),
                chain(client, Some("the server does not speak RESP3")),
                chain(client, Some("the driver failed")),
            ]
        );
    }

    #[test]
    fn a_cause_gives_the_server_s_error_code_alone() {
        let refused = ValkeyError::from(redis::make_extension_error("NOPERM".to_owned(), None));
        let ValkeyError::Refused(cause) = refused else {
            panic!("{refused:?}");
        };

        assert_eq!(cause.code(), Some("NOPERM"));
        assert_eq!(Cause(Kind::Dropped).code(), None);
    }

    #[test]
    fn a_refusal_made_for_a_test_is_the_one_the_server_s_answer_makes() {
        let answers = [
            (
                "LOADING",
                RedisError::from((
                    ErrorKind::Server(redis::ServerErrorKind::BusyLoading),
                    "loading",
                )),
            ),
            (
                "READONLY",
                RedisError::from((
                    ErrorKind::Server(redis::ServerErrorKind::ReadOnly),
                    "replica",
                )),
            ),
            (
                "BUSY",
                redis::make_extension_error("BUSY".to_owned(), Some(SECRET.to_owned())),
            ),
        ];

        for (code, answer) in answers {
            let made = ValkeyError::refused_with(code);
            let answered = ValkeyError::from(answer);

            assert_eq!(shown(&made), shown(&answered), "{code}");
            let ValkeyError::Refused(cause) = made else {
                panic!("{made:?}");
            };
            assert_eq!(cause.code(), Some(code));
        }
        let ValkeyError::Refused(cause) = ValkeyError::refused_with("not a code") else {
            panic!("not a refusal");
        };
        assert_eq!(cause.code(), None);
    }

    #[test]
    fn no_sentence_and_no_cause_shows_what_the_driver_or_the_server_said() {
        for error in every_kind_of_error() {
            let kind = ValkeyUnavailable::from(&error);

            for shown in shown(&error).into_iter().chain(shown(&kind)) {
                assert!(!shown.contains(SECRET), "{shown}");
                assert!(!shown.contains("HELLO"), "{shown}");
            }
        }
    }
}
