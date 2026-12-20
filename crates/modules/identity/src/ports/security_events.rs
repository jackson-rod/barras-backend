//! `SecurityEvents`, where a refusal that can mean a stolen credential leaves a trace.

use barras_kernel::SessionId;

use crate::domain::passkey::PasskeyId;

const REFRESH_TOKEN_REUSED: &str = "refresh_token_reused";
const PASSKEY_COUNTER_REFUSED: &str = "passkey_counter_refused";

/// Something the server refused that can mean a stolen credential, by the id of one row alone
/// (ADR-0046). It is no `IdentityError`: an error's code reaches the caller, who must not learn
/// that this refusal differs from any other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecurityEvent {
    /// A refresh token came back after its replacement, which ended its session.
    RefreshTokenReused { session: SessionId },
    /// A passkey's counter did not advance, though its signature was right.
    PasskeyCounterRefused { passkey: PasskeyId },
}

impl SecurityEvent {
    /// The code of every event, so that each is counted from zero.
    pub const ALL: [&str; 2] = [REFRESH_TOKEN_REUSED, PASSKEY_COUNTER_REFUSED];

    /// Stable: the alarms name it.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::RefreshTokenReused { .. } => REFRESH_TOKEN_REUSED,
            Self::PasskeyCounterRefused { .. } => PASSKEY_COUNTER_REFUSED,
        }
    }
}

/// The trace of the security events (BAR-97 spec §3.7). It has no answer: what it tells of was
/// refused already, so a trace that fails fails no request.
pub trait SecurityEvents: Send + Sync {
    fn report(&self, event: SecurityEvent);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_event_has_its_stable_code_and_every_code_is_listed() {
        let reused = SecurityEvent::RefreshTokenReused {
            session: SessionId::generate(),
        };
        let refused = SecurityEvent::PasskeyCounterRefused {
            passkey: PasskeyId::generate(),
        };

        assert_eq!(reused.code(), "refresh_token_reused");
        assert_eq!(refused.code(), "passkey_counter_refused");
        assert_eq!(SecurityEvent::ALL, [reused.code(), refused.code()]);
    }
}
