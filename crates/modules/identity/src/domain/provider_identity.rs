//! `ProviderIdentity`: who an Apple or Google ID token says signed in (BAR-14 spec §3.6).

use std::fmt;

use super::email_address::EmailAddress;
use super::provider::Provider;

/// The domain whose addresses Google is authoritative for without `hd` (BAR-16 plan Q1).
const GMAIL: &str = "gmail.com";

/// The claims of a verified ID token, as the token gave them: the verifier decides nothing
/// about them, and `linkable_email` decides what they allow. `Debug` names the provider alone,
/// since the rest is personal data.
#[derive(Clone, PartialEq, Eq)]
pub struct ProviderIdentity {
    pub provider: Provider,
    /// `sub`: the provider's id of the person, which never changes.
    pub subject: String,
    /// `email`, when the token carries one.
    pub email: Option<String>,
    /// `email_verified`; a token without it says false.
    pub email_verified: bool,
    /// `hd`: Google's hosted domain, carried by a Workspace account's token alone.
    pub hosted_domain: Option<String>,
}

impl ProviderIdentity {
    /// The address by which the token may link to a user or create one, or `None` when the
    /// provider does not vouch for it (BAR-16 plan R5, Q1). The provider must say it is
    /// verified, and identity must read it. Google is authoritative only for a `gmail.com`
    /// address or a Workspace account's, which a token tells by a non-empty `hd`, so any other
    /// address it calls verified may have changed hands since; Apple gives no way to tell, so
    /// its word is taken.
    pub fn linkable_email(&self) -> Option<EmailAddress> {
        if !self.email_verified {
            return None;
        }
        let address = EmailAddress::parse(self.email.as_deref()?).ok()?;
        let vouched = match self.provider {
            Provider::Apple => true,
            Provider::Google => {
                self.hosted_domain
                    .as_deref()
                    .is_some_and(|domain| !domain.is_empty())
                    || is_gmail(&address)
            }
        };
        vouched.then_some(address)
    }
}

/// Whether the canonical address's domain is exactly `gmail.com`: a suffix match would take
/// `notgmail.com`.
fn is_gmail(address: &EmailAddress) -> bool {
    address
        .as_str()
        .split_once('@')
        .is_some_and(|(_, domain)| domain == GMAIL)
}

impl fmt::Debug for ProviderIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProviderIdentity")
            .field("provider", &self.provider)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity(provider: Provider, email: Option<&str>, verified: bool) -> ProviderIdentity {
        ProviderIdentity {
            provider,
            subject: "001234.abcd".to_owned(),
            email: email.map(str::to_owned),
            email_verified: verified,
            hosted_domain: None,
        }
    }

    fn workspace(email: &str, verified: bool) -> ProviderIdentity {
        ProviderIdentity {
            hosted_domain: Some("barras.co".to_owned()),
            ..identity(Provider::Google, Some(email), verified)
        }
    }

    fn linkable(identity: &ProviderIdentity) -> Option<String> {
        identity
            .linkable_email()
            .map(|address| address.as_str().to_owned())
    }

    #[test]
    fn no_email_an_unreadable_one_or_an_unverified_one_links_nothing() {
        for provider in [Provider::Apple, Provider::Google] {
            for (email, verified) in [
                (None, true),
                (Some("not an address"), true),
                (Some("ana@gmail.com"), false),
            ] {
                let identity = identity(provider, email, verified);
                assert_eq!(
                    linkable(&identity),
                    None,
                    "{provider:?} {email:?} {verified}"
                );
            }
        }
        assert_eq!(linkable(&workspace("ana@barras.co", false)), None);
    }

    #[test]
    fn apple_links_any_address_it_calls_verified() {
        for email in [
            "ana@icloud.com",
            "x7k2@privaterelay.appleid.com",
            "Ana@Outlook.com",
        ] {
            let identity = identity(Provider::Apple, Some(email), true);
            assert_eq!(linkable(&identity), Some(email.to_lowercase()), "{email}");
        }
    }

    #[test]
    fn google_links_a_verified_gmail_address_judged_on_its_canonical_form() {
        for (email, canonical) in [
            ("ana@gmail.com", "ana@gmail.com"),
            ("USER@GMAIL.COM", "user@gmail.com"),
            (" ana@gmail.com ", "ana@gmail.com"),
        ] {
            let identity = identity(Provider::Google, Some(email), true);
            assert_eq!(linkable(&identity), Some(canonical.to_owned()), "{email}");
        }
    }

    #[test]
    fn google_links_a_verified_workspace_address() {
        assert_eq!(
            linkable(&workspace("Ana@Barras.co", true)),
            Some("ana@barras.co".to_owned())
        );
    }

    #[test]
    fn google_links_no_other_address_without_hd() {
        for email in [
            "ana@outlook.com",
            "ana@notgmail.com",
            "ana@gmail.com.example",
            "ana@mail.gmail.com",
        ] {
            let identity = identity(Provider::Google, Some(email), true);
            assert_eq!(linkable(&identity), None, "{email}");
        }
    }

    #[test]
    fn an_empty_hd_is_no_workspace() {
        let identity = ProviderIdentity {
            hosted_domain: Some(String::new()),
            ..workspace("ana@outlook.com", true)
        };
        assert_eq!(linkable(&identity), None);
    }

    #[test]
    fn debug_names_the_provider_alone() {
        let shown = format!("{:?}", workspace("ana@barras.co", true));
        assert_eq!(shown, "ProviderIdentity { provider: Google, .. }");
    }
}
