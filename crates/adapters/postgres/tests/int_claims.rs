//! A step that claims several ids at once (ADR-0056; BAR-51 plan R2), against a real Postgres in a
//! container of each test's own: all of them first, all repeated, a mix, and the order it takes them
//! in. `int_record_once` tests the steps of one id, through the stores that take them.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // an integration test: a step that fails must fail the test

mod ledger;

use barras_adapter_postgres::{ClaimSteps, ClaimsError};
use barras_kernel::UserId;
use barras_kernel::claim::{ClaimError, Content, Made, RecordKind};
use uuid::Uuid;

use ledger::{Held, Ledger, at};

const KIND: RecordKind = RecordKind::Transfer;

struct Claims {
    ledger: Ledger,
    steps: ClaimSteps,
}

impl Claims {
    async fn start() -> Self {
        let ledger = Ledger::start().await;
        let steps = ClaimSteps::new(&ledger.pools);
        Self { ledger, steps }
    }

    /// Whether a try at `ids` that sent `note` is a repeat, or the refusal of it.
    async fn is_repeat(&self, user: UserId, ids: &[Uuid], note: &str) -> Result<bool, ClaimError> {
        is_repeat(self.steps.clone(), user, ids.to_vec(), note).await
    }

    /// How many of `ids` a deleted record claims, and how many one that is kept does.
    async fn claimed(&self, ids: &[Uuid]) -> (i64, i64) {
        let count = "SELECT count(deleted_at), count(digest) FROM barras.record_claims \
                     WHERE id = ANY($1)";
        let count = sqlx::query_as(count).bind(ids);
        count
            .fetch_one(&mut self.ledger.connect().await)
            .await
            .unwrap()
    }
}

async fn is_repeat(
    steps: ClaimSteps,
    user: UserId,
    ids: Vec<Uuid>,
    note: &str,
) -> Result<bool, ClaimError> {
    let sent = Content::of(KIND).field("note", note);
    let tries: Vec<_> = ids.into_iter().map(|id| (id, &sent)).collect();
    match steps.claim(user, &tries).await {
        Ok(made) => Ok(matches!(made, Made::Repeat(()))),
        Err(ClaimsError::Refused(refusal)) => Err(refusal),
        Err(failure) => panic!("{failure}"),
    }
}

/// Two ids, the lower first.
fn two_ids() -> [Uuid; 2] {
    let mut ids = [Uuid::now_v7(), Uuid::now_v7()];
    ids.sort();
    ids
}

#[tokio::test]
async fn several_ids_are_first_together_then_repeated_together_in_any_order() {
    let claims = Claims::start().await;
    let user = claims.ledger.user().await;
    let [low, high] = two_ids();
    assert_eq!(claims.is_repeat(user, &[high, low], "a").await, Ok(false));
    assert_eq!(claims.claimed(&[low, high]).await, (0, 2));
    assert_eq!(claims.is_repeat(user, &[high, low], "a").await, Ok(true));
    assert_eq!(claims.is_repeat(user, &[low, high], "a").await, Ok(true));
    let other = claims.is_repeat(user, &[low, high], "b").await;
    assert_eq!(other, Err(ClaimError::Taken));
}

#[tokio::test]
async fn a_mix_of_a_first_and_a_repeat_is_taken_and_claims_nothing() {
    let claims = Claims::start().await;
    let user = claims.ledger.user().await;
    let [low, high] = two_ids();
    for (claimed, fresh) in [(low, high), (high, low)] {
        assert_eq!(claims.is_repeat(user, &[claimed], "a").await, Ok(false));
        let mixed = claims.is_repeat(user, &[low, high], "a").await;
        assert_eq!(mixed, Err(ClaimError::Taken));
        assert_eq!(claims.claimed(&[fresh]).await, (0, 0));
        let forget = "DELETE FROM barras.record_claims WHERE id = ANY($1)";
        claims.ledger.run(forget, &[claimed]).await;
    }
}

#[tokio::test]
async fn several_ids_are_deleted_together_and_one_deleted_refuses_a_try_at_both() {
    let claims = Claims::start().await;
    let user = claims.ledger.user().await;
    let [low, high] = two_ids();
    let fresh = Uuid::now_v7();
    assert_eq!(claims.is_repeat(user, &[low, high], "a").await, Ok(false));
    let deleted = claims.steps.delete(user, KIND, &[high, low], at(1)).await;
    deleted.unwrap();
    assert_eq!(claims.claimed(&[low, high]).await, (2, 0));
    for ids in [[low, high], [low, fresh]] {
        let again = claims.is_repeat(user, &ids, "a").await;
        assert_eq!(again, Err(ClaimError::Deleted));
    }
    assert_eq!(claims.claimed(&[fresh]).await, (0, 0));
}

// The higher id is held, so a step that takes the lower one first holds it while it waits.
#[tokio::test]
async fn the_ids_are_claimed_from_the_lowest_however_they_are_given() {
    let claims = Claims::start().await;
    let user = claims.ledger.user().await;
    let [low, high] = two_ids();
    let claim = format!(
        "INSERT INTO barras.record_claims (id, user_id, kind, digest) \
         SELECT id, '{}', 'transfer', sha256('another') FROM unnest($1) AS id",
        user.as_uuid()
    );
    let held = Held::on(&claims.ledger, &claim, &[high]).await;
    let both = is_repeat(claims.steps.clone(), user, vec![high, low], "a");
    let both = tokio::spawn(both);
    claims.ledger.waiting_for_a_lock(1).await;
    let one = tokio::spawn(is_repeat(claims.steps.clone(), user, vec![low], "a"));
    claims.ledger.waiting_for_a_lock(2).await;
    held.release().await;
    assert_eq!(both.await.unwrap(), Err(ClaimError::Taken));
    assert_eq!(one.await.unwrap(), Ok(false));
}

#[tokio::test]
async fn the_ids_are_deleted_from_the_lowest_however_they_are_given() {
    let claims = Claims::start().await;
    let user = claims.ledger.user().await;
    let [low, high] = two_ids();
    assert_eq!(claims.is_repeat(user, &[low, high], "a").await, Ok(false));
    let hold = "SELECT FROM barras.record_claims WHERE id = ANY($1) FOR UPDATE";
    let held = Held::on(&claims.ledger, hold, &[high]).await;
    let steps = claims.steps.clone();
    let deletion = tokio::spawn(async move { steps.delete(user, KIND, &[high, low], at(1)).await });
    claims.ledger.waiting_for_a_lock(1).await;
    let repeat = tokio::spawn(is_repeat(claims.steps.clone(), user, vec![low], "a"));
    claims.ledger.waiting_for_a_lock(2).await;
    held.release().await;
    deletion.await.unwrap().unwrap();
    assert_eq!(repeat.await.unwrap(), Err(ClaimError::Deleted));
}
