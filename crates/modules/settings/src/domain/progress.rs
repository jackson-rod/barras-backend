//! `Progress`: how far a person has come through onboarding, and the pure functions that move
//! it, which the Postgres adapter calls inside its transaction and the fakes call too (BAR-96
//! spec §3.5; BAR-19 plan S5).

use thiserror::Error;
use time::OffsetDateTime;

use super::errors::SettingsError;
use super::step::Step;

/// The highest step a person has saved, 0 before any, and when they finished onboarding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    last_step: u8,
    completed_at: Option<OffsetDateTime>,
}

/// Why a stored progress cannot be read: a row that breaks these reads as unreadable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ProgressError {
    #[error("the last step is not from 0 to 7")]
    StepOutOfRange,
    #[error("onboarding is completed before its first step")]
    CompletedBeforeTheName,
}

impl Progress {
    pub const fn not_started() -> Self {
        Self {
            last_step: 0,
            completed_at: None,
        }
    }

    pub fn new(last_step: u8, completed_at: Option<OffsetDateTime>) -> Result<Self, ProgressError> {
        if last_step > Step::Goals.number() {
            return Err(ProgressError::StepOutOfRange);
        }
        if last_step == 0 && completed_at.is_some() {
            return Err(ProgressError::CompletedBeforeTheName);
        }
        Ok(Self {
            last_step,
            completed_at,
        })
    }

    pub fn last_step(self) -> u8 {
        self.last_step
    }

    pub fn completed_at(self) -> Option<OffsetDateTime> {
        self.completed_at
    }
}

/// The last step once `step` is saved: the higher of the two, so that a person who goes back
/// to change an answer keeps their place. Every step waits for the name, step 1.
pub fn advance(last_step: u8, step: Step) -> Result<u8, SettingsError> {
    if last_step == 0 && step != Step::Name {
        return Err(SettingsError::NameRequired);
    }
    Ok(last_step.max(step.number()))
}

/// The progress once onboarding is finished, at any step after the name, since every step
/// after it may be skipped. A second finish keeps the first time.
pub fn complete(progress: Progress, now: OffsetDateTime) -> Result<Progress, SettingsError> {
    if progress.last_step == 0 {
        return Err(SettingsError::NameRequired);
    }
    Ok(Progress {
        completed_at: progress.completed_at.or(Some(now)),
        ..progress
    })
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;
    use time::Duration;

    use super::*;

    fn at(seconds: i64) -> OffsetDateTime {
        OffsetDateTime::UNIX_EPOCH + Duration::seconds(seconds)
    }

    #[test]
    fn every_step_after_the_name_before_step_1_needs_the_name() {
        for step in &Step::ALL[1..] {
            let code = advance(0, *step).map_err(|error| error.code());
            assert_eq!(code, Err("ONBOARDING_NAME_REQUIRED"), "{step:?}");
        }
    }

    #[test]
    fn the_name_is_step_1() {
        assert_eq!(advance(0, Step::Name).ok(), Some(1));
    }

    #[test]
    fn a_lower_step_keeps_the_higher_one() {
        assert_eq!(advance(5, Step::Income).ok(), Some(5));
        assert_eq!(advance(5, Step::Name).ok(), Some(5));
        assert_eq!(advance(2, Step::Goals).ok(), Some(7));
    }

    #[test]
    fn the_progress_never_moves_back() {
        for last_step in 1..=7 {
            for step in Step::ALL {
                let next = advance(last_step, step).ok();
                assert_eq!(
                    next,
                    Some(last_step.max(step.number())),
                    "{last_step} {step:?}"
                );
            }
        }
    }

    #[test]
    fn completing_before_the_name_is_refused() {
        let code = complete(Progress::not_started(), at(0)).map_err(|error| error.code());
        assert_eq!(code, Err("ONBOARDING_NAME_REQUIRED"));
    }

    #[test]
    fn a_second_completion_keeps_the_first_time() {
        let started = Progress::new(3, None).unwrap();
        let completed = complete(started, at(10)).unwrap();
        assert_eq!(completed, Progress::new(3, Some(at(10))).unwrap());
        let again = complete(completed, at(20)).unwrap();
        assert_eq!(again.completed_at(), Some(at(10)));
    }

    #[test]
    fn a_progress_reads_back_as_it_was_built() {
        let progress = Progress::new(7, Some(at(5))).unwrap();
        assert_eq!(
            (progress.last_step(), progress.completed_at()),
            (7, Some(at(5)))
        );
        assert_eq!(Progress::new(0, None), Ok(Progress::not_started()));
    }

    #[test]
    fn a_progress_that_breaks_its_rules_is_refused() {
        assert_eq!(Progress::new(8, None), Err(ProgressError::StepOutOfRange));
        assert_eq!(
            Progress::new(0, Some(at(0))),
            Err(ProgressError::CompletedBeforeTheName)
        );
        for error in [
            ProgressError::StepOutOfRange,
            ProgressError::CompletedBeforeTheName,
        ] {
            assert!(!error.to_string().is_empty());
        }
    }
}
