//! `DeviceTokenStore`, where the push token of each session lives (BAR-97 spec §3.15; BAR-31 plan
//! R4, R5, S2).

use async_trait::async_trait;
use barras_kernel::{SessionId, UserId};
use time::OffsetDateTime;

use crate::domain::errors::SettingsError;
use crate::domain::language::Language;
use crate::domain::notification_kind::NotificationKind;
use crate::domain::push_ticket::PushTicket;
use crate::domain::push_token::PushToken;

/// The most phones of one person that a notification goes to, so that it is one request of the push
/// service's, however many sessions an account has.
pub const MOST_PHONES: u16 = 10;

/// At most one token per session, and a token held by one session at a time. A token is never
/// read back but to send to it, and never logged or quoted in an error. Every failure of the store
/// is `Unavailable`.
#[async_trait]
pub trait DeviceTokenStore: Send + Sync {
    /// Keeps `token` for the session, moving it from any other session (R4, R5). A session that is
    /// gone, or not the person's, writes nothing and is no failure.
    async fn keep(
        &self,
        user: UserId,
        session: SessionId,
        token: &PushToken,
        now: OffsetDateTime,
    ) -> Result<(), SettingsError>;

    /// Removes the session's token; nothing when it has none.
    async fn forget(&self, user: UserId, session: SessionId) -> Result<(), SettingsError>;

    /// In one query: the person's choice for `kind`, their language, and the tokens of their live
    /// sessions at `now`, those of the `MOST_PHONES` used last and, of sessions used at once, of the
    /// first by id.
    async fn targets(
        &self,
        user: UserId,
        kind: NotificationKind,
        now: OffsetDateTime,
    ) -> Result<Targets, SettingsError>;

    /// Deletes, in one statement, the tokens the service no longer knows, wherever they are, and
    /// answers how many it deleted.
    async fn forget_tokens(&self, tokens: &[PushToken]) -> Result<u64, SettingsError>;

    /// Deletes the token of each ticket's session, unless the session has kept one since the send, in
    /// one statement, and answers how many it deleted. One that another write holds is passed over:
    /// that write replaces or deletes it.
    async fn forget_unchanged(&self, tickets: &[PushTicket]) -> Result<u64, SettingsError>;

    /// Deletes the tokens of sessions no longer live at `now`, and answers how many.
    async fn prune(&self, now: OffsetDateTime) -> Result<u64, SettingsError>;
}

/// Whom a notification of one kind reaches: the person's choice for it, `None` when they never
/// moved its switch; their language, `None` to follow the phone's; and the tokens of their live
/// sessions.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Targets {
    pub choice: Option<bool>,
    pub language: Option<Language>,
    pub tokens: Vec<SessionToken>,
}

/// The push token of a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionToken {
    pub session: SessionId,
    pub token: PushToken,
}
