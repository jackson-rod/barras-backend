//! `linking::decide`: what a sign-in with Apple or Google does with the user its subject names,
//! the address the provider vouches for, and the user who holds that address (BAR-16 plan R5).

use barras_kernel::UserId;

use super::email_address::EmailAddress;

/// What a sign-in with a provider does, as `decide` says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Linking {
    /// The provider's subject names the user already: sign them in.
    SignIn(UserId),
    /// The user who holds the address gains the provider's identity, kept with the address the
    /// provider gave.
    Link(UserId, EmailAddress),
    /// No user holds the address: a user is created with it, and the identity with them.
    Create(EmailAddress),
    /// The subject is unknown and the provider vouches for no address: `EmailNotVerified`.
    Refuse,
}

/// The subject finds its user first, whatever the token says of the address: the address counts
/// only to link or to create, so a linked subject signs in when its token carries no address, as
/// Apple's later tokens may not. Without a linkable address an unknown subject is refused, even
/// when a user holds the address the token names, since the provider does not vouch that it is
/// theirs.
pub fn decide(
    by_subject: Option<UserId>,
    linkable_email: Option<EmailAddress>,
    by_email: Option<UserId>,
) -> Linking {
    match (by_subject, linkable_email, by_email) {
        (Some(user), _, _) => Linking::SignIn(user),
        (None, None, _) => Linking::Refuse,
        (None, Some(email), Some(user)) => Linking::Link(user, email),
        (None, Some(email), None) => Linking::Create(email),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ana() -> EmailAddress {
        EmailAddress::parse("ana@example.com").unwrap()
    }

    #[test]
    fn the_subject_s_user_signs_in_whatever_the_address() {
        let user = UserId::generate();
        let other = UserId::generate();

        assert_eq!(decide(Some(user), None, None), Linking::SignIn(user));
        assert_eq!(decide(Some(user), Some(ana()), None), Linking::SignIn(user));
        assert_eq!(
            decide(Some(user), Some(ana()), Some(other)),
            Linking::SignIn(user)
        );
    }

    #[test]
    fn an_unknown_subject_links_to_the_user_who_holds_the_linkable_address() {
        let user = UserId::generate();

        assert_eq!(
            decide(None, Some(ana()), Some(user)),
            Linking::Link(user, ana())
        );
    }

    #[test]
    fn an_unknown_subject_with_a_linkable_address_no_user_holds_creates_one() {
        assert_eq!(decide(None, Some(ana()), None), Linking::Create(ana()));
    }

    #[test]
    fn an_unknown_subject_without_a_linkable_address_is_refused() {
        assert_eq!(decide(None, None, None), Linking::Refuse);
        assert_eq!(
            decide(None, None, Some(UserId::generate())),
            Linking::Refuse
        );
    }
}
