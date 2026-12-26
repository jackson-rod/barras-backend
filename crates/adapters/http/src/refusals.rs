//! `Refusals`, the reader of a body's fields that the DTOs of every module share (BAR-23 plan
//! S7): a body checked by hand, because its rules cross fields, names every rule it breaks in one
//! `VALIDATION_FAILED`, with the same messages whichever module reads it. A reader that builds a
//! module's own type, as settings' `picks`, stays in that module.

use barras_kernel::claim::ClaimId;
use barras_kernel::currencies;
use barras_kernel::fixed_code::{self, FixedCode};
use barras_kernel::{Currency, Money};
use rust_decimal::Decimal;
use time::format_description::well_known::{Iso8601, Rfc3339};
use time::{Date, OffsetDateTime};

use crate::error::{ApiError, FieldErrors};
use crate::extract::{IS_NOT_ACCEPTED, IS_NOT_VALID, IS_REQUIRED};

/// The rules a body broke, each at the key of its field, `net`, or of an item, `cryptos[1]`.
/// Every reader that answers `None` refuses its key, so a value missing at the end comes with a
/// refusal. A message never quotes what was sent.
#[derive(Default)]
pub(crate) struct Refusals(FieldErrors);

impl Refusals {
    pub(crate) fn refuse(&mut self, key: impl Into<String>, message: &str) {
        self.0
            .entry(key.into())
            .or_default()
            .push(message.to_owned());
    }

    /// What `outcome` holds, or `None` with `key` refused with `message`.
    pub(crate) fn read<T, E>(
        &mut self,
        key: &str,
        outcome: Result<T, E>,
        message: &str,
    ) -> Option<T> {
        let value = outcome.ok();
        if value.is_none() {
            self.refuse(key, message);
        }
        value
    }

    /// The field, or `None` with `key` refused as missing.
    pub(crate) fn require<T>(&mut self, key: &str, value: Option<T>) -> Option<T> {
        self.read(key, value.ok_or(()), IS_REQUIRED)
    }

    /// A field that may be left out: `Some(None)` when it was, `None` when `read` refused it.
    pub(crate) fn optional<V, T>(
        &mut self,
        value: Option<V>,
        read: impl FnOnce(&mut Self, &V) -> Option<T>,
    ) -> Option<Option<T>> {
        match value {
            None => Some(None),
            Some(value) => read(self, &value).map(Some),
        }
    }

    /// A code a person may pick now from `T`'s catalog: one outside it, or retired, is not
    /// accepted.
    pub(crate) fn code<T: FixedCode>(&mut self, key: &str, code: &str) -> Option<T> {
        self.read(key, fixed_code::choose(code), IS_NOT_ACCEPTED)
    }

    /// A currency of Barras's list. One the list lacks is not accepted here, never left to the
    /// database, which would refuse it as an outage.
    pub(crate) fn currency(&mut self, key: &str, code: &str) -> Option<Currency> {
        self.read(key, currencies::listed(code), IS_NOT_ACCEPTED)
    }

    /// An amount in the wire form of money, above zero.
    pub(crate) fn amount(&mut self, key: &str, amount: &str) -> Option<Decimal> {
        let positive = Money::parse_amount(amount)
            .ok()
            .filter(|amount| *amount > Decimal::ZERO);
        self.read(key, positive.ok_or(()), IS_NOT_VALID)
    }

    /// Each code of a list from `T`'s catalog, each refused at its item; `None` once any is. A
    /// list longer than the catalog, retired codes included, repeats a code or holds one outside
    /// it, so it is refused at `key` before any item is read: one key, never one per item, which
    /// a body of 1 MiB would turn into an answer of megabytes.
    pub(crate) fn items<T: FixedCode>(&mut self, key: &str, codes: &[String]) -> Option<Vec<T>> {
        if codes.len() > T::ALL.len() {
            self.refuse(key, IS_NOT_VALID);
            return None;
        }
        let items: Vec<Option<T>> = codes
            .iter()
            .enumerate()
            .map(|(index, code)| self.code(&format!("{key}[{index}]"), code))
            .collect();
        items.into_iter().collect()
    }

    /// `value` when no rule was broken; otherwise `VALIDATION_FAILED` with every key refused.
    pub(crate) fn finish<T>(self, value: Option<T>) -> Result<T, ApiError> {
        match value {
            Some(value) if self.0.is_empty() => Ok(value),
            _ => Err(self.into_error()),
        }
    }

    pub(crate) fn into_error(self) -> ApiError {
        ApiError::validation(self.0)
    }
}

/// A field that must be there, read by `read`.
pub(crate) fn required<T>(
    refusals: &mut Refusals,
    key: &str,
    sent: Option<&str>,
    read: impl FnOnce(&mut Refusals, &str, &str) -> Option<T>,
) -> Option<T> {
    let text = refusals.require(key, sent)?;
    read(refusals, key, text)
}

/// The id the app gives a record it makes, a UUID version 7 in the canonical form (ADR-0056). How
/// old it may be is the module's rule, which spares one claimed already.
pub(crate) fn record_id(refusals: &mut Refusals, key: &str, text: &str) -> Option<ClaimId> {
    let id = ClaimId::parse(text).ok();
    let id = id.filter(|id| id.made_at().is_some());
    refusals.read(key, id.ok_or(()), IS_NOT_VALID)
}

/// An instant in RFC 3339, with its offset.
pub(crate) fn instant(refusals: &mut Refusals, key: &str, text: &str) -> Option<OffsetDateTime> {
    refusals.read(key, OffsetDateTime::parse(text, &Rfc3339), IS_NOT_VALID)
}

/// A day of the calendar, as `2026-12-25` and in no other form of ISO 8601.
pub(crate) fn date(refusals: &mut Refusals, key: &str, text: &str) -> Option<Date> {
    let date = Date::parse(text, &Iso8601::DATE).ok();
    let date = date.filter(|date| date.to_string() == text);
    refusals.read(key, date.ok_or(()), IS_NOT_VALID)
}

/// Each key refused, with its messages, in the order of the keys: what a module's tests of its
/// own readers assert, without the field leaving this file.
#[cfg(test)]
pub(crate) fn keys(refusals: &Refusals) -> Vec<(&str, &[String])> {
    refusals
        .0
        .iter()
        .map(|(key, messages)| (key.as_str(), messages.as_slice()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_without_a_refusal_is_never_lost() {
        let refusals = Refusals::default();

        assert!(refusals.finish(None::<()>).is_err());
    }

    #[test]
    fn a_refusal_fails_a_value_that_was_read() {
        let mut refusals = Refusals::default();
        refusals.refuse("net", IS_NOT_VALID);

        assert!(refusals.finish(Some(())).is_err());
    }

    #[test]
    fn a_date_is_read_in_the_form_it_is_written_in_and_in_no_other() {
        let mut refusals = Refusals::default();
        let read = date(&mut refusals, "good", "2028-02-29").unwrap();
        assert_eq!(read.to_string(), "2028-02-29");
        for text in [
            "2027-02-29",
            "20280229",
            "2028-060",
            "2028-W09-2",
            "+002028-02-29",
            "",
        ] {
            assert_eq!(date(&mut refusals, "bad", text), None, "{text}");
        }
        assert_eq!(keys(&refusals).len(), 1);
    }

    /// A catalog with a retired code, which no catalog of Barras has yet.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Fruit {
        Apple,
        Pear,
    }

    impl FixedCode for Fruit {
        const ALL: &'static [Self] = &[Self::Apple, Self::Pear];

        fn code(self) -> &'static str {
            match self {
                Self::Apple => "apple",
                Self::Pear => "pear",
            }
        }

        fn retired(self) -> bool {
            self == Self::Pear
        }
    }

    #[test]
    fn a_retired_code_is_not_accepted_as_one_outside_the_catalog_is() {
        let mut refusals = Refusals::default();

        assert_eq!(refusals.code::<Fruit>("apple", "apple"), Some(Fruit::Apple));
        assert_eq!(refusals.code::<Fruit>("pear", "pear"), None);
        assert_eq!(refusals.code::<Fruit>("plum", "plum"), None);
        assert_eq!(
            keys(&refusals),
            [
                ("pear", [IS_NOT_ACCEPTED.to_owned()].as_slice()),
                ("plum", [IS_NOT_ACCEPTED.to_owned()].as_slice()),
            ]
        );
    }

    #[test]
    fn a_list_longer_than_its_catalog_is_refused_at_its_key_before_its_items() {
        let mut refusals = Refusals::default();

        let read = refusals.items::<Fruit>("fruits", &["", "", ""].map(str::to_owned));

        assert_eq!(read, None);
        assert_eq!(
            keys(&refusals),
            [("fruits", [IS_NOT_VALID.to_owned()].as_slice())]
        );
    }

    // `Fruit` offers one code of two, so a list of two reads its items only when the bound
    // counts the retired code too.
    #[test]
    fn a_list_as_long_as_its_catalog_with_its_retired_codes_reads_each_item() {
        let mut refusals = Refusals::default();

        let read = refusals.items::<Fruit>("fruits", &["apple", "pear"].map(str::to_owned));

        assert_eq!(read, None);
        assert_eq!(
            keys(&refusals),
            [("fruits[1]", [IS_NOT_ACCEPTED.to_owned()].as_slice())]
        );
    }
}
