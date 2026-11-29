//! Why Valkey could not be used: for a command, a fixed sentence with the driver's error kept as
//! its source, for the logs; for the readiness check, a sentence of a fixed set alone.

use std::error::Error as StdError;
use std::fmt;

use redis::{ErrorKind, ParsingError, RedisError};
use thiserror::Error;

/// Why a command to Valkey failed. The sentence is fixed and quotes no value; the driver's error,
/// when there is one, is its source, which a log of the error's chain shows. The driver's text
/// can quote the server's, but never the URL or its password.
#[derive(Debug, Error)]
pub enum ValkeyError {
    /// No answer within the command's limit, waiting for a connection included: Valkey is down,
    /// restarting or too busy (plan, refinement 1).
    #[error("Valkey did not answer within 1 second")]
    NoAnswerInTime,
    /// The connection could not be opened, or broke.
    #[error("the connection to Valkey failed")]
    ConnectionFailed(#[source] RedisError),
    /// Valkey answered with an error, as for a refused password or a command it does not allow.
    #[error("Valkey refused the command")]
    Refused(#[source] RedisError),
    /// Valkey answered what the adapter cannot read: the reply of another server, or data that
    /// something other than this adapter wrote.
    #[error("Valkey answered what the adapter cannot read")]
    Unreadable(#[source] Box<dyn StdError + Send + Sync>),
    /// The driver failed before anything reached Valkey.
    #[error("the Valkey client failed")]
    ClientFailed(#[source] RedisError),
}

impl ValkeyError {
    /// An answer this adapter cannot read, for the reason given: a fixed phrase of its own, which
    /// quotes nothing of the answer.
    pub(crate) fn unreadable(reason: &'static str) -> Self {
        Self::Unreadable(Box::new(UnexpectedAnswer(reason)))
    }
}

/// What in an answer the adapter could not read, in a phrase of its own.
#[derive(Debug)]
struct UnexpectedAnswer(&'static str);

impl fmt::Display for UnexpectedAnswer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl StdError for UnexpectedAnswer {}

impl From<ParsingError> for ValkeyError {
    fn from(error: ParsingError) -> Self {
        Self::Unreadable(Box::new(error))
    }
}

impl From<RedisError> for ValkeyError {
    fn from(error: RedisError) -> Self {
        match error.kind() {
            ErrorKind::Io => Self::ConnectionFailed(error),
            ErrorKind::Server(_) | ErrorKind::Extension | ErrorKind::AuthenticationFailed => {
                Self::Refused(error)
            }
            ErrorKind::Parse | ErrorKind::UnexpectedReturnType => Self::Unreadable(Box::new(error)),
            _ => Self::ClientFailed(error),
        }
    }
}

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
    /// The server answered with an error, with its code when it gave one, such as `WRONGPASS`.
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
            ValkeyError::ConnectionFailed(error) if error.is_connection_refusal() => {
                Self::ConnectionRefused
            }
            ValkeyError::ConnectionFailed(_) => Self::ConnectionFailed,
            ValkeyError::Refused(error) => Self::Refused {
                code: error
                    .code()
                    .filter(|code| is_error_code(code))
                    .map(str::to_owned),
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
            io_error(io::ErrorKind::ConnectionReset).into(),
            redis::make_extension_error("WRONGPASS".to_owned(), Some(SECRET.to_owned())).into(),
            redis::make_extension_error(SECRET.to_owned(), None).into(),
            RedisError::from((
                ErrorKind::Server(redis::ServerErrorKind::NoPerm),
                "denied",
                SECRET.to_owned(),
            ))
            .into(),
            RedisError::from((
                ErrorKind::AuthenticationFailed,
                "Password authentication failed",
            ))
            .into(),
            RedisError::from((ErrorKind::UnexpectedReturnType, "type", SECRET.to_owned())).into(),
            ValkeyError::unreadable("the reply was not a list"),
            RedisError::from((ErrorKind::InvalidClientConfig, "config", SECRET.to_owned())).into(),
        ]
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
                ValkeyUnavailable::Refused {
                    code: Some("WRONGPASS".to_owned())
                },
                // Not a word of upper-case letters, so not an error code: left out.
                ValkeyUnavailable::Refused { code: None },
                ValkeyUnavailable::Refused {
                    code: Some("NOPERM".to_owned())
                },
                ValkeyUnavailable::Refused { code: None },
                ValkeyUnavailable::ProtocolViolated,
                ValkeyUnavailable::ProtocolViolated,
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
    fn each_error_of_a_command_is_a_fixed_sentence_that_keeps_its_source() {
        let sentences: Vec<String> = every_kind_of_error()
            .iter()
            .map(ToString::to_string)
            .collect();

        assert_eq!(
            sentences,
            [
                "Valkey did not answer within 1 second",
                "the connection to Valkey failed",
                "the connection to Valkey failed",
                "Valkey refused the command",
                "Valkey refused the command",
                "Valkey refused the command",
                "Valkey refused the command",
                "Valkey answered what the adapter cannot read",
                "Valkey answered what the adapter cannot read",
                "the Valkey client failed",
            ]
        );
        for error in &every_kind_of_error()[1..] {
            assert!(error.source().is_some(), "{error:?}");
        }
        let unreadable = ValkeyError::unreadable("the reply was not a list");
        assert_eq!(
            unreadable.source().unwrap().to_string(),
            "the reply was not a list"
        );
    }

    #[test]
    fn no_sentence_shows_what_the_driver_or_the_server_said() {
        for error in every_kind_of_error() {
            let kind = ValkeyUnavailable::from(&error);

            for shown in [kind.to_string(), format!("{kind:?}"), error.to_string()] {
                assert!(!shown.contains(SECRET), "{shown}");
            }
        }
    }
}
