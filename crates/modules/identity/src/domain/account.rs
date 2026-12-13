//! `Account`, what the store keeps of a user, and the `Me` it makes.

use barras_kernel::{Entitlements, Role, UserId};
use time::OffsetDateTime;

use super::consent::ConsentVersion;
use super::email_address::EmailAddress;
use super::sign_in::Me;

/// A user as the store reads them, in one query: their latest acceptance, and whether it is of the
/// version published last (BAR-15 plan, R24).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub id: UserId,
    pub email: EmailAddress,
    pub role: Role,
    pub consent_version: ConsentVersion,
    pub consent_current: bool,
    pub created_at: OffsetDateTime,
}

impl Account {
    /// The account as the app sees it. Every user is on Lite until the stage that sells Pro, so
    /// this is the one place that says so (BAR-14 spec line 49; plan R4).
    pub fn me(self) -> Me {
        Me {
            id: self.id,
            email: self.email,
            role: self.role,
            entitlements: Entitlements::lite(),
            consent_version: self.consent_version,
            consent_current: self.consent_current,
            created_at: self.created_at,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn me_keeps_the_account_and_puts_every_user_on_lite() {
        let account = Account {
            id: UserId::generate(),
            email: EmailAddress::parse("ana@example.com").unwrap(),
            role: Role::Trader,
            consent_version: ConsentVersion::parse("draft-1").unwrap(),
            consent_current: false,
            created_at: OffsetDateTime::UNIX_EPOCH,
        };

        let me = account.clone().me();

        assert_eq!(me.id, account.id);
        assert_eq!(me.email, account.email);
        assert_eq!(me.role, Role::Trader);
        assert_eq!(me.entitlements, Entitlements::lite());
        assert_eq!(me.consent_version, account.consent_version);
        assert!(!me.consent_current);
        assert_eq!(me.created_at, account.created_at);
    }
}
