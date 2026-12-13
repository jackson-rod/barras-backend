//! `EmailAddress`: an address in the canonical form that names an account (BAR-14 spec §3.2).

use std::fmt;

use thiserror::Error;

/// The longest address the canonical form keeps: RFC 5321's longest path, less its brackets.
const MAX_LENGTH: usize = 254;

/// An email address in its canonical form: trimmed, lower case, at most 254 characters of
/// visible ASCII, one `@` between a non-empty local part and a domain that holds a dot. No dot
/// or `+` is removed, so two spellings of one mailbox are two accounts. `Debug` hides it: an
/// address is personal data, which no log of an account or an input carries.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct EmailAddress(String);

/// Why a text is not an address. It names the rule broken, never the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum EmailAddressError {
    /// A space, a control character such as a line break, or a character outside ASCII.
    #[error("an address holds visible ASCII characters alone")]
    NotVisibleAscii,
    #[error("an address has at most 254 characters")]
    TooLong,
    #[error("an address holds exactly one `@`")]
    NotOneAt,
    #[error("an address has a local part before its `@`")]
    EmptyLocalPart,
    #[error("an address's domain holds a dot")]
    DomainWithoutDot,
}

impl EmailAddress {
    /// Reads an address as a person typed it, and keeps its canonical form.
    pub fn parse(text: &str) -> Result<Self, EmailAddressError> {
        let text = text.trim();
        if !text.bytes().all(|byte| byte.is_ascii_graphic()) {
            return Err(EmailAddressError::NotVisibleAscii);
        }
        // Every character is one byte now, so the length in bytes is the length in characters.
        if text.len() > MAX_LENGTH {
            return Err(EmailAddressError::TooLong);
        }
        let Some((local, domain)) = text.split_once('@') else {
            return Err(EmailAddressError::NotOneAt);
        };
        if domain.contains('@') {
            return Err(EmailAddressError::NotOneAt);
        }
        if local.is_empty() {
            return Err(EmailAddressError::EmptyLocalPart);
        }
        if !domain.contains('.') {
            return Err(EmailAddressError::DomainWithoutDot);
        }
        Ok(Self(text.to_ascii_lowercase()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for EmailAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("EmailAddress(******)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refusal(text: &str) -> Option<EmailAddressError> {
        EmailAddress::parse(text).err()
    }

    #[test]
    fn debug_hides_the_address() {
        let address = EmailAddress::parse("ana.maria@example.com").unwrap();

        let shown = format!("{address:?}");

        assert!(!shown.contains("ana"), "{shown}");
        assert!(!shown.contains("example"), "{shown}");
    }

    /// An address of `length` characters, in the domain `example.com`.
    fn address_of(length: usize) -> String {
        let domain = "@example.com";
        format!("{}{domain}", "a".repeat(length - domain.len()))
    }

    #[test]
    fn an_address_is_kept_trimmed_and_in_lower_case_with_its_dots_and_its_plus() {
        let address = EmailAddress::parse(" \tAna.Perez+Barras@Example.COM\n").unwrap();
        assert_eq!(address.as_str(), "ana.perez+barras@example.com");
    }

    #[test]
    fn two_spellings_of_one_address_are_one_address() {
        let first = EmailAddress::parse("ANA@EXAMPLE.COM").unwrap();
        assert_eq!(EmailAddress::parse(" ana@example.com ").unwrap(), first);
    }

    #[test]
    fn an_address_of_254_characters_is_kept_and_one_of_255_refused() {
        assert_eq!(
            EmailAddress::parse(&address_of(254))
                .unwrap()
                .as_str()
                .len(),
            254
        );
        assert_eq!(refusal(&address_of(255)), Some(EmailAddressError::TooLong));
    }

    #[test]
    fn the_length_is_counted_after_the_trim() {
        assert!(EmailAddress::parse(&format!("  {}  ", address_of(254))).is_ok());
    }

    #[test]
    fn a_character_that_is_not_visible_ascii_is_refused() {
        for text in [
            "ana@exámple.com",
            "ana pérez@example.com",
            "ana perez@example.com",
        ] {
            assert_eq!(
                refusal(text),
                Some(EmailAddressError::NotVisibleAscii),
                "{text}"
            );
        }
        for text in [
            "ana\r\nbcc@example.com",
            "ana\u{7}@example.com",
            "ana\t@example.com",
        ] {
            assert_eq!(
                refusal(text),
                Some(EmailAddressError::NotVisibleAscii),
                "{text:?}"
            );
        }
    }

    #[test]
    fn an_address_without_exactly_one_at_is_refused() {
        for text in ["", "ana.example.com", "ana@perez@example.com"] {
            assert_eq!(refusal(text), Some(EmailAddressError::NotOneAt), "{text:?}");
        }
    }

    #[test]
    fn an_address_with_nothing_before_its_at_is_refused() {
        assert_eq!(
            refusal("@example.com"),
            Some(EmailAddressError::EmptyLocalPart)
        );
    }

    #[test]
    fn an_address_whose_domain_holds_no_dot_is_refused() {
        for text in ["ana@localhost", "ana@"] {
            assert_eq!(
                refusal(text),
                Some(EmailAddressError::DomainWithoutDot),
                "{text}"
            );
        }
    }

    #[test]
    fn a_refusal_never_quotes_the_text() {
        let text = "secret.mailbox@localhost";
        assert!(!refusal(text).unwrap().to_string().contains("secret"));
    }
}
