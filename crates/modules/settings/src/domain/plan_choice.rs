//! `PlanChoice`: the budget plan a person picks, onboarding's step 6, with the split it stands
//! for (BAR-96 spec §3.5; BAR-19 plan S4).

use thiserror::Error;

use super::budget_plan::{BudgetPlan, Split};

/// The shares an error concerns, so that the DTO keys each by its field.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Shares {
    pub spending: bool,
    pub saving: bool,
    pub investing: bool,
}

impl Shares {
    fn which<T>(shares: [T; 3], test: impl Fn(&T) -> bool) -> Self {
        let [spending, saving, investing] = shares.each_ref().map(test);
        Self {
            spending,
            saving,
            investing,
        }
    }

    fn any(self) -> bool {
        self.spending || self.saving || self.investing
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum PlanChoiceError {
    #[error("a fixed plan takes no shares")]
    SplitWithFixedPlan(Shares),
    #[error("a custom plan lacks a share")]
    ShareMissing(Shares),
    #[error("a share is not a multiple of 5 from 0 to 60")]
    NotAStep(Shares),
    #[error("the shares do not add up to 100")]
    NotWhole,
}

/// A plan a person picked, with its split: the person's for `custom`, and for a fixed plan the
/// plan's own as it stood when they saved it, so that the database holds the four together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlanChoice {
    plan: BudgetPlan,
    split: Split,
}

impl PlanChoice {
    /// Answers the first rule broken, in the order of `PlanChoiceError`.
    pub fn new(
        plan: BudgetPlan,
        spending: Option<u8>,
        saving: Option<u8>,
        investing: Option<u8>,
    ) -> Result<Self, PlanChoiceError> {
        let shares = [spending, saving, investing];
        let split = match plan.split() {
            Some(split) => {
                let sent = Shares::which(shares, Option::is_some);
                if sent.any() {
                    return Err(PlanChoiceError::SplitWithFixedPlan(sent));
                }
                split
            }
            None => custom_split(shares)?,
        };
        Ok(Self { plan, split })
    }

    /// Reads a stored choice with the split it was stored with, whatever the plan, held to the
    /// split rule alone: only a save is held to a fixed plan's split of today, so a later change
    /// of a plan's split does not rewrite what the person chose (BAR-96 spec §3.5).
    pub fn read(
        plan: BudgetPlan,
        spending: Option<u8>,
        saving: Option<u8>,
        investing: Option<u8>,
    ) -> Result<Self, PlanChoiceError> {
        let split = custom_split([spending, saving, investing])?;
        Ok(Self { plan, split })
    }

    pub fn plan(self) -> BudgetPlan {
        self.plan
    }

    pub fn split(self) -> Split {
        self.split
    }
}

fn custom_split(shares: [Option<u8>; 3]) -> Result<Split, PlanChoiceError> {
    let [Some(spending), Some(saving), Some(investing)] = shares else {
        return Err(PlanChoiceError::ShareMissing(Shares::which(
            shares,
            Option::is_none,
        )));
    };
    let off_the_steps = Shares::which([spending, saving, investing], |&share| {
        share > 60 || share % 5 != 0
    });
    if off_the_steps.any() {
        return Err(PlanChoiceError::NotAStep(off_the_steps));
    }
    // Each share is 60 at most by now, so their sum fits a u8.
    if spending + saving + investing != 100 {
        return Err(PlanChoiceError::NotWhole);
    }
    Ok(Split {
        spending,
        saving,
        investing,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAVING_AND_INVESTING: Shares = Shares {
        spending: false,
        saving: true,
        investing: true,
    };

    fn custom(spending: u8, saving: u8, investing: u8) -> Result<PlanChoice, PlanChoiceError> {
        PlanChoice::new(
            BudgetPlan::Custom,
            Some(spending),
            Some(saving),
            Some(investing),
        )
    }

    #[test]
    fn each_fixed_plan_alone_passes_and_stores_its_split() {
        for plan in [
            BudgetPlan::Balanced,
            BudgetPlan::Saver,
            BudgetPlan::Investor,
        ] {
            let choice = PlanChoice::new(plan, None, None, None).unwrap();
            assert_eq!((choice.plan(), Some(choice.split())), (plan, plan.split()));
        }
    }

    #[test]
    fn a_fixed_plan_with_shares_names_each_share_sent() {
        let choice = PlanChoice::new(BudgetPlan::Saver, None, Some(35), Some(10));
        assert_eq!(
            choice,
            Err(PlanChoiceError::SplitWithFixedPlan(SAVING_AND_INVESTING))
        );
    }

    /// Each share alone, in the order spending, saving, investing.
    const EACH_SHARE_ALONE: [Shares; 3] = [
        Shares {
            spending: true,
            saving: false,
            investing: false,
        },
        Shares {
            spending: false,
            saving: true,
            investing: false,
        },
        Shares {
            spending: false,
            saving: false,
            investing: true,
        },
    ];

    #[test]
    fn a_fixed_plan_with_one_share_names_that_share() {
        let sent = [
            (Some(10), None, None),
            (None, Some(10), None),
            (None, None, Some(10)),
        ];
        for ((spending, saving, investing), share) in sent.into_iter().zip(EACH_SHARE_ALONE) {
            let choice = PlanChoice::new(BudgetPlan::Balanced, spending, saving, investing);
            assert_eq!(choice, Err(PlanChoiceError::SplitWithFixedPlan(share)));
        }
    }

    #[test]
    fn a_custom_plan_names_each_share_it_lacks() {
        let choice = PlanChoice::new(BudgetPlan::Custom, Some(60), None, None);
        assert_eq!(
            choice,
            Err(PlanChoiceError::ShareMissing(SAVING_AND_INVESTING))
        );
    }

    #[test]
    fn a_share_off_the_steps_of_5_is_refused() {
        assert_eq!(
            custom(60, 28, 12),
            Err(PlanChoiceError::NotAStep(SAVING_AND_INVESTING))
        );
    }

    #[test]
    fn a_share_over_60_alone_is_refused_and_named() {
        // Each adds up to 100, so that only the steps refuse it.
        let splits = [(65, 20, 15), (15, 65, 20), (20, 15, 65)];
        for ((spending, saving, investing), share) in splits.into_iter().zip(EACH_SHARE_ALONE) {
            let choice = custom(spending, saving, investing);
            assert_eq!(choice, Err(PlanChoiceError::NotAStep(share)));
        }
    }

    #[test]
    fn shares_that_do_not_add_up_to_100_are_refused() {
        assert_eq!(custom(60, 20, 15), Err(PlanChoiceError::NotWhole));
        assert_eq!(custom(60, 60, 60), Err(PlanChoiceError::NotWhole));
    }

    #[test]
    fn a_custom_split_of_100_passes_and_is_stored() {
        let choice = custom(60, 25, 15).unwrap();
        let split = Split {
            spending: 60,
            saving: 25,
            investing: 15,
        };
        assert_eq!((choice.plan(), choice.split()), (BudgetPlan::Custom, split));
        assert!(custom(60, 40, 0).is_ok(), "0 is a step");
    }

    #[test]
    fn a_stored_fixed_plan_reads_with_the_split_it_was_stored_with_not_the_plan_s_of_today() {
        let choice = PlanChoice::read(BudgetPlan::Saver, Some(60), Some(25), Some(15)).unwrap();
        let stored = Split {
            spending: 60,
            saving: 25,
            investing: 15,
        };
        assert_eq!((choice.plan(), choice.split()), (BudgetPlan::Saver, stored));
    }

    #[test]
    fn a_stored_choice_with_a_plan_s_own_split_reads_as_its_save() {
        for plan in [
            BudgetPlan::Balanced,
            BudgetPlan::Saver,
            BudgetPlan::Investor,
        ] {
            let split = plan.split().unwrap();
            let shares = (
                Some(split.spending),
                Some(split.saving),
                Some(split.investing),
            );
            let read = PlanChoice::read(plan, shares.0, shares.1, shares.2);
            assert_eq!(read, PlanChoice::new(plan, None, None, None));
        }
        let custom = PlanChoice::read(BudgetPlan::Custom, Some(60), Some(40), Some(0));
        assert_eq!(
            custom,
            PlanChoice::new(BudgetPlan::Custom, Some(60), Some(40), Some(0))
        );
    }

    #[test]
    fn a_stored_choice_is_held_to_the_split_rule_whatever_its_plan() {
        let spending = Shares {
            spending: true,
            saving: false,
            investing: false,
        };
        assert_eq!(
            PlanChoice::read(BudgetPlan::Balanced, None, Some(50), Some(50)),
            Err(PlanChoiceError::ShareMissing(spending))
        );
        assert_eq!(
            PlanChoice::read(BudgetPlan::Saver, Some(65), Some(25), Some(10)),
            Err(PlanChoiceError::NotAStep(spending))
        );
        assert_eq!(
            PlanChoice::read(BudgetPlan::Investor, Some(55), Some(15), Some(35)),
            Err(PlanChoiceError::NotWhole)
        );
    }

    #[test]
    fn each_refusal_has_a_message() {
        let shares = Shares::default();
        for error in [
            PlanChoiceError::SplitWithFixedPlan(shares),
            PlanChoiceError::ShareMissing(shares),
            PlanChoiceError::NotAStep(shares),
            PlanChoiceError::NotWhole,
        ] {
            assert!(!error.to_string().is_empty());
        }
    }
}
