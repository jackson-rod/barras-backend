//! The limits on a person's goals and contributions (BAR-50 spec §3.2, §3.3, §3.7), each decided by
//! a pure function that the store calls inside its step (ADR-0039).

use crate::domain::errors::GoalsError;

pub use barras_kernel::claim::DELETED_LIMIT;

/// The most active goals a person has. So one page holds them all (ADR-0007).
pub const ACTIVE_GOAL_LIMIT: usize = 50;

/// The most goals a person ever makes, the achieved and the closed included: none is ever deleted.
pub const GOAL_TOTAL_LIMIT: usize = 1_000;

/// The most contributions a person keeps, since what a goal has is added up on every read.
pub const CONTRIBUTION_LIMIT: usize = 10_000;

/// The most places one goal's money is in, since every answer about the goal lists them all.
pub const PLACE_LIMIT: usize = 20;

/// How many goals a person has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GoalCounts {
    pub active: usize,
    pub all: usize,
}

/// How many contributions a person has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContributionCounts {
    pub kept: usize,
    /// Their records of every kind, capital's too, deleted so lately that their claims still guard
    /// their ids.
    pub deleted: usize,
}

/// Whether a person who has `active` goals may have one more.
pub fn may_be_active(active: usize) -> Result<(), GoalsError> {
    if active < ACTIVE_GOAL_LIMIT {
        Ok(())
    } else {
        Err(GoalsError::GoalLimitReached)
    }
}

/// Whether a person may make a goal.
pub fn may_open(goals: GoalCounts) -> Result<(), GoalsError> {
    if goals.all >= GOAL_TOTAL_LIMIT {
        return Err(GoalsError::GoalLimitReached);
    }
    may_be_active(goals.active)
}

/// Whether the money of a goal that was in `before` places may be in `after`.
pub fn may_be_in(before: usize, after: usize) -> Result<(), GoalsError> {
    if after <= PLACE_LIMIT.max(before) {
        Ok(())
    } else {
        Err(GoalsError::PlaceLimitReached)
    }
}

/// Whether a person may keep `more` contributions.
pub fn may_contribute(counts: ContributionCounts, more: usize) -> Result<(), GoalsError> {
    if counts.kept + more <= CONTRIBUTION_LIMIT && counts.deleted < DELETED_LIMIT {
        Ok(())
    } else {
        Err(GoalsError::ContributionLimitReached)
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;

    use super::*;

    #[test]
    fn a_person_has_50_active_goals_and_1000_in_all() {
        for (active, all, opens) in [(49, 999, true), (50, 50, false), (0, 1_000, false)] {
            let answer = may_open(GoalCounts { active, all });
            let code = answer.err().map(|error| error.code());
            assert_eq!(code, (!opens).then_some("GOAL_LIMIT_REACHED"));
        }
    }

    #[test]
    fn a_person_keeps_10000_contributions_and_a_move_is_two() {
        for (kept, deleted, more, records) in [
            (9_999, 99_999, 1, true),
            (9_999, 0, 2, false),
            (9_998, 0, 2, true),
            (10_000, 0, 1, false),
            (0, 100_000, 1, false),
        ] {
            let answer = may_contribute(ContributionCounts { kept, deleted }, more);
            let code = answer.err().map(|error| error.code());
            assert_eq!(code, (!records).then_some("CONTRIBUTION_LIMIT_REACHED"));
        }
    }
}
