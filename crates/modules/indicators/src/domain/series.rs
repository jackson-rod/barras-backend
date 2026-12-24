//! `Series`: the official figures Barras keeps, each a number a month (BAR-32 spec §3.13).

use barras_kernel::fixed_code::FixedCode;

/// An official figure of DANE. Its codes are those of `barras.indicator_series`, which a migration
/// writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Series {
    /// The change of the consumer prices over 12 months.
    Inflation,
    /// The national rate, not seasonally adjusted.
    Unemployment,
}

impl Series {
    /// What its values count, by code.
    pub fn unit(self) -> &'static str {
        match self {
            Self::Inflation | Self::Unemployment => "percent",
        }
    }
}

impl FixedCode for Series {
    const ALL: &'static [Self] = &[Self::Inflation, Self::Unemployment];

    fn code(self) -> &'static str {
        match self {
            Self::Inflation => "inflation",
            Self::Unemployment => "unemployment",
        }
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::fixed_code::assert_catalog;

    use super::*;

    #[test]
    fn its_codes_are_these_in_this_order_and_each_counts_percents() {
        assert_catalog::<Series>(&["inflation", "unemployment"], "gdp");
        for series in Series::ALL {
            assert_eq!(series.unit(), "percent");
        }
    }
}
