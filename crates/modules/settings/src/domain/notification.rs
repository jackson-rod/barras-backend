//! `Notification` and `NotificationTexts`: what a notification says, in each language the app
//! speaks (BAR-97 spec §3.16; BAR-31 plan S1).

use super::language::Language;

/// The text of one notification: it shows on a locked screen, so it never says what the person
/// owns or how much, and it is never advice (ADR-0022).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notification {
    pub title: String,
    pub body: String,
}

/// One notification written in each language the app speaks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationTexts {
    pub es: Notification,
    pub en: Notification,
}

impl NotificationTexts {
    /// The text in the person's language: Spanish while they have chosen none (BAR-96 spec §3.7).
    pub fn in_language(&self, language: Option<Language>) -> &Notification {
        match language {
            Some(Language::En) => &self.en,
            Some(Language::Es) | None => &self.es,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts() -> NotificationTexts {
        let text = |title: &str, body: &str| Notification {
            title: title.to_owned(),
            body: body.to_owned(),
        };
        NotificationTexts {
            es: text("Hola", "Una prueba"),
            en: text("Hello", "A test"),
        }
    }

    #[test]
    fn each_language_reads_its_own_text() {
        let texts = texts();

        assert_eq!(texts.in_language(Some(Language::Es)).title, "Hola");
        assert_eq!(texts.in_language(Some(Language::En)).title, "Hello");
    }

    #[test]
    fn a_person_with_no_language_reads_the_spanish_text() {
        let texts = texts();

        assert_eq!(texts.in_language(None), &texts.es);
    }
}
