//! `NothingKept`: why a run fails though its source answered (BAR-39 plan R2).

use std::collections::BTreeMap;
use std::fmt;

use crate::domain::errors::Cause;
use crate::domain::left_out::LeftOut;

/// How many of what a source answered were left out, by code. A source of which nothing is kept
/// changed its shape or stopped, and a success would hide it.
#[derive(Debug)]
pub(super) struct NothingKept(BTreeMap<&'static str, usize>);

impl NothingKept {
    pub(super) fn cause(reasons: impl IntoIterator<Item = LeftOut>) -> Cause {
        let mut counts = BTreeMap::new();
        for reason in reasons {
            *counts.entry(reason.code()).or_default() += 1;
        }
        Box::new(Self(counts))
    }
}

impl fmt::Display for NothingKept {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("nothing the source answered is kept")?;
        for (code, count) in &self.0 {
            write!(f, ", {code} {count}")?;
        }
        Ok(())
    }
}

impl std::error::Error for NothingKept {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_counts_what_was_left_out_by_code() {
        let reasons = [
            LeftOut::ValueMissing,
            LeftOut::PeriodNotAMonth,
            LeftOut::ValueMissing,
        ];
        assert_eq!(
            NothingKept::cause(reasons).to_string(),
            "nothing the source answered is kept, PERIOD_NOT_A_MONTH 1, VALUE_MISSING 2"
        );
        assert_eq!(
            NothingKept::cause([]).to_string(),
            "nothing the source answered is kept"
        );
    }
}
