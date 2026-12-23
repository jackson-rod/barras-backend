//! `Headline`: the title and the link of an article, never its text (ADR-0021; BAR-37 plan R3, R4).

use barras_kernel::{InstrumentId, define_id, written_name};
use thiserror::Error;
use time::format_description::well_known::Rfc2822;
use time::{Duration, OffsetDateTime, UtcOffset};

define_id!(
    /// Identifies a headline.
    HeadlineId
);

/// The code of the one source, the name of its provider.
const SOURCE: &str = "el_espectador";
/// Where every article of the source is. A constant of the source, not the host of the configured
/// feed, which a test points at a recorded one. It ends in `/`, so that no other host begins with
/// it.
const ORIGIN: &str = "https://www.elespectador.com/";

const LONGEST_LINK: usize = 2_048;
const LONGEST_TITLE: usize = 300;
const LONGEST_SECTION: usize = 64;
/// How far ahead of now a headline may be dated, as the clocks of two machines differ: past it, it
/// would stay the newest until its date came.
const MOST_AHEAD: Duration = Duration::minutes(5);

/// An item of the feed: its three texts, as the feed writes them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeedItem {
    pub title: String,
    pub link: String,
    /// In the form of RFC 2822.
    pub published_at: String,
}

/// Why an item of the feed makes no headline. It names the rule broken, never the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Error)]
pub enum HeadlineRefused {
    #[error("the link is not one of the source's, or is too long")]
    Link,
    #[error("the title is empty, too long or holds a forbidden character")]
    Title,
    #[error("the date is not in the form of RFC 2822")]
    Date,
    #[error("the date is more than 5 minutes ahead")]
    DatedAhead,
}

impl HeadlineRefused {
    /// The stable code of the refusal, for the log alone: no route answers it.
    pub const fn code(self) -> &'static str {
        match self {
            Self::Link => "HEADLINE_LINK_REFUSED",
            Self::Title => "HEADLINE_TITLE_REFUSED",
            Self::Date => "HEADLINE_DATE_REFUSED",
            Self::DatedAhead => "HEADLINE_DATED_AHEAD",
        }
    }
}

/// A headline of the source: a title of 1 to 300 characters, trimmed, by the kernel's rule of a
/// written name; a link to an article of the source, of at most 2,048 characters; and its date.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Headline {
    title: String,
    link: String,
    published_at: OffsetDateTime,
}

impl Headline {
    pub fn new(
        title: &str,
        link: &str,
        published_at: OffsetDateTime,
    ) -> Result<Self, HeadlineRefused> {
        if !is_link(link) {
            return Err(HeadlineRefused::Link);
        }
        let title = written_name(title, LONGEST_TITLE).map_err(|_| HeadlineRefused::Title)?;
        // The last hours of the year 9999 have no time in UTC that can be held.
        let published_at = published_at
            .checked_to_offset(UtcOffset::UTC)
            .ok_or(HeadlineRefused::Date)?;
        Ok(Self {
            title: title.to_owned(),
            link: link.to_owned(),
            published_at,
        })
    }

    /// The headline an item of the feed makes at `now`.
    pub fn read(item: &FeedItem, now: OffsetDateTime) -> Result<Self, HeadlineRefused> {
        let published_at = OffsetDateTime::parse(&item.published_at, &Rfc2822)
            .map_err(|_| HeadlineRefused::Date)?;
        let headline = Self::new(&item.title, &item.link, published_at)?;
        if headline.published_at > now + MOST_AHEAD {
            return Err(HeadlineRefused::DatedAhead);
        }
        Ok(headline)
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn link(&self) -> &str {
        &self.link
    }

    /// In UTC.
    pub fn published_at(&self) -> OffsetDateTime {
        self.published_at
    }

    /// The code of the source, which the link tells.
    pub fn source(&self) -> &'static str {
        SOURCE
    }

    /// The section of the source the article is in, as `economia`: the first segment of the link's
    /// path, when it is 1 to 64 lower-case letters, digits and hyphens and another segment follows.
    /// Alone, it would be the article's own name, or the page of a section.
    pub fn section(&self) -> Option<&str> {
        let path = self.link.strip_prefix(ORIGIN)?.split(['?', '#']).next()?;
        let (first, rest) = path.split_once('/')?;
        let is_allowed =
            |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-';
        let is_section =
            (1..=LONGEST_SECTION).contains(&first.len()) && first.bytes().all(is_allowed);
        let is_followed = !rest.is_empty() && !rest.starts_with('/');
        (is_section && is_followed).then_some(first)
    }
}

fn is_link(text: &str) -> bool {
    text.starts_with(ORIGIN) && text.len() <= LONGEST_LINK && text.bytes().all(is_of_a_url)
}

/// Whether a URL may hold the byte: the unreserved and the reserved characters of RFC 3986, and the
/// `%` of an encoded one. An accent or a space comes encoded, or the text is no URL.
fn is_of_a_url(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"-._~:/?#[]@!$&'()*+,;=%".contains(&byte)
}

/// A headline to keep, with the instruments its title names, each once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaggedHeadline {
    pub headline: Headline,
    pub instruments: Vec<InstrumentId>,
}

/// A headline kept, with the instruments it was tagged with, by id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedHeadline {
    pub id: HeadlineId,
    pub headline: Headline,
    pub instruments: Vec<InstrumentId>,
}

/// Whom the headlines are owed to, which the screen that shows them must say (ADR-0012). One for
/// them all, since every headline is of the one source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Attribution {
    /// The source, named as it asks to be.
    pub source: &'static str,
    pub text: &'static str,
    pub link: &'static str,
}

#[cfg(test)]
mod tests {
    use time::macros::datetime;

    use super::*;

    const NOW: OffsetDateTime = datetime!(2026-12-23 15:00 UTC);
    const LINK: &str = "https://www.elespectador.com/economia/el-dolar-baja/";

    fn read(title: &str, link: &str, published_at: &str) -> Result<Headline, HeadlineRefused> {
        let item = FeedItem {
            title: title.to_owned(),
            link: link.to_owned(),
            published_at: published_at.to_owned(),
        };
        Headline::read(&item, NOW)
    }

    fn with_link(link: &str) -> Result<Headline, HeadlineRefused> {
        Headline::new("El dólar baja", link, NOW)
    }

    #[test]
    fn an_item_makes_a_headline_with_its_title_trimmed_and_its_date_in_utc() {
        let headline = read(
            "\n  ¿El dólar baja? \t",
            LINK,
            "Wed, 23 Dec 2026 09:30:05 -0500",
        )
        .unwrap();
        assert_eq!(headline.title(), "¿El dólar baja?");
        assert_eq!(headline.link(), LINK);
        assert_eq!(headline.section(), Some("economia"));
        assert_eq!(headline.source(), "el_espectador");
        assert_eq!(headline.published_at(), datetime!(2026-12-23 14:30:05 UTC));
        assert_eq!(headline.published_at().offset(), UtcOffset::UTC);
    }

    #[test]
    fn a_link_of_another_host_or_scheme_is_refused() {
        for link in [
            "",
            "http://www.elespectador.com/economia/a/",
            "https://elespectador.com/economia/a/",
            "https://www.elespectador.com",
            "https://www.elespectador.com.evil.co/economia/a/",
            "https://www.elespectador.com@evil.co/economia/a/",
            "https://evil.co/https://www.elespectador.com/",
            " https://www.elespectador.com/economia/a/",
        ] {
            assert_eq!(with_link(link), Err(HeadlineRefused::Link), "{link:?}");
        }
    }

    #[test]
    fn a_link_holds_at_most_2048_characters() {
        let of_length = |length: usize| format!("{ORIGIN}{}", "a".repeat(length - ORIGIN.len()));
        assert!(with_link(&of_length(2_048)).is_ok());
        assert_eq!(with_link(&of_length(2_049)), Err(HeadlineRefused::Link));
    }

    #[test]
    fn a_link_holds_only_the_characters_of_a_url() {
        let every = "AZaz09-._~:/?#[]@!$&'()*+,;=%C3%B1";
        assert!(with_link(&format!("{ORIGIN}{every}")).is_ok());
        for refused in [
            ' ', '\n', '\0', '"', '<', '>', '\\', '^', '`', '{', '|', '}', 'ñ', '\u{202E}',
        ] {
            let link = format!("{ORIGIN}economia/{refused}/");
            assert_eq!(with_link(&link), Err(HeadlineRefused::Link), "{refused:?}");
        }
    }

    #[test]
    fn a_title_has_1_to_300_characters_once_trimmed_and_no_control_character() {
        let longest = "ñ".repeat(300);
        let headline = Headline::new(&format!(" {longest} "), LINK, NOW).unwrap();
        assert_eq!(headline.title(), longest);
        for title in ["", " \n ", &"a".repeat(301), "a\nb", "a\u{202E}b"] {
            let refused = Headline::new(title, LINK, NOW);
            assert_eq!(refused, Err(HeadlineRefused::Title), "{title:?}");
        }
    }

    #[test]
    fn the_section_is_the_first_segment_when_another_follows() {
        let longest = "a".repeat(64);
        for (path, section) in [
            ("economia/el-dolar/", Some("economia")),
            ("mundo-24/a?b=c", Some("mundo-24")),
            (&format!("{longest}/a"), Some(longest.as_str())),
            (&format!("{longest}a/a"), None),
            ("", None),
            ("el-dolar-baja", None),
            ("economia/", None),
            ("economia/?b=c", None),
            ("economia?b=/c", None),
            ("economia#/c", None),
            ("economia//a", None),
            ("/economia/a", None),
            ("Economia/a", None),
            ("econom%C3%ADa/a", None),
            ("mas_leidas/a", None),
        ] {
            let headline = with_link(&format!("{ORIGIN}{path}")).unwrap();
            assert_eq!(headline.section(), section, "{path:?}");
        }
    }

    #[test]
    fn a_date_is_read_in_the_forms_of_rfc_2822() {
        for text in [
            "Wed, 23 Dec 2026 15:00:00 +0000",
            "Wed, 23 Dec 2026 15:00:00 GMT",
            "23 Dec 2026 10:00 -0500",
        ] {
            let headline = read("a", LINK, text).unwrap();
            assert_eq!(headline.published_at(), NOW, "{text:?}");
        }
    }

    #[test]
    fn a_text_that_is_no_such_date_is_refused() {
        for text in [
            "",
            "yesterday",
            "2026-12-23T15:00:00Z",
            "Wed, 23 Dec 2026",
            "Wed, 32 Dec 2026 15:00:00 +0000",
            "Wed, 23 Dec 2026 15:00:00 +0000 and more",
            // In UTC it is in the year 10000.
            "Fri, 31 Dec 9999 23:59:59 -0100",
        ] {
            let refused = read("a", LINK, text);
            assert_eq!(refused, Err(HeadlineRefused::Date), "{text:?}");
        }
    }

    #[test]
    fn a_headline_dated_more_than_5_minutes_ahead_is_refused() {
        assert!(read("a", LINK, "Wed, 23 Dec 2026 15:05:00 +0000").is_ok());
        let ahead = read("a", LINK, "Wed, 23 Dec 2026 15:05:01 +0000");
        assert_eq!(ahead, Err(HeadlineRefused::DatedAhead));
    }

    #[test]
    fn each_refusal_has_its_code_and_a_message() {
        for (refused, code) in [
            (HeadlineRefused::Link, "HEADLINE_LINK_REFUSED"),
            (HeadlineRefused::Title, "HEADLINE_TITLE_REFUSED"),
            (HeadlineRefused::Date, "HEADLINE_DATE_REFUSED"),
            (HeadlineRefused::DatedAhead, "HEADLINE_DATED_AHEAD"),
        ] {
            assert_eq!(refused.code(), code);
            assert!(!refused.to_string().is_empty(), "{code} has no message");
        }
    }
}
