//! How the adapter writes what it keeps in Valkey and sends through it: the names of its channels,
//! and times as milliseconds since the Unix epoch, which JSON and Lua read exactly.

use time::OffsetDateTime;

/// The channel that tells every node which user has a new event: `<user id> <event id>`
/// (spec §7).
pub(crate) const USER_CHANNEL: &str = "barras:rt:user";

/// The channel of the instruments' ticks.
pub(crate) const TICKS_CHANNEL: &str = "barras:rt:ticks";

/// The channel of the changes of the trends' ranking.
pub(crate) const TRENDS_CHANNEL: &str = "barras:rt:trends";

/// `at` in whole milliseconds since the Unix epoch, rounded down, so that a time before the epoch
/// keeps its millisecond too.
pub(crate) fn ms_of(at: OffsetDateTime) -> i64 {
    // The type's seconds and milliseconds count from the epoch downwards, so the sum is exact;
    // its range of years fits an `i64` of milliseconds many times over.
    at.unix_timestamp() * 1000 + i64::from(at.millisecond())
}

/// The time `ms` milliseconds after the Unix epoch, in UTC; `None` past the range of the type.
pub(crate) fn time_of(ms: i64) -> Option<OffsetDateTime> {
    OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000).ok()
}

/// A digest in lower-case hex, two characters a byte: how a key names a digest, so that it never
/// holds a `:` nor the text the digest was made from.
pub(crate) fn hex_of(bytes: &[u8; 32]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use time::Duration;

    use super::*;

    #[test]
    fn a_time_is_kept_to_the_millisecond_on_either_side_of_the_epoch() {
        for nanos in [
            1_795_887_455_087_654_321_i128,
            0,
            -1,
            -500_000_000,
            -1_795_887_455_087_654_321,
        ] {
            let at = OffsetDateTime::from_unix_timestamp_nanos(nanos).unwrap();

            let kept = time_of(ms_of(at)).unwrap();

            assert!(
                kept <= at && at - kept < Duration::milliseconds(1),
                "{nanos}"
            );
            assert_eq!(
                i128::from(ms_of(at)),
                nanos.div_euclid(1_000_000),
                "{nanos}"
            );
        }
    }

    #[test]
    fn a_number_past_the_range_of_the_type_is_no_time() {
        assert_eq!(time_of(i64::MAX), None);
        assert_eq!(time_of(i64::MIN), None);
    }
}
