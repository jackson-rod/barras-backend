//! `Picks` and `Goals`: the lists a person picks codes into (BAR-96 spec §3.5; BAR-19 plan S4).

use thiserror::Error;

use super::goal::Goal;

/// Codes a person picked, in the order picked, none twice. An empty list is an answer: the
/// person picked none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picks<T>(Vec<T>);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum PicksError {
    /// The later of the two, so that the error names a position, never a value.
    #[error("a pick repeats an earlier one")]
    Repeated { index: usize },
}

impl<T: PartialEq> Picks<T> {
    pub fn new(picks: Vec<T>) -> Result<Self, PicksError> {
        // Quadratic, but a list without repeats is no longer than its catalog.
        let repeated = picks
            .iter()
            .enumerate()
            .position(|(index, pick)| picks[..index].contains(pick));
        match repeated {
            Some(index) => Err(PicksError::Repeated { index }),
            None => Ok(Self(picks)),
        }
    }
}

impl<T> Picks<T> {
    pub fn as_slice(&self) -> &[T] {
        &self.0
    }
}

/// The goals a person picks at step 7: one to four, none twice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Goals(Picks<Goal>);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum GoalsError {
    #[error("the goals are not one to four")]
    Count,
    #[error("a goal repeats an earlier one")]
    Repeated { index: usize },
}

impl Goals {
    /// The most goals a person picks.
    pub const MAX: usize = 4;

    pub fn new(goals: Vec<Goal>) -> Result<Self, GoalsError> {
        // The count first: five goals of four are a repeat too, and the app shows the count.
        if !(1..=Self::MAX).contains(&goals.len()) {
            return Err(GoalsError::Count);
        }
        Picks::new(goals)
            .map(Self)
            .map_err(|PicksError::Repeated { index }| GoalsError::Repeated { index })
    }

    pub fn as_slice(&self) -> &[Goal] {
        self.0.as_slice()
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::fixed_code::FixedCode;

    use super::*;
    use crate::domain::crypto::Crypto;

    #[test]
    fn a_repeat_names_the_later_index() {
        let picks = Picks::new(vec![Crypto::Btc, Crypto::Eth, Crypto::Eth, Crypto::Btc]);
        assert_eq!(picks, Err(PicksError::Repeated { index: 2 }));
    }

    #[test]
    fn picks_without_repeats_keep_their_order() {
        let picks = Picks::new(vec![Crypto::Sol, Crypto::Btc]);
        assert_eq!(
            picks.as_ref().map(Picks::as_slice),
            Ok(&[Crypto::Sol, Crypto::Btc][..])
        );
    }

    #[test]
    fn no_pick_at_all_is_an_answer() {
        assert_eq!(
            Picks::<Crypto>::new(Vec::new()).map(|picks| picks.as_slice().len()),
            Ok(0)
        );
    }

    #[test]
    fn goals_are_one_to_four() {
        let all = Goal::ALL.to_vec();
        assert_eq!(Goals::new(Vec::new()), Err(GoalsError::Count));
        assert_eq!(
            Goals::new(vec![Goal::GrowMoney]).map(|goals| goals.as_slice().to_vec()),
            Ok(vec![Goal::GrowMoney])
        );
        assert_eq!(
            Goals::new(all.clone()).map(|goals| goals.as_slice().to_vec()),
            Ok(all)
        );
    }

    #[test]
    fn five_goals_are_too_many_before_they_are_a_repeat() {
        let five = vec![
            Goal::ControlSpending,
            Goal::SaveForGoal,
            Goal::GrowMoney,
            Goal::GetOutOfDebt,
            Goal::GrowMoney,
        ];
        assert_eq!(Goals::new(five), Err(GoalsError::Count));
    }

    #[test]
    fn a_repeated_goal_names_the_later_index() {
        let goals = Goals::new(vec![Goal::GrowMoney, Goal::GrowMoney]);
        assert_eq!(goals, Err(GoalsError::Repeated { index: 1 }));
    }

    #[test]
    fn each_refusal_has_a_message() {
        let errors = [
            PicksError::Repeated { index: 1 }.to_string(),
            GoalsError::Count.to_string(),
            GoalsError::Repeated { index: 1 }.to_string(),
        ];
        assert!(errors.iter().all(|message| !message.is_empty()));
    }
}
