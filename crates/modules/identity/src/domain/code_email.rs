//! `CodeEmail`: the email that carries a code (BAR-14 spec §3.3).

use std::fmt;

use super::code::Code;
use super::email_address::EmailAddress;

/// The email that carries a code to its address, in Spanish. The code is in its text alone,
/// never in its subject, which a locked phone shows. `Debug` shows neither the code nor the
/// address.
#[derive(Clone, PartialEq, Eq)]
pub struct CodeEmail {
    to: EmailAddress,
    text: String,
}

impl CodeEmail {
    const SUBJECT: &str = "Tu código para entrar a Barras";

    pub fn new(to: EmailAddress, code: &Code) -> Self {
        let minutes = Code::LIFETIME.whole_minutes();
        let text = format!(
            "Hola:\n\n\
             Tu código para entrar a Barras es:\n\n\
             {code}\n\n\
             Vence en {minutes} minutos. No lo compartas con nadie: Barras nunca te lo pedirá.\n\n\
             Si no lo pediste, ignora este correo.\n",
            code = code.as_str(),
        );
        Self { to, text }
    }

    pub fn to(&self) -> &EmailAddress {
        &self.to
    }

    pub fn subject(&self) -> &str {
        Self::SUBJECT
    }

    pub fn text(&self) -> &str {
        &self.text
    }
}

impl fmt::Debug for CodeEmail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CodeEmail").finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn email() -> CodeEmail {
        let to = EmailAddress::parse("ana@example.com").unwrap();
        CodeEmail::new(to, &Code::parse("042917").unwrap())
    }

    #[test]
    fn its_text_says_the_code_and_its_lifetime() {
        let email = email();
        assert!(email.text().contains("042917"));
        assert!(email.text().contains("10 minutos"));
        assert_eq!(email.to().as_str(), "ana@example.com");
    }

    #[test]
    fn its_subject_holds_no_digit() {
        assert!(!email().subject().is_empty());
        assert!(
            !email()
                .subject()
                .chars()
                .any(|character| character.is_ascii_digit())
        );
    }

    #[test]
    fn debug_shows_neither_the_code_nor_the_address() {
        let shown = format!("{:?}", email());
        assert!(
            !shown.contains("042917") && !shown.contains("ana@"),
            "{shown}"
        );
    }
}
