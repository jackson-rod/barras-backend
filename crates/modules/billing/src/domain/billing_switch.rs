//! `BillingSwitch`: whether billing has its configuration (BAR-54 plan R12).

use super::errors::BillingError;

/// Billing works whole or is off whole. Off, no use case hands out an id, asks RevenueCat or takes
/// a notice, whatever the stores could answer; the plans kept are still read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BillingSwitch {
    On,
    Off,
}

impl BillingSwitch {
    /// Refuses with `Unavailable` while billing is off.
    pub fn check(self) -> Result<(), BillingError> {
        match self {
            Self::On => Ok(()),
            Self::Off => Err(BillingError::Unavailable(
                "billing is off: it has no configuration".into(),
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;

    use super::*;

    #[test]
    fn off_is_unavailable_and_on_is_not() {
        assert!(BillingSwitch::On.check().is_ok());
        assert_eq!(
            BillingSwitch::Off.check().unwrap_err().code(),
            "BILLING_UNAVAILABLE"
        );
    }
}
