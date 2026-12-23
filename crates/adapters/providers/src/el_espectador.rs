//! The headlines of El Espectador (BAR-37 plan, task 4): the RSS feed of a section, in XML, of which
//! the provider keeps the title, the link and the date of each item, and never the text of an
//! article, which the feed carries whole (ADR-0021). One provider of the template, `el_espectador`.
//!
//! This adapter reads the three texts as the feed writes them; whether they make a headline is the
//! news module's decision (R3).

use std::fmt;

use async_trait::async_trait;
use barras_news::domain::errors::NewsError;
use barras_news::domain::headline::FeedItem;
use barras_news::ports::HeadlineSource;
use quick_xml::Reader;
use quick_xml::escape::resolve_xml_entity;
use quick_xml::events::{BytesRef, Event};
use url::Url;

use crate::error::{Cause, Kind};
use crate::{
    Attribution, BuildError, ClientSettings, ProviderClient, ProviderError, ProviderMetrics,
    SourceUrl, UserAgent,
};

/// The provider's name, which labels its metrics.
const NAME: &str = "el_espectador";

/// What Barras shows beside the headlines.
pub const ATTRIBUTION: Attribution = Attribution {
    source: "El Espectador",
    text: "Fuente: El Espectador",
    link: "https://www.elespectador.com/",
};

/// The longest feed read: some fifteen times the one read on 2026-12-23, of 142 KB.
const LONGEST_FEED: usize = 2 * 1024 * 1024;

/// A provider that reads the feed at its URL.
pub struct ElEspectadorProvider {
    client: ProviderClient,
    feed: Url,
}

impl ElEspectadorProvider {
    /// The provider of the feed at `source`, its whole URL, as
    /// `https://www.elespectador.com/arc/outboundfeeds/discover/category/economia/`; its requests
    /// name `user_agent`. It reads at most 2 MiB, or less when `settings` say so.
    pub fn new(
        source: &SourceUrl,
        user_agent: &UserAgent,
        settings: ClientSettings,
        metrics: &ProviderMetrics,
    ) -> Result<Self, BuildError> {
        Ok(Self {
            client: ProviderClient::new(NAME, user_agent, capped(settings), metrics)?,
            feed: source.url().clone(),
        })
    }

    /// What Barras shows beside the headlines.
    pub fn attribution(&self) -> Attribution {
        ATTRIBUTION
    }

    /// Reads every item the feed holds now, in its order. A text an item lacks, or one
    /// that names an entity XML does not define, as `&nbsp;`, is empty, so that the module refuses
    /// that item alone. A document that is not XML, has no channel or is cut short is
    /// `PROVIDER_UNEXPECTED_RESPONSE`.
    pub async fn fetch(&self) -> Result<Vec<FeedItem>, ProviderError> {
        self.client.get(&self.feed, items_of).await
    }
}

#[async_trait]
impl HeadlineSource for ElEspectadorProvider {
    async fn items(&self) -> Result<Vec<FeedItem>, NewsError> {
        let read = self.fetch().await;
        read.map_err(|error| NewsError::FeedFailed(error.into()))
    }
}

/// Names the source's host alone: a URL's user, path and query can hold a key.
impl fmt::Debug for ElEspectadorProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ElEspectadorProvider")
            .field("host", &self.feed.host_str().unwrap_or_default())
            .finish_non_exhaustive()
    }
}

fn capped(settings: ClientSettings) -> ClientSettings {
    ClientSettings {
        max_body_bytes: settings.max_body_bytes.min(LONGEST_FEED),
        ..settings
    }
}

/// The items of the feed in `body`, read as a stream of events, so that a text it does not keep is
/// passed over where it stands and never copied. No error quotes the document: the reader's own can
/// name what it holds, so its place alone is kept.
fn items_of(body: &[u8]) -> Result<Vec<FeedItem>, Cause> {
    let text = str::from_utf8(body).map_err(|error| not_xml(error.valid_up_to() as u64))?;
    let mut reader = Reader::from_str(text);
    let mut feed = Feed::default();
    loop {
        let event = reader.read_event();
        let event = event.map_err(|_| not_xml(reader.error_position()))?;
        if matches!(event, Event::Eof) {
            return feed.end();
        }
        feed.take(&event)
            .ok_or_else(|| not_xml(reader.buffer_position()))?;
    }
}

fn not_xml(byte: u64) -> Cause {
    Cause::new(Kind::NotXml { byte })
}

/// The character a reference stands for: by its number, none when XML has no such character; or by
/// one of the five names XML defines, `Some(None)` for another, as HTML's `&nbsp;`, which has no
/// meaning without a DTD, and the reader follows none.
fn character(reference: &BytesRef<'_>) -> Option<Option<char>> {
    if reference.is_char_ref() {
        reference.resolve_char_ref().ok()?.map(Some)
    } else {
        let named = resolve_xml_entity(&reference.xml10_content());
        Some(named.and_then(|text| text.chars().next()))
    }
}

/// An element of the document, by its place in it: one of the same name elsewhere, as an image's
/// `title`, is `Other`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Element {
    Rss,
    Channel,
    Item,
    Title,
    Link,
    PubDate,
    Other,
}

impl Element {
    /// The element of this name directly inside `parent`, or at the root of the document. A name
    /// with a prefix, as `media:title`, is another name.
    fn inside(parent: Option<Self>, name: &str) -> Self {
        match (parent, name) {
            (None, "rss") => Self::Rss,
            (Some(Self::Rss), "channel") => Self::Channel,
            (Some(Self::Channel), "item") => Self::Item,
            (Some(Self::Item), "title") => Self::Title,
            (Some(Self::Item), "link") => Self::Link,
            (Some(Self::Item), "pubDate") => Self::PubDate,
            _ => Self::Other,
        }
    }
}

/// What was read of the feed so far.
#[derive(Debug, Default)]
struct Feed {
    /// The elements open now, from the root.
    open: Vec<Element>,
    has_channel: bool,
    items: Vec<FeedItem>,
}

impl Feed {
    /// Takes the next event of the document; none when it holds a reference XML has no character
    /// for.
    fn take(&mut self, event: &Event<'_>) -> Option<()> {
        match event {
            Event::Start(element) => self.open(element.name().into_inner()),
            Event::End(_) => self.close(),
            Event::Empty(element) => {
                self.open(element.name().into_inner());
                self.close();
            }
            // A text comes in pieces: around each reference, each comment and each CDATA section.
            Event::Text(piece) => self.add(&piece.xml10_content()),
            Event::CData(piece) => self.add(&piece.xml10_content()),
            Event::GeneralRef(reference) => return self.add_reference(reference),
            _ => {}
        }
        Some(())
    }

    fn add(&mut self, piece: &str) {
        if let Some(kept) = self.kept() {
            kept.push_str(piece);
        }
    }

    fn add_reference(&mut self, reference: &BytesRef<'_>) -> Option<()> {
        if let Some(kept) = self.kept() {
            match character(reference)? {
                Some(character) => kept.push(character),
                None => self.give_up(),
            }
        }
        Some(())
    }

    fn open(&mut self, name: &str) {
        let element = Element::inside(self.open.last().copied(), name);
        self.open.push(element);
        match element {
            Element::Channel => self.has_channel = true,
            Element::Item => self.items.push(FeedItem {
                title: String::new(),
                link: String::new(),
                published_at: String::new(),
            }),
            // Of two in one item the last stays: joined, two links would read as one.
            _ => {
                if let Some(kept) = self.kept() {
                    kept.clear();
                }
            }
        }
    }

    fn close(&mut self) {
        self.open.pop();
    }

    /// The text the innermost open element adds to; none when the feed keeps none of it.
    fn kept(&mut self) -> Option<&mut String> {
        let item = self.items.last_mut()?;
        match self.open.last()? {
            Element::Title => Some(&mut item.title),
            Element::Link => Some(&mut item.link),
            Element::PubDate => Some(&mut item.published_at),
            _ => None,
        }
    }

    /// Empties the text the innermost open element adds to, and keeps nothing more of that element:
    /// one of its characters is unknown. An empty text makes the module refuse its item, while the
    /// document refused whole would stop every headline for as long as the feed carries that item.
    fn give_up(&mut self) {
        if let Some(kept) = self.kept() {
            kept.clear();
        }
        if let Some(element) = self.open.last_mut() {
            *element = Element::Other;
        }
    }

    /// The items, once the document ended. The reader takes an end with elements still open.
    fn end(mut self) -> Result<Vec<FeedItem>, Cause> {
        if !self.open.is_empty() {
            return Err(Cause::new(Kind::CutShort));
        }
        if !self.has_channel {
            return Err(Cause::new(Kind::NotAFeed));
        }
        // A feed may write each on a line of its own, and the module takes both as they come.
        for item in &mut self.items {
            item.link = item.link.trim().to_owned();
            item.published_at = item.published_at.trim().to_owned();
        }
        Ok(self.items)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The items of a feed whose channel holds `inside`.
    fn items_in(inside: &str) -> Result<Vec<FeedItem>, Kind> {
        read(&format!("<rss><channel>{inside}</channel></rss>"))
    }

    fn read(document: &str) -> Result<Vec<FeedItem>, Kind> {
        items_of(document.as_bytes()).map_err(|cause| cause.kind())
    }

    /// The title of the one item, whose `title` element holds `inside`.
    fn title_of(inside: &str) -> Result<String, Kind> {
        let items = items_in(&format!("<item><title>{inside}</title></item>"))?;
        let [item] = items.try_into().unwrap();
        Ok(item.title)
    }

    fn item(title: &str, link: &str, published_at: &str) -> FeedItem {
        FeedItem {
            title: title.to_owned(),
            link: link.to_owned(),
            published_at: published_at.to_owned(),
        }
    }

    #[test]
    fn a_title_in_several_pieces_is_read_whole() {
        for (inside, title) in [
            ("A &amp; B", "A & B"),
            ("A &#038; B", "A & B"),
            ("caf&#233; y caf&#xE9;", "café y café"),
            ("&lt;b&gt; &quot;a&quot; &apos;b&apos;", "<b> \"a\" 'b'"),
            (
                "<![CDATA[El <b>dólar</b> &amp; más]]>",
                "El <b>dólar</b> &amp; más",
            ),
            (
                "El <![CDATA[dólar]]> baja<!-- hoy --> ya",
                "El dólar baja ya",
            ),
            ("", ""),
        ] {
            assert_eq!(title_of(inside).as_deref(), Ok(title), "{inside}");
        }
    }

    #[test]
    fn an_entity_xml_does_not_define_empties_the_text_that_holds_it_and_no_other() {
        for inside in [
            "a&nbsp;b",
            "&oacute;",
            "a&nbsp;<![CDATA[b]]>&amp;c",
            "a&nbsp;<i>b</i>c",
        ] {
            assert_eq!(title_of(inside).as_deref(), Ok(""), "{inside}");
        }
        let items = items_in(
            "<item><title>a</title><link>b&nbsp;b</link><pubDate>c</pubDate></item>\
             <item><title>a</title><link>b</link><pubDate>c&nbsp;c</pubDate></item>\
             <item><title>a&nbsp;a</title><title>a</title><link>b</link></item>\
             <item><description>d&nbsp;d</description><title>a</title></item>",
        );
        let expected = vec![
            item("a", "", "c"),
            item("a", "b", ""),
            item("a", "b", ""),
            item("a", "", ""),
        ];
        assert_eq!(items, Ok(expected));
    }

    #[test]
    fn a_reference_that_is_not_well_formed_refuses_the_document() {
        for inside in ["&#0;", "&#xD800;", "&#x;", "a & b"] {
            let refused = title_of(inside).unwrap_err();
            assert!(matches!(refused, Kind::NotXml { .. }), "{inside}");
        }
    }

    #[test]
    fn an_element_is_kept_by_its_place_and_not_by_its_name_alone() {
        let items = items_in(
            "<title>El canal</title><link>https://a.example/</link>\
             <image><title>La imagen</title><item><title>Otra</title></item></image>\
             <item>\
               <media:content><media:title>La foto</media:title><title>Pie</title></media:content>\
               <title>El titular</title><media:title>La foto</media:title>\
               <atom:link href=\"https://b.example/\"/><link>https://c.example/</link>\
               <source><pubDate>ayer</pubDate></source><pubDate>hoy</pubDate>\
             </item>",
        );
        let expected = item("El titular", "https://c.example/", "hoy");
        assert_eq!(items, Ok(vec![expected]));
        // An item outside the channel, as in another form of RSS.
        let outside = "<rss><channel/><item><title>a</title></item></rss>";
        assert_eq!(read(outside), Ok(vec![]));
    }

    #[test]
    fn the_link_and_the_date_are_trimmed_and_the_title_is_as_written() {
        let items = items_in(
            "<item><title>\n a \n</title><link>\n\t<![CDATA[ https://a.example/ ]]>\n</link>\
             <pubDate>\r\n hoy \r\n</pubDate></item>",
        );
        assert_eq!(
            items,
            Ok(vec![item("\n a \n", "https://a.example/", "hoy")])
        );
    }

    #[test]
    fn a_text_an_item_lacks_is_empty_and_of_two_the_last_stays() {
        let items = items_in(
            "<item/><item><title/><link>a</link></item>\
             <item><title>a</title><link>a</link><link>b</link></item>",
        );
        let expected = vec![item("", "", ""), item("", "a", ""), item("a", "b", "")];
        assert_eq!(items, Ok(expected));
    }

    #[test]
    fn a_channel_without_items_is_a_feed_and_a_document_without_a_channel_is_none() {
        assert_eq!(items_in(""), Ok(vec![]));
        assert_eq!(
            read("\u{feff}<?xml version=\"1.0\"?><rss><channel/></rss>"),
            Ok(vec![])
        );
        for document in [
            "",
            "{\"items\": []}",
            "<rss></rss>",
            "<channel></channel>",
            "<rss><a><channel/></a></rss>",
            "<html><body><p>En mantenimiento</p></body></html>",
        ] {
            assert_eq!(read(document), Err(Kind::NotAFeed), "{document}");
        }
    }

    #[test]
    fn a_document_cut_short_anywhere_is_refused() {
        let whole =
            "<rss><channel><item><title><![CDATA[a]]> &amp; é</title></item></channel></rss>";
        assert!(read(whole).is_ok());
        let cut = |at: usize| items_of(&whole.as_bytes()[..at]).is_err();
        assert!((0..whole.len()).all(cut));
        let after_an_item = whole.replace("</channel></rss>", "");
        assert_eq!(read(&after_an_item), Err(Kind::CutShort));
    }

    #[test]
    fn what_is_not_xml_is_refused_by_its_place_and_never_quoted() {
        let mismatched = items_of(b"<rss><channel></secreto></rss>").unwrap_err();
        assert_eq!(mismatched.to_string(), "the body is not XML, from byte 14");
        // Latin-1, which no declaration makes UTF-8.
        let latin = items_of(b"<rss><channel>caf\xe9</channel></rss>").unwrap_err();
        assert_eq!(latin.to_string(), "the body is not XML, from byte 17");
    }

    #[test]
    fn a_feed_has_at_most_2_mib_whatever_the_settings_allow() {
        let most = |max_body_bytes| {
            let settings = ClientSettings {
                max_body_bytes,
                ..ClientSettings::default()
            };
            capped(settings).max_body_bytes
        };
        assert_eq!(most(ClientSettings::default().max_body_bytes), 2_097_152);
        assert_eq!(most(10), 10);
    }
}
