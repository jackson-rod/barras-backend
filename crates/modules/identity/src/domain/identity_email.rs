//! `IdentityEmail`: an email identity sends (BAR-14 spec §3.3; BAR-28 plan S5).

use std::fmt;

use super::code::Code;
use super::email_address::EmailAddress;

/// What an email tells its reader. Its code is all the log says of an email that was not sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmailKind {
    SignInCode,
}

impl EmailKind {
    pub const fn code(self) -> &'static str {
        match self {
            Self::SignInCode => "sign_in_code",
        }
    }
}

/// An email to one person, in Spanish. `Debug` shows its kind alone: its text can hold a code,
/// and its address is personal data.
#[derive(Clone, PartialEq, Eq)]
pub struct IdentityEmail {
    to: EmailAddress,
    kind: EmailKind,
    subject: &'static str,
    text: String,
}

impl IdentityEmail {
    /// The email that carries a sign-in code. The code is in its text alone, never in its
    /// subject, which a locked phone shows.
    pub fn code(to: EmailAddress, code: &Code) -> Self {
        let minutes = Code::LIFETIME.whole_minutes();
        let text = format!(
            "Hola:\n\n\
             Tu código para entrar a Barras es:\n\n\
             {code}\n\n\
             Vence en {minutes} minutos. No lo compartas con nadie: Barras nunca te lo pedirá.\n\n\
             Si no lo pediste, ignora este correo.\n",
            code = code.as_str(),
        );
        Self {
            to,
            kind: EmailKind::SignInCode,
            subject: "Tu código para entrar a Barras",
            text,
        }
    }

    pub fn to(&self) -> &EmailAddress {
        &self.to
    }

    pub fn kind(&self) -> EmailKind {
        self.kind
    }

    pub fn subject(&self) -> &str {
        self.subject
    }

    pub fn text(&self) -> &str {
        &self.text
    }
}

impl fmt::Debug for IdentityEmail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IdentityEmail")
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn address() -> EmailAddress {
        EmailAddress::parse("ana@example.com").unwrap()
    }

    fn code_email() -> IdentityEmail {
        IdentityEmail::code(address(), &Code::parse("042917").unwrap())
    }

    #[test]
    fn a_code_s_email_says_the_code_and_its_lifetime() {
        let email = code_email();
        assert_eq!(email.to().as_str(), "ana@example.com");
        assert_eq!(
            email.text(),
            "Hola:\n\n\
             Tu código para entrar a Barras es:\n\n\
             042917\n\n\
             Vence en 10 minutos. No lo compartas con nadie: Barras nunca te lo pedirá.\n\n\
             Si no lo pediste, ignora este correo.\n"
        );
    }

    #[test]
    fn a_code_s_subject_holds_no_digit() {
        let email = code_email();
        assert_eq!(email.subject(), "Tu código para entrar a Barras");
        assert!(
            !email
                .subject()
                .chars()
                .any(|character| character.is_ascii_digit())
        );
    }

    #[test]
    fn debug_shows_the_kind_and_neither_the_code_nor_the_address() {
        let shown = format!("{:?}", code_email());
        assert!(shown.contains("SignInCode"), "{shown}");
        assert!(
            !shown.contains("042917") && !shown.contains("ana@"),
            "{shown}"
        );
    }

    #[test]
    fn each_kind_has_the_code_the_log_shows() {
        assert_eq!(code_email().kind().code(), "sign_in_code");
    }
}
