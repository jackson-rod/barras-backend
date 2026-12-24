//! `LeftOut`: why a TRM period, a currency, a month of a series or a bank's rate was not written,
//! while the rest of its run was (BAR-21 plan R4, R7; BAR-39 plan R2, R10).

/// Why a TRM period, a crossed currency, a month of a series or a bank's rate was left out. Its code is the log's alone, as
/// `MAIL_NOT_AN_ADDRESS` is: no route answers it and no run records it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeftOut {
    /// A TRM period that ends before it starts.
    PeriodReversed,
    /// A TRM period of more than `trm::MAX_DAYS` days.
    PeriodTooLong,
    /// A TRM period with a day more than `trm::MAX_DAYS_BACK` days before the run's day, or more
    /// than `trm::MAX_DAYS` after it; or a month of a series outside those asked for.
    PeriodOutOfRange,
    /// A value that is not a `CopPerUnit`: for a pair, a units per dollar of 0 or less, or a
    /// cross that rounds to 0 or reaches `10^14`. For a bank, a value that is not an `AnnualRate`.
    RateNotValid,
    /// A TRM period with a day that another period gives another value.
    DaysInConflict,
    /// A currency of `CROSSED` absent from the pairs' document.
    PairMissing,
    /// A published period that is no calendar month.
    PeriodNotAMonth,
    /// A month, or a bank's rate, its source publishes without a value.
    ValueMissing,
    /// A month whose value is not a `Percent`.
    ValueOutOfRange,
    /// A bank's rate of a cut outside the days asked for.
    CutOutOfRange,
}

impl LeftOut {
    pub fn code(self) -> &'static str {
        match self {
            Self::PeriodReversed => "PERIOD_REVERSED",
            Self::PeriodTooLong => "PERIOD_TOO_LONG",
            Self::PeriodOutOfRange => "PERIOD_OUT_OF_RANGE",
            Self::RateNotValid => "RATE_NOT_VALID",
            Self::DaysInConflict => "DAYS_IN_CONFLICT",
            Self::PairMissing => "PAIR_MISSING",
            Self::PeriodNotAMonth => "PERIOD_NOT_A_MONTH",
            Self::ValueMissing => "VALUE_MISSING",
            Self::ValueOutOfRange => "VALUE_OUT_OF_RANGE",
            Self::CutOutOfRange => "CUT_OUT_OF_RANGE",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_reason_has_its_code() {
        let codes = [
            LeftOut::PeriodReversed,
            LeftOut::PeriodTooLong,
            LeftOut::PeriodOutOfRange,
            LeftOut::RateNotValid,
            LeftOut::DaysInConflict,
            LeftOut::PairMissing,
            LeftOut::PeriodNotAMonth,
            LeftOut::ValueMissing,
            LeftOut::ValueOutOfRange,
            LeftOut::CutOutOfRange,
        ]
        .map(LeftOut::code);
        assert_eq!(
            codes,
            [
                "PERIOD_REVERSED",
                "PERIOD_TOO_LONG",
                "PERIOD_OUT_OF_RANGE",
                "RATE_NOT_VALID",
                "DAYS_IN_CONFLICT",
                "PAIR_MISSING",
                "PERIOD_NOT_A_MONTH",
                "VALUE_MISSING",
                "VALUE_OUT_OF_RANGE",
                "CUT_OUT_OF_RANGE",
            ]
        );
    }
}
