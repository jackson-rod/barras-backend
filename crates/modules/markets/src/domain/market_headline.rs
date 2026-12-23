//! `MarketHeadline`: a headline as an instrument's page shows it (BAR-32 spec §3.8; BAR-37 plan
//! R7).

use time::OffsetDateTime;

use super::market_listing::Attribution;

/// How many headlines an instrument's page shows at most.
pub const LATEST_HEADLINES: usize = 3;

/// A headline that names an instrument. Its fields are public: news, which keeps it, holds its
/// rules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarketHeadline {
    pub title: String,
    pub link: String,
    pub published_at: OffsetDateTime,
    /// The section of the source it was published in, when its link names one.
    pub section: Option<String>,
    /// Whom it is owed to.
    pub attribution: Attribution,
}

/// Adds to those a page credits already whom its headlines are owed to, each once.
pub fn credit(credited: &mut Vec<Attribution>, headlines: &[MarketHeadline]) {
    for headline in headlines {
        if !credited.contains(&headline.attribution) {
            credited.push(headline.attribution);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::sample_headline;

    #[test]
    fn each_source_shown_is_credited_once_after_those_credited_already() {
        let one = sample_headline("Uno", 1);
        let prices = Attribution {
            source: "Bitstamp",
            ..one.attribution
        };
        let mut credited = vec![prices];

        credit(&mut credited, &[]);
        assert_eq!(credited, [prices]);

        credit(&mut credited, &[one.clone(), sample_headline("Dos", 2)]);
        assert_eq!(credited, [prices, one.attribution]);
    }
}
