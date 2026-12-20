use barras_identity::domain::errors::IdentityError;
use barras_identity::testing::FakeSecurityEvents;
use barras_kernel::AppError;
use barras_settings::application::{
    MarkTourSeenInput, SaveNameInput, SaveStepInput, SetDisplayCurrencyInput, SetHomePeriodInput,
    SetLanguageInput,
};

use crate::identity::IdentityPorts;

use super::*;

fn ana() -> PersonName {
    PersonName::parse("Ana").unwrap()
}

#[track_caller]
fn assert_unavailable<T: fmt::Debug>(answer: Result<T, SettingsError>) {
    assert_eq!(answer.unwrap_err().code(), SettingsError::UNAVAILABLE);
}

#[tokio::test]
async fn every_offline_use_case_but_the_options_answers_unavailable() {
    let use_cases = SettingsPorts::offline().use_cases();
    let user = UserId::generate();

    assert_unavailable(use_cases.get_onboarding.execute(user).await);
    assert_unavailable(
        use_cases
            .save_name
            .execute(SaveNameInput {
                user,
                name: ana(),
                phone: None,
            })
            .await,
    );
    assert_unavailable(
        use_cases
            .save_step
            .execute(SaveStepInput {
                user,
                answer: StepAnswer::Institutions(None),
            })
            .await,
    );
    assert_unavailable(use_cases.complete_onboarding.execute(user).await);
    assert_unavailable(use_cases.get_settings.execute(user).await);
    assert_unavailable(
        use_cases
            .set_display_currency
            .execute(SetDisplayCurrencyInput {
                user,
                currency: None,
            })
            .await,
    );
    assert_unavailable(
        use_cases
            .set_language
            .execute(SetLanguageInput {
                user,
                language: None,
            })
            .await,
    );
    assert_unavailable(
        use_cases
            .set_home_period
            .execute(SetHomePeriodInput { user, period: None })
            .await,
    );
    assert_unavailable(
        use_cases
            .mark_tour_seen
            .execute(MarkTourSeenInput {
                user,
                tour: Tour::Home,
            })
            .await,
    );
    assert!(!use_cases.list_options.execute().currencies.is_empty());
}

// The name's use case stops at the account, so it never reaches the progress: the stand-in's own
// answer, which no use case of the offline app can reach.
#[tokio::test]
async fn the_offline_progress_is_unavailable_too() {
    let marked = Unwired
        .mark_named(UserId::generate(), OffsetDateTime::UNIX_EPOCH)
        .await;

    assert_unavailable(marked);
}

#[test]
fn the_offline_failure_says_that_nothing_is_wired() {
    let failure = unavailable();

    assert_eq!(
        failure.source().map(ToString::to_string).as_deref(),
        Some("settings is not wired: this app serves no requests")
    );
}

// Identity's failure becomes settings' outage, kept as its source for the logs (BAR-19 plan S8).
#[tokio::test]
async fn the_bridge_answers_identity_s_failure_as_settings_unavailable() {
    let bridge = AccountDetailsBridge {
        set_account_details: IdentityPorts::offline(Arc::new(FakeSecurityEvents::default()))
            .set_account_details(),
    };

    let failure = bridge
        .set(UserId::generate(), ana(), None)
        .await
        .unwrap_err();

    assert_eq!(failure.code(), SettingsError::UNAVAILABLE);
    let source = failure
        .source()
        .and_then(|source| source.downcast_ref::<IdentityError>())
        .unwrap();
    assert_eq!(source.code(), IdentityError::UNAVAILABLE);
}
