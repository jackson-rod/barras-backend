//! `Notifications`: the switches of the notification kinds as a person stands (BAR-97 spec
//! §3.14; BAR-31 plan S1).

use std::collections::HashMap;

use barras_kernel::fixed_code::FixedCode;

use super::notification_kind::NotificationKind;

/// The choices a person made, one at most per kind. A kind whose switch they never moved
/// follows its default, so that a default can still change for those who left it alone.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Notifications {
    choices: HashMap<NotificationKind, bool>,
}

impl Notifications {
    /// Builds the switches from the choices stored; a later choice of a kind replaces an earlier.
    pub fn from_choices(choices: impl IntoIterator<Item = (NotificationKind, bool)>) -> Self {
        Self {
            choices: choices.into_iter().collect(),
        }
    }

    /// Whether the kind is on: the person's choice, or the kind's default when they made none.
    pub fn enabled(&self, kind: NotificationKind) -> bool {
        self.choices
            .get(&kind)
            .copied()
            .unwrap_or_else(|| kind.default_enabled())
    }

    /// Every kind, in the catalog's order, with whether it is on.
    pub fn iter(&self) -> impl Iterator<Item = (NotificationKind, bool)> + '_ {
        NotificationKind::ALL
            .iter()
            .map(|&kind| (kind, self.enabled(kind)))
    }

    /// The kinds whose switch the person moved, in the catalog's order, with their choice: what a
    /// store keeps, so that the others still follow their defaults.
    pub fn choices(&self) -> impl Iterator<Item = (NotificationKind, bool)> + '_ {
        NotificationKind::ALL
            .iter()
            .filter_map(|kind| Some((*kind, *self.choices.get(kind)?)))
    }
}

#[cfg(test)]
mod tests {
    use NotificationKind::{Goals, News, PriceAlerts, Trends};

    use super::*;

    fn read(notifications: &Notifications) -> Vec<(NotificationKind, bool)> {
        notifications.iter().collect()
    }

    #[test]
    fn a_person_who_chose_nothing_has_the_defaults_in_order() {
        let none = Notifications::default();

        assert_eq!(
            read(&none),
            [
                (PriceAlerts, true),
                (Trends, true),
                (News, false),
                (Goals, true)
            ]
        );
    }

    #[test]
    fn a_choice_overrides_the_default_either_way() {
        let notifications = Notifications::from_choices([(News, true), (Trends, false)]);

        assert_eq!(
            read(&notifications),
            [
                (PriceAlerts, true),
                (Trends, false),
                (News, true),
                (Goals, true)
            ]
        );
    }

    #[test]
    fn a_later_choice_of_a_kind_replaces_an_earlier() {
        let notifications = Notifications::from_choices([(Goals, false), (Goals, true)]);

        assert!(notifications.enabled(Goals));
    }

    #[test]
    fn a_choice_that_equals_its_default_is_kept() {
        let chosen = Notifications::from_choices([(PriceAlerts, true)]);

        assert!(chosen.enabled(PriceAlerts));
        assert_ne!(chosen, Notifications::default());
    }

    #[test]
    fn the_choices_are_the_kinds_moved_alone_in_the_catalog_s_order() {
        let notifications = Notifications::from_choices([(Goals, false), (PriceAlerts, true)]);

        let choices: Vec<_> = notifications.choices().collect();

        assert_eq!(choices, [(PriceAlerts, true), (Goals, false)]);
        assert_eq!(Notifications::default().choices().count(), 0);
    }

    #[test]
    fn the_choices_build_the_same_switches_again() {
        let notifications = Notifications::from_choices([(News, true), (Trends, false)]);

        assert_eq!(
            Notifications::from_choices(notifications.choices()),
            notifications
        );
    }

    #[test]
    fn the_same_choices_in_another_order_are_the_same_switches() {
        let one = Notifications::from_choices([(News, true), (Goals, false)]);
        let other = Notifications::from_choices([(Goals, false), (News, true)]);

        assert_eq!(one, other);
    }
}
