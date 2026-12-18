//! `BudgetPlan`: the plan that splits a person's income, onboarding's step 6 (BAR-96 spec
//! §3.5, §3.6).

use barras_kernel::fixed_code::FixedCode;

/// A plan that splits a person's income. The three fixed plans carry their split; `Custom`
/// takes the person's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BudgetPlan {
    Balanced,
    Saver,
    Investor,
    Custom,
}

/// A split of the income in whole percentages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Split {
    pub spending: u8,
    pub saving: u8,
    pub investing: u8,
}

impl BudgetPlan {
    /// The split of a fixed plan; `Custom` has none of its own.
    pub fn split(self) -> Option<Split> {
        let (spending, saving, investing) = match self {
            Self::Balanced => (60, 25, 15),
            Self::Saver => (55, 35, 10),
            Self::Investor => (55, 15, 30),
            Self::Custom => return None,
        };
        Some(Split {
            spending,
            saving,
            investing,
        })
    }
}

impl FixedCode for BudgetPlan {
    const ALL: &'static [Self] = &[Self::Balanced, Self::Saver, Self::Investor, Self::Custom];

    fn code(self) -> &'static str {
        match self {
            Self::Balanced => "balanced",
            Self::Saver => "saver",
            Self::Investor => "investor",
            Self::Custom => "custom",
        }
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::fixed_code::assert_catalog;

    use super::*;

    #[test]
    fn its_codes_are_these_in_this_order() {
        assert_catalog::<BudgetPlan>(&["balanced", "saver", "investor", "custom"], "aggressive");
    }

    #[test]
    fn each_fixed_plan_has_its_split_and_custom_has_none() {
        let splits: Vec<_> = BudgetPlan::ALL
            .iter()
            .map(|plan| {
                plan.split()
                    .map(|split| (split.spending, split.saving, split.investing))
            })
            .collect();
        assert_eq!(
            splits,
            [
                Some((60, 25, 15)),
                Some((55, 35, 10)),
                Some((55, 15, 30)),
                None
            ]
        );
    }
}
