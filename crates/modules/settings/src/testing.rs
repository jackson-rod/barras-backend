//! Fakes of the module's ports, in memory, for its own tests and for the tests of the crates that
//! wire it. Each keeps to its port's contract as the Postgres adapter will: onboarding and the
//! settings share one row per person, a step moves the progress with `progress::advance` before it
//! writes anything, a finish moves it with `progress::complete`, and a row keeps the time of the
//! write that made it and of the last that changed it.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use async_trait::async_trait;
use barras_kernel::{Currency, FixedClock, PersonName, PhoneNumber, UserId};
use thiserror::Error;
use time::OffsetDateTime;

use crate::application::{
    CompleteOnboarding, GetOnboarding, GetSettings, MarkTourSeen, SaveName, SaveStep,
    SetDisplayCurrency, SetHomePeriod, SetLanguage, SetNotification,
};
use crate::domain::errors::SettingsError;
use crate::domain::home_period::HomePeriod;
use crate::domain::language::Language;
use crate::domain::notification_kind::NotificationKind;
use crate::domain::notifications::Notifications;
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
    home_period: Option<HomePeriod>,
    tours_seen: Vec<Tour>,
    times: Times,
}

impl Row {
    fn new_person(now: OffsetDateTime) -> Self {
        Self {
            onboarding: Onboarding::new_person(),
            language: None,
            home_period: None,
            tours_seen: Vec::new(),
            times: Times {
                created_at: now,
                updated_at: now,
            },
        }
    }

    fn settings(&self, notifications: Notifications) -> Settings {
        Settings {
            display_currency: self.onboarding.preferences.display_currency,
            language: self.language,
            home_period: self.home_period,
            tours_seen: self.tours_seen.clone(),
            progress: self.onboarding.progress,
            notifications,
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

/// When a person's row was made and when it last changed, as the table's `created_at` and
/// `updated_at`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Times {
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

/// The person's row for a write at `now`: made then when they have none, and changed then either
/// way.
fn written(rows: &mut HashMap<UserId, Row>, user: UserId, now: OffsetDateTime) -> &mut Row {
    let row = rows.entry(user).or_insert_with(|| Row::new_person(now));
    row.times.updated_at = now;
    row
}

/// The progress at the step `advance` answered, as the adapter writes it and reads it back.
fn moved(progress: Progress, last_step: u8) -> Result<Progress, SettingsError> {
    Progress::new(last_step, progress.completed_at())
        .map_err(|error| SettingsError::Unavailable(Box::new(error)))
}

/// Onboarding and the settings, one row per person, as the table `user_settings` keeps them, and
/// the switches of the notifications apart, as `notification_preferences` keeps them: a switch
/// makes no row of the settings.
#[derive(Debug, Default)]
pub struct FakeStore {
    rows: Mutex<HashMap<UserId, Row>>,
    notifications: Mutex<HashMap<UserId, Notifications>>,
    pub outage: Outage,
}

impl FakeStore {
    /// Whether the person has a row: a step refused before the name writes none.
    pub fn holds(&self, user: UserId) -> bool {
        lock(&self.rows).contains_key(&user)
    }

    /// When the person's row was made and last changed, at the times its writes were given;
    /// `None` while they have none.
    pub fn times(&self, user: UserId) -> Option<Times> {
        lock(&self.rows).get(&user).map(|row| row.times)
    }

    /// Changes one setting of the person's row at `now`, as each upsert of the adapter does, and
    /// answers the settings.
    fn set(
        &self,
        user: UserId,
        now: OffsetDateTime,
        change: impl FnOnce(&mut Row),
    ) -> Result<Settings, SettingsError> {
        self.outage.check()?;
        let mut rows = lock(&self.rows);
        change(written(&mut rows, user, now));
        Ok(self.settings(&rows, user))
    }

    /// The person's settings: their row's, or a new person's without one, with their switches.
    fn settings(&self, rows: &HashMap<UserId, Row>, user: UserId) -> Settings {
        let notifications = lock(&self.notifications)
            .get(&user)
            .cloned()
            .unwrap_or_default();
        match rows.get(&user) {
            Some(row) => row.settings(notifications),
            None => Settings {
                notifications,
                ..Settings::new_person()
            },
        }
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

    async fn save_step(
        &self,
        user: UserId,
        answer: StepAnswer,
        now: OffsetDateTime,
    ) -> Result<Progress, SettingsError> {
        self.outage.check()?;
        let mut rows = lock(&self.rows);
        let current = progress_of(&rows, user);
        let progress = moved(
            current,
            progress::advance(current.last_step(), answer.step())?,
        )?;
        let row = written(&mut rows, user, now);
        row.answer(answer);
        row.onboarding.progress = progress;
        Ok(progress)
    }

    async fn mark_named(
        &self,
        user: UserId,
        now: OffsetDateTime,
    ) -> Result<Progress, SettingsError> {
        self.outage.check()?;
        let mut rows = lock(&self.rows);
        let current = progress_of(&rows, user);
        let progress = moved(current, progress::advance(current.last_step(), Step::Name)?)?;
        written(&mut rows, user, now).onboarding.progress = progress;
        Ok(progress)
    }

    async fn complete(&self, user: UserId, now: OffsetDateTime) -> Result<Progress, SettingsError> {
        self.outage.check()?;
        let mut rows = lock(&self.rows);
        let progress = progress::complete(progress_of(&rows, user), now)?;
        written(&mut rows, user, now).onboarding.progress = progress;
        Ok(progress)
    }
}

#[async_trait]
impl SettingsStore for FakeStore {
    async fn read(&self, user: UserId) -> Result<Settings, SettingsError> {
        self.outage.check()?;
        Ok(self.settings(&lock(&self.rows), user))
    }

    async fn set_display_currency(
        &self,
        user: UserId,
        currency: Option<Currency>,
        now: OffsetDateTime,
    ) -> Result<Settings, SettingsError> {
        self.set(user, now, |row| {
            row.onboarding.preferences.display_currency = currency;
        })
    }

    async fn set_language(
        &self,
        user: UserId,
        language: Option<Language>,
        now: OffsetDateTime,
    ) -> Result<Settings, SettingsError> {
        self.set(user, now, |row| row.language = language)
    }

    async fn set_home_period(
        &self,
        user: UserId,
        period: Option<HomePeriod>,
        now: OffsetDateTime,
    ) -> Result<Settings, SettingsError> {
        self.set(user, now, |row| row.home_period = period)
    }

    async fn mark_tour_seen(
        &self,
        user: UserId,
        tour: Tour,
        now: OffsetDateTime,
    ) -> Result<(), SettingsError> {
        self.outage.check()?;
        let mut rows = lock(&self.rows);
        // A tour held already changes nothing, the time of the last change included.
        let held = rows
            .get(&user)
            .is_some_and(|row| row.tours_seen.contains(&tour));
        if !held {
            written(&mut rows, user, now).tours_seen.push(tour);
        }
        Ok(())
    }

    async fn set_notification(
        &self,
        user: UserId,
        kind: NotificationKind,
        enabled: bool,
    ) -> Result<Settings, SettingsError> {
        self.outage.check()?;
        {
            let mut notifications = lock(&self.notifications);
            let switches = notifications.entry(user).or_default();
            *switches = Notifications::from_choices(switches.choices().chain([(kind, enabled)]));
        }
        SettingsStore::read(self, user).await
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
            clock: self.clock.clone(),
        }
    }

    pub fn save_step(&self) -> SaveStep {
        SaveStep {
            onboarding: self.store.clone(),
            clock: self.clock.clone(),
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
            clock: self.clock.clone(),
        }
    }

    pub fn set_language(&self) -> SetLanguage {
        SetLanguage {
            settings: self.store.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn set_home_period(&self) -> SetHomePeriod {
        SetHomePeriod {
            settings: self.store.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn mark_tour_seen(&self) -> MarkTourSeen {
        MarkTourSeen {
            settings: self.store.clone(),
            clock: self.clock.clone(),
        }
    }

    pub fn set_notification(&self) -> SetNotification {
        SetNotification {
            settings: self.store.clone(),
        }
    }
}
