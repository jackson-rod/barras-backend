//! Fakes of the module's ports, in memory, for its own tests and for the tests of the crates that
//! wire it. Each keeps to its port's contract as the Postgres adapter will: onboarding and the
//! settings share one row per person, a step moves the progress with `progress::advance` before it
//! writes anything, and a finish moves it with `progress::complete`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use async_trait::async_trait;
use barras_kernel::{Currency, FixedClock, PersonName, PhoneNumber, UserId};
use thiserror::Error;
use time::OffsetDateTime;

use crate::application::{
    CompleteOnboarding, GetOnboarding, GetSettings, MarkTourSeen, SaveName, SaveStep,
    SetDisplayCurrency, SetLanguage,
};
use crate::domain::errors::SettingsError;
use crate::domain::language::Language;
use crate::domain::onboarding::Onboarding;
use crate::domain::progress::{self, Progress};
use crate::domain::settings::Settings;
use crate::domain::step::{Step, StepAnswer};
use crate::domain::tour::Tour;
use crate::ports::{AccountDetails, OnboardingStore, SettingsStore};

// A test that panics while it holds a lock leaves the data as it was, which is all a fake needs.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a fake's outage gives as the source of its error.
#[derive(Debug, Error)]
#[error("the fake is down")]
struct Down;

/// A switch that makes a fake fail as its system would while it is down: with `Unavailable`.
#[derive(Debug, Default)]
pub struct Outage(AtomicBool);

impl Outage {
    pub fn set(&self, down: bool) {
        self.0.store(down, Ordering::SeqCst);
    }

    fn check(&self) -> Result<(), SettingsError> {
        if self.0.load(Ordering::SeqCst) {
            return Err(SettingsError::Unavailable(Box::new(Down)));
        }
        Ok(())
    }
}

/// A person's row, which onboarding and the settings share: the onboarding holds the progress and
/// the display currency, which the settings answer too.
#[derive(Debug)]
struct Row {
    onboarding: Onboarding,
    language: Option<Language>,
    tours_seen: Vec<Tour>,
}

impl Row {
    fn new_person() -> Self {
        Self {
            onboarding: Onboarding::new_person(),
            language: None,
            tours_seen: Vec::new(),
        }
    }

    fn settings(&self) -> Settings {
        Settings {
            display_currency: self.onboarding.preferences.display_currency,
            language: self.language,
            tours_seen: self.tours_seen.clone(),
            progress: self.onboarding.progress,
        }
    }

    /// Puts the answer in place of its step's, as the adapter writes the step's columns. Step 2
    /// writes the display currency, `None` included.
    fn answer(&mut self, answer: StepAnswer) {
        let onboarding = &mut self.onboarding;
        match answer {
            StepAnswer::Preferences(preferences) => onboarding.preferences = preferences,
            StepAnswer::Institutions(institutions) => onboarding.institutions = institutions,
            StepAnswer::Income(income) => onboarding.income = income,
            StepAnswer::FixedExpenses(expenses) => onboarding.fixed_expenses = expenses,
            StepAnswer::BudgetPlan(choice) => onboarding.budget_plan = choice,
            StepAnswer::Goals(goals) => onboarding.goals = goals,
        }
    }
}

/// The progress at the step `advance` answered, as the adapter writes it and reads it back.
fn moved(progress: Progress, last_step: u8) -> Result<Progress, SettingsError> {
    Progress::new(last_step, progress.completed_at())
        .map_err(|error| SettingsError::Unavailable(Box::new(error)))
}

/// Onboarding and the settings, one row per person, as the table `user_settings` keeps them.
#[derive(Debug, Default)]
pub struct FakeStore {
    rows: Mutex<HashMap<UserId, Row>>,
    pub outage: Outage,
}

impl FakeStore {
    /// Whether the person has a row: a step refused before the name writes none.
    pub fn holds(&self, user: UserId) -> bool {
        lock(&self.rows).contains_key(&user)
    }
}

fn progress_of(rows: &HashMap<UserId, Row>, user: UserId) -> Progress {
    rows.get(&user)
        .map_or(Progress::not_started(), |row| row.onboarding.progress)
}

#[async_trait]
impl OnboardingStore for FakeStore {
    async fn read(&self, user: UserId) -> Result<Onboarding, SettingsError> {
        self.outage.check()?;
        let rows = lock(&self.rows);
        Ok(rows
            .get(&user)
            .map_or_else(Onboarding::new_person, |row| row.onboarding.clone()))
    }

    async fn save_step(&self, user: UserId, answer: StepAnswer) -> Result<Progress, SettingsError> {
        self.outage.check()?;
        let mut rows = lock(&self.rows);
        let current = progress_of(&rows, user);
        let progress = moved(
            current,
            progress::advance(current.last_step(), answer.step())?,
        )?;
        let row = rows.entry(user).or_insert_with(Row::new_person);
        row.answer(answer);
        row.onboarding.progress = progress;
        Ok(progress)
    }

    async fn mark_named(&self, user: UserId) -> Result<Progress, SettingsError> {
        self.outage.check()?;
        let mut rows = lock(&self.rows);
        let current = progress_of(&rows, user);
        let progress = moved(current, progress::advance(current.last_step(), Step::Name)?)?;
        rows.entry(user)
            .or_insert_with(Row::new_person)
            .onboarding
            .progress = progress;
        Ok(progress)
    }

    async fn complete(&self, user: UserId, now: OffsetDateTime) -> Result<Progress, SettingsError> {
        self.outage.check()?;
        let mut rows = lock(&self.rows);
        let progress = progress::complete(progress_of(&rows, user), now)?;
        rows.entry(user)
            .or_insert_with(Row::new_person)
            .onboarding
            .progress = progress;
        Ok(progress)
    }
}

#[async_trait]
impl SettingsStore for FakeStore {
    async fn read(&self, user: UserId) -> Result<Settings, SettingsError> {
        self.outage.check()?;
        let rows = lock(&self.rows);
        Ok(rows
            .get(&user)
            .map_or_else(Settings::new_person, Row::settings))
    }

    async fn set_display_currency(
        &self,
        user: UserId,
        currency: Option<Currency>,
    ) -> Result<Settings, SettingsError> {
        self.outage.check()?;
        let mut rows = lock(&self.rows);
        let row = rows.entry(user).or_insert_with(Row::new_person);
        row.onboarding.preferences.display_currency = currency;
        Ok(row.settings())
    }

    async fn set_language(
        &self,
        user: UserId,
        language: Option<Language>,
    ) -> Result<Settings, SettingsError> {
        self.outage.check()?;
        let mut rows = lock(&self.rows);
        let row = rows.entry(user).or_insert_with(Row::new_person);
        row.language = language;
        Ok(row.settings())
    }

    async fn mark_tour_seen(&self, user: UserId, tour: Tour) -> Result<(), SettingsError> {
        self.outage.check()?;
        let mut rows = lock(&self.rows);
        let tours_seen = &mut rows.entry(user).or_insert_with(Row::new_person).tours_seen;
        if !tours_seen.contains(&tour) {
            tours_seen.push(tour);
        }
        Ok(())
    }
}

/// Identity's accounts, as the bridge to `SetAccountDetails` reaches them: the name and the
/// phone number kept for each person.
#[derive(Debug, Default)]
pub struct FakeAccountDetails {
    details: Mutex<HashMap<UserId, (PersonName, Option<PhoneNumber>)>>,
    pub outage: Outage,
}

impl FakeAccountDetails {
    /// The name and the phone number kept for the person, if any.
    pub fn of(&self, user: UserId) -> Option<(PersonName, Option<PhoneNumber>)> {
        lock(&self.details).get(&user).cloned()
    }
}

#[async_trait]
impl AccountDetails for FakeAccountDetails {
    async fn set(
        &self,
        user: UserId,
        name: PersonName,
        phone: Option<PhoneNumber>,
    ) -> Result<(), SettingsError> {
        self.outage.check()?;
        lock(&self.details).insert(user, (name, phone));
        Ok(())
    }
}

/// Every fake, at the Unix epoch, and the module's use cases built on them.
pub struct Fakes {
    pub clock: Arc<FixedClock>,
    pub store: Arc<FakeStore>,
    pub accounts: Arc<FakeAccountDetails>,
}

impl Default for Fakes {
    fn default() -> Self {
        Self {
            clock: Arc::new(FixedClock::new(OffsetDateTime::UNIX_EPOCH)),
            store: Arc::default(),
            accounts: Arc::default(),
        }
    }
}

impl Fakes {
    pub fn get_onboarding(&self) -> GetOnboarding {
        GetOnboarding {
            onboarding: self.store.clone(),
        }
    }

    pub fn save_name(&self) -> SaveName {
        SaveName {
            accounts: self.accounts.clone(),
            onboarding: self.store.clone(),
        }
    }

    pub fn save_step(&self) -> SaveStep {
        SaveStep {
            onboarding: self.store.clone(),
        }
    }

    pub fn complete_onboarding(&self) -> CompleteOnboarding {
        CompleteOnboarding {
            onboarding: self.store.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn get_settings(&self) -> GetSettings {
        GetSettings {
            settings: self.store.clone(),
        }
    }

    pub fn set_display_currency(&self) -> SetDisplayCurrency {
        SetDisplayCurrency {
            settings: self.store.clone(),
        }
    }

    pub fn set_language(&self) -> SetLanguage {
        SetLanguage {
            settings: self.store.clone(),
        }
    }

    pub fn mark_tour_seen(&self) -> MarkTourSeen {
        MarkTourSeen {
            settings: self.store.clone(),
        }
    }
}
