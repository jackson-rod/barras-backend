//! `Income`: a person's monthly income, onboarding's step 4 (BAR-96 spec §3.5; BAR-19 plan S4).

use std::fmt;

use barras_kernel::Currency;
use rust_decimal::Decimal;
use thiserror::Error;

/// A person's monthly income: the net, and the gross when they give it. `Debug` hides both: an
/// amount a person states is personal data, which no log carries.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Income {
    currency: Currency,
    net: Decimal,
    gross: Option<Decimal>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum IncomeError {
    #[error("the net income is not above zero")]
    NetNotPositive,
    #[error("the gross income is below the net")]
    GrossBelowNet,
}

impl Income {
    pub fn new(
        currency: Currency,
        net: Decimal,
        gross: Option<Decimal>,
    ) -> Result<Self, IncomeError> {
        if net <= Decimal::ZERO {
            return Err(IncomeError::NetNotPositive);
        }
        if gross.is_some_and(|gross| gross < net) {
            return Err(IncomeError::GrossBelowNet);
        }
        Ok(Self {
            currency,
            net,
            gross,
        })
    }

    pub fn currency(self) -> Currency {
        self.currency
    }

    pub fn net(self) -> Decimal {
        self.net
    }

    pub fn gross(self) -> Option<Decimal> {
        self.gross
    }
}

impl fmt::Debug for Income {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let gross = if self.gross.is_some() {
            "Some(******)"
        } else {
            "None"
        };
        write!(
            f,
            "Income {{ currency: {:?}, net: ******, gross: {gross} }}",
            self.currency
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pesos(units: i64) -> Decimal {
        Decimal::new(units, 0)
    }

    #[test]
    fn a_net_not_above_zero_is_refused() {
        for net in [Decimal::ZERO, pesos(-1)] {
            assert_eq!(
                Income::new(Currency::COP, net, None),
                Err(IncomeError::NetNotPositive)
            );
        }
    }

    #[test]
    fn a_gross_below_the_net_is_refused() {
        let gross = Decimal::new(399_999_999, 2);
        assert_eq!(
            Income::new(Currency::COP, pesos(4_000_000), Some(gross)),
            Err(IncomeError::GrossBelowNet)
        );
    }

    #[test]
    fn a_gross_equal_to_the_net_passes() {
        let income = Income::new(Currency::USD, pesos(1_500), Some(pesos(1_500)));
        assert_eq!(
            income.map(|income| (income.currency(), income.net(), income.gross())),
            Ok((Currency::USD, pesos(1_500), Some(pesos(1_500))))
        );
    }

    #[test]
    fn the_gross_may_be_left_out() {
        let income = Income::new(Currency::COP, pesos(2_000_000), None);
        assert_eq!(income.map(Income::gross), Ok(None));
    }

    #[test]
    fn each_refusal_has_a_message() {
        for error in [IncomeError::NetNotPositive, IncomeError::GrossBelowNet] {
            assert!(!error.to_string().is_empty());
        }
    }

    #[test]
    fn debug_shows_the_currency_and_hides_the_net_and_the_gross() {
        let income = Income::new(
            Currency::COP,
            Decimal::new(456_789_123, 2),
            Some(Decimal::new(567_891_234, 2)),
        )
        .unwrap();

        let shown = format!("{income:?}");

        assert!(!shown.contains(|c: char| c.is_ascii_digit()), "{shown}");
        assert_eq!(
            shown,
            r#"Income { currency: Currency("COP"), net: ******, gross: Some(******) }"#
        );
    }

    #[test]
    fn debug_shows_a_gross_left_out_as_none() {
        let income = Income::new(Currency::USD, Decimal::new(987_654_321, 2), None).unwrap();

        let shown = format!("{income:?}");

        assert!(!shown.contains(|c: char| c.is_ascii_digit()), "{shown}");
        assert_eq!(
            shown,
            r#"Income { currency: Currency("USD"), net: ******, gross: None }"#
        );
    }
}
