//! How an answer writes an instant: as the realtime gateway's envelope does, so that the app
//! reads one form. A field of this type documents itself with `value_type = String` and
//! `format = DateTime`.

use std::num::NonZeroU8;

use serde::{Serialize, Serializer};
use time::format_description::well_known::Iso8601;
use time::format_description::well_known::iso8601::{Config, EncodedConfig, TimePrecision};
use time::{OffsetDateTime, UtcOffset};

/// RFC 3339 as ISO 8601 writes it in UTC, `2026-11-28T17:00:00.123Z`: always three digits of
/// the second, cut rather than rounded, so that every time has one length.
const MILLISECONDS: EncodedConfig = Config::DEFAULT
    .set_time_precision(TimePrecision::Second {
        decimal_digits: NonZeroU8::new(3),
    })
    .encode();

/// An instant as an answer writes it: RFC 3339, in UTC, to the millisecond. An instant that
/// RFC 3339 cannot write, before the year 0 or after 9999, fails the answer's encoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Timestamp(OffsetDateTime);

impl From<OffsetDateTime> for Timestamp {
    fn from(at: OffsetDateTime) -> Self {
        Self(at)
    }
}

impl Serialize for Timestamp {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::Error;

        let written = self
            .0
            .checked_to_offset(UtcOffset::UTC)
            .ok_or_else(|| S::Error::custom("an instant without a UTC form"))?
            .format(&Iso8601::<MILLISECONDS>)
            .map_err(S::Error::custom)?;
        serializer.serialize_str(&written)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use time::macros::datetime;

    use super::*;

    #[test]
    fn an_instant_is_written_in_utc_with_three_digits_of_the_second_cut() {
        let at = datetime!(2026-11-28 12:00:00.123_987 -5);

        assert_eq!(
            serde_json::to_value(Timestamp::from(at)).unwrap(),
            json!("2026-11-28T17:00:00.123Z")
        );
    }

    #[test]
    fn a_whole_second_still_has_three_digits() {
        let at = datetime!(1970-01-01 00:00:00 UTC);

        assert_eq!(
            serde_json::to_value(Timestamp::from(at)).unwrap(),
            json!("1970-01-01T00:00:00.000Z")
        );
    }

    #[test]
    fn an_instant_rfc_3339_cannot_write_fails_the_encoding() {
        let at = datetime!(-0001-06-01 00:00:00 UTC);

        assert!(serde_json::to_value(Timestamp::from(at)).is_err());
    }
}
