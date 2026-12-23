//! `ExchangeRate`: what a currency is worth in pesos on a day, as capital reads it through its port
//! (BAR-22 spec §3.6; BAR-26 plan S6).

use barras_kernel::Currency;
use rust_decimal::Decimal;
use thiserror::Error;
use time::Date;

/// The decimals a rate has at most.
const DECIMALS: u32 = 6;

/// The millionths in a peso.
const MILLIONTHS: u128 = 1_000_000;

/// The first whole number of pesos a rate does not reach.
const LIMIT: u128 = 100_000_000_000_000;

/// The pesos one unit of a currency is worth, in millionths: over 0 and under 10^14 pesos, the
/// bounds the conversion is exact in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PesosPerUnit(u128);

/// A number that is not a rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("a rate is over 0 and under 10^14, with at most 6 decimals")]
pub struct PesosPerUnitError;

impl PesosPerUnit {
    /// What a peso is worth.
    pub const ONE: Self = Self(MILLIONTHS);

    pub fn new(pesos: Decimal) -> Result<Self, PesosPerUnitError> {
        let pesos = pesos.normalize();
        let missing = DECIMALS
            .checked_sub(pesos.scale())
            .ok_or(PesosPerUnitError)?;
        u128::try_from(pesos.mantissa())
            .ok()
            .and_then(|digits| digits.checked_mul(10_u128.pow(missing)))
            .filter(|millionths| (1..LIMIT * MILLIONTHS).contains(millionths))
            .map(Self)
            .ok_or(PesosPerUnitError)
    }

    pub(super) fn millionths(self) -> u128 {
        self.0
    }
}

/// Whom a rate or a market price is owed to, as the screen that shows a figure made of it must say
/// (ADR-0012).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Attribution {
    /// The source, named as it asks to be.
    pub source: &'static str,
    /// The sentence to show beside the figures.
    pub text: &'static str,
    /// The page the attribution links to.
    pub link: &'static str,
}

impl Attribution {
    /// Each of `owed` once, in the order they first come.
    pub(crate) fn each_once<'a>(owed: impl IntoIterator<Item = &'a Self>) -> Vec<Self> {
        let mut once = Vec::new();
        for attribution in owed {
            if !once.contains(attribution) {
                once.push(*attribution);
            }
        }
        once
    }
}

/// A currency's rate in force on a Bogotá day, with every source behind it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExchangeRate {
    pub day: Date,
    pub currency: Currency,
    pub pesos: PesosPerUnit,
    pub attributions: Vec<Attribution>,
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A rate known to be valid.
    pub(crate) fn pesos(text: &str) -> PesosPerUnit {
        PesosPerUnit::new(Decimal::from_str_exact(text).unwrap()).unwrap()
    }

    #[test]
    fn a_source_is_credited_once_where_it_first_comes() {
        const FIRST: Attribution = Attribution {
            source: "first",
            text: "The first",
            link: "https://first.example",
        };
        const SECOND: Attribution = Attribution {
            source: "second",
            ..FIRST
        };
        let owed = [FIRST, FIRST, SECOND, SECOND, FIRST];
        assert_eq!(Attribution::each_once(&owed), [FIRST, SECOND]);
        assert_eq!(Attribution::each_once(&[]), []);
    }

    #[test]
    fn a_rate_is_kept_in_millionths() {
        assert_eq!(pesos("3459.43").millionths(), 3_459_430_000);
        assert_eq!(pesos("0.000001").millionths(), 1);
        assert_eq!(pesos("1.5000000").millionths(), 1_500_000);
        assert_eq!(
            pesos("99999999999999.999999").millionths(),
            99_999_999_999_999_999_999
        );
        assert_eq!(pesos("1"), PesosPerUnit::ONE);
    }

    #[test]
    fn a_number_past_a_bound_is_no_rate() {
        for text in [
            "0",
            "-0.000001",
            "0.0000001",
            "100000000000000",
            "79228162514264337593543950335",
        ] {
            let number = Decimal::from_str_exact(text).unwrap();
            assert_eq!(PesosPerUnit::new(number), Err(PesosPerUnitError), "{text}");
        }
    }
}
