//! `Goal`: what a person wants from Barras, onboarding's step 7 (BAR-96 spec §3.6).

use barras_kernel::fixed_code::FixedCode;

/// What a person wants from Barras.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Goal {
    ControlSpending,
    SaveForGoal,
    GrowMoney,
    GetOutOfDebt,
}

impl FixedCode for Goal {
    const ALL: &'static [Self] = &[
        Self::ControlSpending,
        Self::SaveForGoal,
        Self::GrowMoney,
        Self::GetOutOfDebt,
    ];

    fn code(self) -> &'static str {
        match self {
            Self::ControlSpending => "control_spending",
            Self::SaveForGoal => "save_for_goal",
            Self::GrowMoney => "grow_money",
            Self::GetOutOfDebt => "get_out_of_debt",
        }
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::fixed_code::assert_catalog;

    use super::*;

    #[test]
    fn its_codes_are_these_in_this_order() {
        assert_catalog::<Goal>(
            &[
                "control_spending",
                "save_for_goal",
                "grow_money",
                "get_out_of_debt",
            ],
            "retire_early",
        );
    }
}
