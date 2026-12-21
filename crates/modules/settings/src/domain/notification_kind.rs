//! `NotificationKind`: what a notification is about, which a person turns on or off in the menu
//! (BAR-97 spec §3.14; BAR-31 plan S1).

use barras_kernel::fixed_code::FixedCode;

/// A kind of notification, in the wireframe's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NotificationKind {
    /// A price the person asked to be told about; Pro.
    PriceAlerts,
    /// A favourite that moves strongly.
    Trends,
    /// News of the favourites.
    News,
    /// Goals and budgets.
    Goals,
}

impl NotificationKind {
    /// Whether the kind is on for a person who has not moved its switch.
    pub fn default_enabled(self) -> bool {
        match self {
            Self::PriceAlerts | Self::Trends | Self::Goals => true,
            Self::News => false,
        }
    }
}

impl FixedCode for NotificationKind {
    const ALL: &'static [Self] = &[Self::PriceAlerts, Self::Trends, Self::News, Self::Goals];

    fn code(self) -> &'static str {
        match self {
            Self::PriceAlerts => "price_alerts",
            Self::Trends => "trends",
            Self::News => "news",
            Self::Goals => "goals",
        }
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::fixed_code::assert_catalog;

    use super::*;

    #[test]
    fn its_codes_are_these_in_this_order() {
        assert_catalog::<NotificationKind>(&["price_alerts", "trends", "news", "goals"], "budgets");
    }

    #[test]
    fn every_kind_is_on_by_default_but_news() {
        let defaults: Vec<bool> = NotificationKind::ALL
            .iter()
            .map(|kind| kind.default_enabled())
            .collect();

        assert_eq!(defaults, [true, true, false, true]);
    }
}
