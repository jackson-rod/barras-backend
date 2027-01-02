//! `ReachedAlert`: an alert whose price was reached, and the notice that says so (BAR-57 plan R6,
//! R10).

use barras_kernel::{Currency, UserId};
use time::OffsetDateTime;

use super::market_number::MarketPrice;
use super::price_alert::PriceAlertId;

/// How far back the bars are looked at, in minutes: what `market_bars` mends, so that a restart or a
/// gap mended late loses no alert.
pub const LOOKED_BACK_MINUTES: u16 = 1_000;

/// A waiting alert whose price one of the bars since it was turned on reached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReachedAlert {
    pub id: PriceAlertId,
    pub user: UserId,
    /// What tells it from the same alert turned on again, which waits for bars of its own.
    pub turned_on_at: OffsetDateTime,
    /// The instrument's name.
    pub name: String,
    pub price: MarketPrice,
    pub currency: Currency,
}

/// What a phone shows, in one language.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoticeText {
    pub title: String,
    pub body: String,
}

/// The notice of an alert in each language of the app. It says what was reached and nothing else: no
/// advice, and nothing of the person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlertNotice {
    pub es: NoticeText,
    pub en: NoticeText,
}

impl ReachedAlert {
    pub fn notice(&self) -> AlertNotice {
        let (name, currency) = (&self.name, self.currency.as_str());
        let (es, en) = (written(self.price, '.', ','), written(self.price, ',', '.'));
        AlertNotice {
            es: NoticeText {
                title: "Alerta de precio".to_owned(),
                body: format!("{name} llegó a {es} {currency}."),
            },
            en: NoticeText {
                title: "Price alert".to_owned(),
                body: format!("{name} reached {en} {currency}."),
            },
        }
    }
}

/// The price whole, never rounded, with a mark at each thousand: with no decimals when it has none,
/// and with two at least when it has any, as money is read.
fn written(price: MarketPrice, thousands: char, point: char) -> String {
    let text = price.decimal().normalize().to_string();
    let (whole, decimals) = text.split_once('.').unwrap_or((&text, ""));
    let mut written = String::new();
    for (place, digit) in whole.chars().enumerate() {
        if place > 0 && (whole.len() - place).is_multiple_of(3) {
            written.push(thousands);
        }
        written.push(digit);
    }
    if !decimals.is_empty() {
        written.push(point);
        written.push_str(&format!("{decimals:0<2}"));
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::reached_alert;

    #[test]
    fn the_notice_names_the_instrument_and_the_price_as_each_language_writes_it() {
        for (price, es, en) in [
            ("100000", "100.000", "100,000"),
            ("100", "100", "100"),
            ("1234567.5", "1.234.567,50", "1,234,567.50"),
            ("1000.25", "1.000,25", "1,000.25"),
            ("0.5", "0,50", "0.50"),
            ("0.00001234", "0,00001234", "0.00001234"),
        ] {
            let mut alert = reached_alert(1);
            alert.price = MarketPrice::parse(price).unwrap();

            let notice = alert.notice();

            assert_eq!(notice.es.title, "Alerta de precio");
            assert_eq!(notice.es.body, format!("Bitcoin llegó a {es} USD."));
            assert_eq!(notice.en.title, "Price alert");
            assert_eq!(notice.en.body, format!("Bitcoin reached {en} USD."));
        }
    }
}
