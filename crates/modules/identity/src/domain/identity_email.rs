//! `IdentityEmail`: an email identity sends (BAR-14 spec §3.3; BAR-28 plan S5).

use std::fmt;

use barras_kernel::BOGOTA;
use time::{Month, OffsetDateTime};

use super::code::Code;
use super::email_address::EmailAddress;

/// What an email tells its reader. Its code is all the log says of an email that was not sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmailKind {
    SignInCode,
    PasskeyAdded,
    DeletionWarning,
    DeletionCompleted,
}

impl EmailKind {
    pub const fn code(self) -> &'static str {
        match self {
            Self::SignInCode => "sign_in_code",
            Self::PasskeyAdded => "passkey_added",
            Self::DeletionWarning => "deletion_warning",
            Self::DeletionCompleted => "deletion_completed",
        }
    }
}

/// An email to one person, in Spanish. `Debug` shows its kind alone: its text can hold a code,
/// and its address, which the text can name too, is personal data.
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

    /// The email that tells a person a passkey was added to their account at `at`, so that one
    /// they did not add is noticed. It says nothing of the device: whoever adds the passkey
    /// writes its name, and an email from Barras must not carry their words.
    pub fn passkey_added(to: EmailAddress, at: OffsetDateTime) -> Self {
        let text = format!(
            "Hola:\n\n\
             Se agregó una passkey a tu cuenta de Barras el {moment}, hora de Colombia. \
             Con ella se puede entrar a tu cuenta.\n\n\
             Si fuiste tú, no tienes que hacer nada.\n\n\
             Si no fuiste tú, entra a Barras, elimina esa passkey y cierra tus otras sesiones.\n",
            moment = moment_in_bogota(at),
        );
        Self {
            to,
            kind: EmailKind::PasskeyAdded,
            subject: "Se agregó una passkey a tu cuenta de Barras",
            text,
        }
    }

    /// The warning that the person's account goes at `due_at`, the time `deletion::warned_due`
    /// gives. The job sends it before the deletion, so that an owner whose account a thief asked
    /// to delete can still keep it (ADR-0045).
    pub fn deletion_warning(to: EmailAddress, due_at: OffsetDateTime) -> Self {
        let text = format!(
            "Hola:\n\n\
             Pediste borrar tu cuenta de Barras. La borraremos el {moment}, hora de Colombia, \
             con todos sus datos.\n\n\
             Si cambias de opinión, entra a Barras antes de esa fecha y elige conservar tu \
             cuenta.\n\n\
             Si no lo pediste tú, entra a Barras y conserva tu cuenta.\n",
            moment = moment_in_bogota(due_at),
        );
        Self {
            to,
            kind: EmailKind::DeletionWarning,
            subject: "Tu cuenta de Barras se borrará",
            text,
        }
    }

    /// The last email, once the account is gone. It names the address the account had, Apple's
    /// relay included, since the proof kept of the person's consents is found by that address
    /// alone (BAR-97 spec §3.12).
    pub fn deletion_completed(to: EmailAddress) -> Self {
        let text = format!(
            "Hola:\n\n\
             Borramos tu cuenta de Barras, la de {address}, con todos sus datos.\n\n\
             Solo guardamos la prueba de los consentimientos que aceptaste, como pide la ley. \
             La encontramos por esta dirección de correo.\n\n\
             Si quieres volver, puedes crear una cuenta nueva cuando quieras.\n",
            address = to.as_str(),
        );
        Self {
            to,
            kind: EmailKind::DeletionCompleted,
            subject: "Borramos tu cuenta de Barras",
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

/// `at` as a person in Colombia reads it: `20 de diciembre de 2026 a las 15:04`, or `a la 01:04`,
/// since one o'clock is singular in Spanish.
fn moment_in_bogota(at: OffsetDateTime) -> String {
    // Only an instant within a day of either end of the calendar has no Bogotá form.
    let at = at.checked_to_offset(BOGOTA).unwrap_or(at);
    let article = if at.hour() == 1 { "la" } else { "las" };
    format!(
        "{day} de {month} de {year} a {article} {hour:02}:{minute:02}",
        day = at.day(),
        month = month_in_spanish(at.month()),
        year = at.year(),
        hour = at.hour(),
        minute = at.minute(),
    )
}

const fn month_in_spanish(month: Month) -> &'static str {
    match month {
        Month::January => "enero",
        Month::February => "febrero",
        Month::March => "marzo",
        Month::April => "abril",
        Month::May => "mayo",
        Month::June => "junio",
        Month::July => "julio",
        Month::August => "agosto",
        Month::September => "septiembre",
        Month::October => "octubre",
        Month::November => "noviembre",
        Month::December => "diciembre",
    }
}

#[cfg(test)]
mod tests {
    use time::Duration;
    use time::macros::datetime;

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
    fn a_new_passkey_s_email_says_when_it_was_added_and_what_to_do() {
        let email = IdentityEmail::passkey_added(address(), datetime!(2026-12-20 20:04:59 UTC));
        assert_eq!(email.to().as_str(), "ana@example.com");
        assert_eq!(
            email.subject(),
            "Se agregó una passkey a tu cuenta de Barras"
        );
        assert_eq!(
            email.text(),
            "Hola:\n\n\
             Se agregó una passkey a tu cuenta de Barras el 20 de diciembre de 2026 a las 15:04, \
             hora de Colombia. Con ella se puede entrar a tu cuenta.\n\n\
             Si fuiste tú, no tienes que hacer nada.\n\n\
             Si no fuiste tú, entra a Barras, elimina esa passkey y cierra tus otras sesiones.\n"
        );
    }

    #[test]
    fn a_new_passkey_s_moment_is_bogota_s_with_a_bare_day_and_a_padded_time() {
        let cases = [
            // Already the next day in UTC.
            (
                datetime!(2026-12-21 03:30 UTC),
                "el 20 de diciembre de 2026 a las 22:30,",
            ),
            // Already the next year in UTC.
            (
                datetime!(2027-01-01 04:59 UTC),
                "el 31 de diciembre de 2026 a las 23:59,",
            ),
            (
                datetime!(2026-03-05 12:05 UTC),
                "el 5 de marzo de 2026 a las 07:05,",
            ),
            (
                datetime!(2026-03-05 05:00 UTC),
                "el 5 de marzo de 2026 a las 00:00,",
            ),
        ];
        for (at, moment) in cases {
            let email = IdentityEmail::passkey_added(address(), at);
            assert!(email.text().contains(moment), "{}", email.text());
        }
    }

    #[test]
    fn a_new_passkey_s_hour_of_one_is_singular() {
        // Bogotá's 00:59, 01:00, 01:59, 02:00 and 13:00.
        let cases = [
            (datetime!(2026-03-05 05:59 UTC), "de 2026 a las 00:59,"),
            (datetime!(2026-03-05 06:00 UTC), "de 2026 a la 01:00,"),
            (datetime!(2026-03-05 06:59 UTC), "de 2026 a la 01:59,"),
            (datetime!(2026-03-05 07:00 UTC), "de 2026 a las 02:00,"),
            (datetime!(2026-03-05 18:00 UTC), "de 2026 a las 13:00,"),
        ];
        for (at, moment) in cases {
            let email = IdentityEmail::passkey_added(address(), at);
            assert!(email.text().contains(moment), "{}", email.text());
        }
    }

    #[test]
    fn a_new_passkey_s_month_is_named_in_spanish() {
        let names = [
            "enero",
            "febrero",
            "marzo",
            "abril",
            "mayo",
            "junio",
            "julio",
            "agosto",
            "septiembre",
            "octubre",
            "noviembre",
            "diciembre",
        ];
        let mut at = datetime!(2026-01-15 12:00 UTC);
        for name in names {
            let email = IdentityEmail::passkey_added(address(), at);
            let day = format!("el 15 de {name} de 2026 a las 07:00,");
            assert!(email.text().contains(&day), "{}", email.text());
            at = (at + Duration::days(31)).replace_day(15).unwrap();
        }
    }

    #[test]
    fn a_deletion_s_warning_says_when_it_goes_and_how_to_keep_the_account() {
        // 03:30 UTC on the 21st is still the 20th in Bogotá.
        let email = IdentityEmail::deletion_warning(address(), datetime!(2026-12-21 03:30 UTC));
        assert_eq!(email.to().as_str(), "ana@example.com");
        assert_eq!(email.subject(), "Tu cuenta de Barras se borrará");
        assert_eq!(
            email.text(),
            concat!(
                "Hola:\n\n",
                "Pediste borrar tu cuenta de Barras. La borraremos el 20 de diciembre de 2026 ",
                "a las 22:30, hora de Colombia, con todos sus datos.\n\n",
                "Si cambias de opinión, entra a Barras antes de esa fecha ",
                "y elige conservar tu cuenta.\n\n",
                "Si no lo pediste tú, entra a Barras y conserva tu cuenta.\n",
            )
        );
    }

    #[test]
    fn a_deletion_s_last_email_names_the_address_the_account_had() {
        let email = IdentityEmail::deletion_completed(address());
        assert_eq!(email.to().as_str(), "ana@example.com");
        assert_eq!(email.subject(), "Borramos tu cuenta de Barras");
        assert_eq!(
            email.text(),
            concat!(
                "Hola:\n\n",
                "Borramos tu cuenta de Barras, la de ana@example.com, con todos sus datos.\n\n",
                "Solo guardamos la prueba de los consentimientos que aceptaste, como pide la ley. ",
                "La encontramos por esta dirección de correo.\n\n",
                "Si quieres volver, puedes crear una cuenta nueva cuando quieras.\n",
            )
        );
    }

    #[test]
    fn debug_shows_the_kind_and_neither_the_code_nor_the_address() {
        let added = IdentityEmail::passkey_added(address(), datetime!(2026-12-20 20:04 UTC));
        let warning = IdentityEmail::deletion_warning(address(), datetime!(2026-12-21 03:30 UTC));
        let completed = IdentityEmail::deletion_completed(address());
        let cases = [
            (code_email(), "SignInCode"),
            (added, "PasskeyAdded"),
            (warning, "DeletionWarning"),
            (completed, "DeletionCompleted"),
        ];
        for (email, kind) in cases {
            let shown = format!("{email:?}");
            assert!(shown.contains(kind), "{shown}");
            assert!(
                !shown.contains("042917") && !shown.contains("ana@"),
                "{shown}"
            );
        }
    }

    #[test]
    fn each_kind_has_the_code_the_log_shows() {
        let added = IdentityEmail::passkey_added(address(), datetime!(2026-12-20 20:04 UTC));
        let warning = IdentityEmail::deletion_warning(address(), datetime!(2026-12-21 03:30 UTC));
        let completed = IdentityEmail::deletion_completed(address());
        assert_eq!(code_email().kind().code(), "sign_in_code");
        assert_eq!(added.kind().code(), "passkey_added");
        assert_eq!(warning.kind().code(), "deletion_warning");
        assert_eq!(completed.kind().code(), "deletion_completed");
    }
}
