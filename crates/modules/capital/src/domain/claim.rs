//! The claim of an id, the kernel's, with capital's error: how a record is made once under the id
//! the app gives it (BAR-43 spec §3.16; ADR-0056).

use barras_kernel::claim;

use crate::domain::errors::CapitalError;

pub use barras_kernel::claim::{ClaimError, ClaimId, Content, Made, RecordKind};

/// One try at making a record of capital's under the id the app gave it.
pub type Attempt<I, T> = claim::Attempt<I, T, CapitalError>;

impl From<ClaimError> for CapitalError {
    fn from(error: ClaimError) -> Self {
        match error {
            ClaimError::IdNotValid => Self::RecordIdNotValid,
            ClaimError::Taken => Self::RecordIdTaken,
            ClaimError::Deleted => Self::RecordDeleted,
        }
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;

    use super::*;

    #[test]
    fn each_refusal_of_an_id_has_its_code_and_the_kernel_s_sentence() {
        for (refusal, code) in [
            (ClaimError::IdNotValid, "VALIDATION_FAILED"),
            (ClaimError::Taken, "RECORD_ID_TAKEN"),
            (ClaimError::Deleted, "RECORD_DELETED"),
        ] {
            let error = CapitalError::from(refusal);
            assert_eq!(error.code(), code);
            assert_eq!(error.to_string(), refusal.to_string());
        }
    }
}
