//! The fake of the news of the instruments.

use std::collections::HashMap;
use std::sync::Mutex;

use async_trait::async_trait;
use barras_kernel::InstrumentId;
use time::{Duration, OffsetDateTime};

use super::Outage;
use crate::domain::errors::MarketsError;
use crate::domain::market_headline::{LATEST_HEADLINES, MarketHeadline};
use crate::domain::market_listing::Attribution;
use crate::ports::LatestHeadlines;

/// The headlines of each instrument in memory.
#[derive(Debug, Default)]
pub struct FakeLatestHeadlines {
    kept: Mutex<HashMap<InstrumentId, Vec<MarketHeadline>>>,
    pub outage: Outage,
}

impl FakeLatestHeadlines {
    /// Keeps these as the instrument's headlines.
    pub fn publish(&self, instrument: InstrumentId, headlines: Vec<MarketHeadline>) {
        let mut kept = self.kept.lock().expect("no test failed while it held it");
        kept.insert(instrument, headlines);
    }
}

#[async_trait]
impl LatestHeadlines for FakeLatestHeadlines {
    async fn of(&self, instrument: InstrumentId) -> Result<Vec<MarketHeadline>, MarketsError> {
        self.outage.check()?;
        let kept = self.kept.lock().expect("no test failed while it held it");
        let mut headlines = kept.get(&instrument).cloned().unwrap_or_default();
        headlines.sort_by_key(|headline| std::cmp::Reverse(headline.published_at));
        headlines.truncate(LATEST_HEADLINES);
        Ok(headlines)
    }
}

/// A headline published as many minutes after 1970 began.
pub fn sample_headline(title: &str, minutes: i64) -> MarketHeadline {
    MarketHeadline {
        title: title.to_owned(),
        link: format!("https://www.elespectador.com/economia/{minutes}/"),
        published_at: OffsetDateTime::UNIX_EPOCH + Duration::minutes(minutes),
        section: Some("economia".to_owned()),
        attribution: Attribution {
            source: "El Espectador",
            text: "Fuente: El Espectador",
            link: "https://www.elespectador.com/",
        },
    }
}
