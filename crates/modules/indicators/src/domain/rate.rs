//! A currency's rate: the pesos one unit of it is worth on a Bogotá day, and where it came from
//! (BAR-22 spec §3.6; BAR-21 plan S2, R10).

use barras_kernel::Currency;
use rust_decimal::Decimal;
use thiserror::Error;
use time::Date;

/// The currencies Barras keeps a rate of. COP is worth 1 and has none. Indicators' own list
/// until BAR-23 moves the currencies to the kernel, when it derives from theirs (R10).
pub const RATED: &[Currency] = &[Currency::USD, Currency::EUR, Currency::VES];

/// The rated currencies crossed through the TRM: every one but USD, which is the TRM (R5).
pub const CROSSED: &[Currency] = &[Currency::EUR, Currency::VES];

/// The first value `numeric(20,6)` cannot hold: `10^14`.
const LIMIT: i64 = 100_000_000_000_000;

/// The pesos one unit of a currency is worth: over 0, with at most 6 decimals and under `10^14`,
/// so that it fits `barras.fx_rates.cop_per_unit`, a `numeric(20,6)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CopPerUnit(Decimal);

/// Why a value is not a `CopPerUnit`. It names the rule broken, never the value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum CopPerUnitError {
    #[error("the rate is not above zero")]
    NotPositive,
    #[error("the rate has more than 6 decimals")]
    TooManyDecimals,
    #[error("the rate is not under 10^14")]
    TooLarge,
}

impl CopPerUnit {
    /// The decimals a rate keeps.
    pub const DECIMALS: u32 = 6;

    pub fn new(value: Decimal) -> Result<Self, CopPerUnitError> {
        // Trailing zeros carry no precision: a source that writes 1.5000000 gives one decimal.
        let value = value.normalize();
        if value <= Decimal::ZERO {
            return Err(CopPerUnitError::NotPositive);
        }
        if value.scale() > Self::DECIMALS {
            return Err(CopPerUnitError::TooManyDecimals);
        }
        if value >= Decimal::from(LIMIT) {
            return Err(CopPerUnitError::TooLarge);
        }
        Ok(Self(value))
    }

    pub fn value(self) -> Decimal {
        self.0
    }
}

/// Where a rate came from, by the source's stable code, as `barras.fx_rates.source` keeps it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RateSource {
    /// The TRM, from datos.gov.co.
    DatosGovCo,
    /// The units per dollar crossed through the TRM, from open.er-api.com.
    OpenErApi,
}

/// A code that names no `RateSource`. It never quotes the code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("the code names no rate source")]
pub struct UnknownRateSource;

impl RateSource {
    pub const ALL: [Self; 2] = [Self::DatosGovCo, Self::OpenErApi];

    pub fn code(self) -> &'static str {
        match self {
            Self::DatosGovCo => "datos_gov_co",
            Self::OpenErApi => "open_er_api",
        }
    }

    /// Reads a source back from its code, as a stored row is read.
    pub fn from_code(code: &str) -> Result<Self, UnknownRateSource> {
        Self::ALL
            .into_iter()
            .find(|source| source.code() == code)
            .ok_or(UnknownRateSource)
    }
}

/// A currency's rate on a Bogotá day, from its source: a row of `barras.fx_rates`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rate {
    pub currency: Currency,
    pub valid_on: Date,
    pub cop_per_unit: CopPerUnit,
    pub source: RateSource,
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A decimal written as the sources write it.
    pub(crate) fn decimal(text: &str) -> Decimal {
        Decimal::from_str_exact(text).unwrap()
    }

    /// A rate known to be valid.
    pub(crate) fn rate(text: &str) -> CopPerUnit {
        CopPerUnit::new(decimal(text)).unwrap()
    }

    #[test]
    fn the_smallest_and_the_largest_rate_pass() {
        for text in ["0.000001", "99999999999999.999999", "3459.43"] {
            assert_eq!(rate(text).value(), decimal(text));
        }
    }

    #[test]
    fn trailing_zeros_count_as_no_decimals() {
        assert_eq!(rate("1.5000000").value(), decimal("1.5"));
        assert_eq!(rate("3459.430000000").value().scale(), 2);
    }

    #[test]
    fn zero_and_a_negative_are_refused() {
        for text in ["0", "0.000000", "-0.000001", "-3459.43"] {
            assert_eq!(
                CopPerUnit::new(decimal(text)),
                Err(CopPerUnitError::NotPositive),
                "{text}"
            );
        }
    }

    #[test]
    fn seven_decimals_are_refused() {
        for text in ["0.0000001", "3706.3865351"] {
            assert_eq!(
                CopPerUnit::new(decimal(text)),
                Err(CopPerUnitError::TooManyDecimals),
                "{text}"
            );
        }
    }

    #[test]
    fn ten_to_the_fourteenth_and_above_are_refused() {
        for text in ["100000000000000", "100000000000000.000001"] {
            assert_eq!(
                CopPerUnit::new(decimal(text)),
                Err(CopPerUnitError::TooLarge),
                "{text}"
            );
        }
    }

    #[test]
    fn each_source_reads_back_from_its_code() {
        let codes = RateSource::ALL.map(RateSource::code);
        assert_eq!(codes, ["datos_gov_co", "open_er_api"]);
        for source in RateSource::ALL {
            assert_eq!(RateSource::from_code(source.code()), Ok(source));
        }
    }

    #[test]
    fn another_code_is_refused() {
        for code in ["", "bcv", "DATOS_GOV_CO", "open_er_api ", "datos.gov.co"] {
            assert_eq!(
                RateSource::from_code(code),
                Err(UnknownRateSource),
                "{code}"
            );
        }
    }

    #[test]
    fn the_crossed_currencies_are_the_rated_ones_but_usd() {
        assert_eq!(RATED, [Currency::USD, Currency::EUR, Currency::VES]);
        let crossed: Vec<Currency> = RATED
            .iter()
            .copied()
            .filter(|currency| *currency != Currency::USD)
            .collect();
        assert_eq!(crossed, CROSSED);
    }
}
