//! `Account`, what the store keeps of a user, and the `Me` it makes.

use barras_kernel::{Entitlements, PersonName, PhoneNumber, Role, UserId};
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
    /// Empty until the person saves onboarding's first step (BAR-96 spec §3.4).
    pub name: Option<PersonName>,
    /// Empty unless the person gave one with their name.
    pub phone: Option<PhoneNumber>,
    /// When the deletion the person asked for is due, while one is pending (BAR-112 plan S8).
    pub deletion_due_at: Option<OffsetDateTime>,
}

impl Account {
    /// The account as the app sees it at `now`, on the plan `Plans` answered: an argument, so that
    /// no caller can forget to ask (BAR-54 plan R1). A plan that has ended is Lite.
    pub fn me(self, entitlements: Entitlements, now: OffsetDateTime) -> Me {
        Me {
            id: self.id,
            email: self.email,
            role: self.role,
            entitlements: entitlements.in_force(now),
            consent_version: self.consent_version,
            consent_current: self.consent_current,
            created_at: self.created_at,
            name: self.name,
            phone: self.phone,
            deletion_due_at: self.deletion_due_at,
        }
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::Plan;
    use time::Duration;

    use super::*;

    fn account() -> Account {
        Account {
            id: UserId::generate(),
            email: EmailAddress::parse("ana@example.com").unwrap(),
            role: Role::Trader,
            consent_version: ConsentVersion::parse("draft-1").unwrap(),
            consent_current: false,
            created_at: OffsetDateTime::UNIX_EPOCH,
            name: Some(PersonName::parse("Ana").unwrap()),
            phone: Some(PhoneNumber::parse("+573001234567").unwrap()),
            deletion_due_at: Some(OffsetDateTime::UNIX_EPOCH),
        }
    }

    #[test]
    fn me_keeps_the_account_and_takes_the_plan_it_is_given() {
        let account = account();
        let now = OffsetDateTime::UNIX_EPOCH;
        let pro = Entitlements::new(Plan::Pro, Some(now + Duration::days(1)));

        let me = account.clone().me(pro, now);

        assert_eq!(me.id, account.id);
        assert_eq!(me.email, account.email);
        assert_eq!(me.role, Role::Trader);
        assert_eq!(me.entitlements, pro);
        assert_eq!(me.consent_version, account.consent_version);
        assert!(!me.consent_current);
        assert_eq!(me.created_at, account.created_at);
        assert_eq!(me.name, account.name);
        assert_eq!(me.phone, account.phone);
        assert_eq!(me.deletion_due_at, account.deletion_due_at);
    }

    #[test]
    fn a_plan_that_has_ended_is_lite_with_no_end() {
        let end = OffsetDateTime::UNIX_EPOCH;

        let me = account().me(Entitlements::new(Plan::Pro, Some(end)), end);

        assert_eq!(me.entitlements, Entitlements::lite());
    }
}
