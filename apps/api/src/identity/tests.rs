use std::net::Ipv4Addr;

use barras_identity::application::{
    AcceptConsentInput, RegisterPasskeyInput, RemovePasskeyInput, RequestDeletionInput,
    RequestEmailCodeInput, SignInWithPasskeyInput, SignInWithProviderInput,
    StartPasskeyRegistrationInput, VerifyEmailCodeInput,
};
use barras_identity::domain::ceremony::CeremonyKind;
use barras_identity::domain::deletion::DeletionTiming;
use barras_identity::domain::id_token::IdToken;
use barras_identity::domain::provider::Provider;
use barras_identity::testing::{FakeSecurityEvents, credential, unnamed};
use barras_kernel::AppError;
use serde_json::json;

use super::*;
use crate::tests::support::logged;

const PEER: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

fn email() -> EmailAddress {
    EmailAddress::parse("ana@barras.test").unwrap()
}

fn consent() -> ConsentVersion {
    ConsentVersion::parse("v1").unwrap()
}

fn session() -> NewSession {
    unnamed(TokenHash::from_bytes([0; 32]))
}

fn refresh_token() -> RefreshToken {
    RefreshToken::parse(&"a".repeat(43)).unwrap()
}

fn ceremony_id() -> CeremonyId {
    CeremonyId::parse(&"c".repeat(43)).unwrap()
}

fn state() -> PasskeyState {
    PasskeyState::new("{}".to_owned()).unwrap()
}

fn record() -> PasskeyRecord {
    PasskeyRecord::new("{}".to_owned()).unwrap()
}

fn sign_in_answer(user: UserId) -> SignInAnswer {
    SignInAnswer {
        credential_id: credential(1),
        client_data: vec![1],
        authenticator_data: vec![1],
        signature: vec![1],
        user_handle: user,
    }
}

fn registration_answer() -> RegistrationAnswer {
    RegistrationAnswer {
        credential_id: credential(1),
        client_data: vec![1],
        attestation_object: vec![1],
    }
}

fn offline() -> IdentityUseCases {
    IdentityPorts::offline(Arc::new(FakeSecurityEvents::default())).use_cases()
}

#[tokio::test]
async fn offline_the_stores_answer_that_identity_is_unavailable() {
    let use_cases = offline();
    let user = UserId::generate();
    let asker = Asker {
        user,
        session: SessionId::generate(),
    };

    let failures = [
        use_cases.get_consent.execute().await.map(drop),
        use_cases.get_me.execute(user).await.map(drop),
        use_cases
            .accept_consent
            .execute(AcceptConsentInput {
                user,
                consent: consent(),
            })
            .await
            .map(drop),
        use_cases
            .refresh_session
            .execute(refresh_token())
            .await
            .map(drop),
        use_cases.sign_out.execute(refresh_token()).await,
        use_cases.list_consents.execute(user).await.map(drop),
        use_cases.list_sessions.execute(asker).await.map(drop),
        use_cases
            .close_session
            .execute(asker, SessionId::generate())
            .await,
        use_cases
            .close_other_sessions
            .execute(asker)
            .await
            .map(drop),
        use_cases.list_passkeys.execute(user).await.map(drop),
        use_cases
            .remove_passkey
            .execute(RemovePasskeyInput {
                asker,
                signed_in_at: Some(OffsetDateTime::now_utc()),
                passkey: PasskeyId::generate(),
            })
            .await,
        use_cases
            .request_deletion
            .execute(RequestDeletionInput {
                asker,
                signed_in_at: Some(OffsetDateTime::now_utc()),
                timing: DeletionTiming::In30Days,
            })
            .await
            .map(drop),
        use_cases.cancel_deletion.execute(asker).await.map(drop),
    ];

    for failure in failures {
        assert_eq!(failure.unwrap_err().code(), "IDENTITY_UNAVAILABLE");
    }
}

#[tokio::test]
async fn offline_a_code_is_neither_sent_nor_weighed() {
    let use_cases = offline();

    let request = use_cases
        .request_email_code
        .execute(RequestEmailCodeInput {
            email: email(),
            consent: consent(),
            peer: PEER,
        })
        .await;
    let verify = use_cases
        .verify_email_code
        .execute(VerifyEmailCodeInput {
            email: email(),
            code: Code::parse("012345").unwrap(),
            device_name: None,
            peer: PEER,
        })
        .await;

    // The consent is read before the limits, so the catalog refuses first.
    assert_eq!(request.unwrap_err().code(), "IDENTITY_UNAVAILABLE");
    assert_eq!(verify.unwrap_err().code(), "SIGN_IN_UNAVAILABLE");
}

#[tokio::test]
async fn offline_no_nonce_is_issued_nor_spent() {
    let use_cases = offline();

    let issue = use_cases.issue_nonce.execute(PEER).await;
    let sign_in = use_cases
        .sign_in_with_provider
        .execute(SignInWithProviderInput {
            provider: Provider::Google,
            id_token: IdToken::parse("eyJ.eyJ.sig").unwrap(),
            nonce: Nonce::parse(&"a".repeat(43)).unwrap(),
            consent: consent(),
            device_name: None,
            peer: PEER,
        })
        .await;

    // The limit is counted first, so Valkey's refuses first.
    assert_eq!(issue.unwrap_err().code(), "SIGN_IN_UNAVAILABLE");
    assert_eq!(sign_in.unwrap_err().code(), "SIGN_IN_UNAVAILABLE");
}

#[tokio::test]
async fn offline_no_passkey_ceremony_starts_or_finishes() {
    let use_cases = offline();
    let user = UserId::generate();
    let now = Some(OffsetDateTime::now_utc());

    let start_registration = use_cases
        .start_passkey_registration
        .execute(StartPasskeyRegistrationInput {
            user,
            signed_in_at: now,
            peer: PEER,
        })
        .await
        .map(drop);
    let register = use_cases
        .register_passkey
        .execute(RegisterPasskeyInput {
            asker: Asker {
                user,
                session: SessionId::generate(),
            },
            signed_in_at: now,
            ceremony_id: ceremony_id(),
            answer: registration_answer(),
            device_name: None,
        })
        .await
        .map(drop);
    let start_sign_in = use_cases
        .start_passkey_sign_in
        .execute(PEER)
        .await
        .map(drop);
    let sign_in = use_cases
        .sign_in_with_passkey
        .execute(SignInWithPasskeyInput {
            ceremony_id: ceremony_id(),
            answer: sign_in_answer(user),
            device_name: None,
        })
        .await
        .map(drop);

    // The limits, then the ceremonies, refuse first, as Valkey down would; a sign-in's finish
    // draws its refresh token before it takes the ceremony (BAR-95 plan R2).
    assert_eq!(
        start_registration.unwrap_err().code(),
        "SIGN_IN_UNAVAILABLE"
    );
    assert_eq!(register.unwrap_err().code(), "SIGN_IN_UNAVAILABLE");
    assert_eq!(start_sign_in.unwrap_err().code(), "SIGN_IN_UNAVAILABLE");
    assert_eq!(sign_in.unwrap_err().code(), "IDENTITY_UNAVAILABLE");
}

#[tokio::test]
async fn offline_each_passkey_port_refuses_by_its_kind_of_failure() {
    let unwired = Unwired;
    let user = UserId::generate();
    let asker = Asker {
        user,
        session: SessionId::generate(),
    };
    let now = OffsetDateTime::UNIX_EPOCH;
    let ceremony = Ceremony {
        kind: CeremonyKind::SignIn,
        state: state(),
    };
    let new = NewPasskey {
        credential_id: credential(1),
        record: record(),
    };
    let stored = StoredPasskey {
        id: PasskeyId::generate(),
        user,
        record: record(),
    };

    let sign_in = [
        CeremonyStore::store(&unwired, &ceremony_id(), &ceremony, Duration::MINUTE)
            .await
            .unwrap_err(),
        unwired.take(&ceremony_id()).await.map(drop).unwrap_err(),
    ];
    let stores = [
        unwired
            .registration_context(user)
            .await
            .map(drop)
            .unwrap_err(),
        unwired.find(&credential(1)).await.map(drop).unwrap_err(),
        unwired.held(user).await.map(drop).unwrap_err(),
        unwired
            .remove(
                asker,
                PasskeyId::generate(),
                now,
                SessionLifetimes::STANDARD,
            )
            .await
            .unwrap_err(),
        unwired
            .register(asker, &new, None, now, SessionLifetimes::STANDARD)
            .await
            .map(drop)
            .unwrap_err(),
        PasskeyStore::sign_in(&unwired, &stored, None, session(), now)
            .await
            .map(drop)
            .unwrap_err(),
        unwired
            .start_registration(user, &email(), &[])
            .map(drop)
            .unwrap_err(),
        unwired
            .finish_registration(&registration_answer(), &state())
            .map(drop)
            .unwrap_err(),
        unwired.start_sign_in().map(drop).unwrap_err(),
        unwired
            .finish_sign_in(&sign_in_answer(user), &state(), &record())
            .map(drop)
            .unwrap_err(),
    ];

    for error in sign_in {
        assert_eq!(error.code(), "SIGN_IN_UNAVAILABLE");
    }
    for error in stores {
        assert_eq!(error.code(), "IDENTITY_UNAVAILABLE");
    }
}

#[tokio::test]
async fn offline_each_port_refuses_by_its_kind_of_failure() {
    let unwired = Unwired;
    let digest = AddressDigest::from_bytes([0; 32]);
    let now = OffsetDateTime::UNIX_EPOCH;
    let asker = Asker {
        user: UserId::generate(),
        session: SessionId::generate(),
    };

    let nonce = NonceDigest::from_bytes([0; 32]);
    let sign_in = [
        CodeChallenges::store(
            &unwired,
            digest,
            CodeDigest::from_bytes([0; 32]),
            consent(),
            Duration::MINUTE,
        )
        .await
        .unwrap_err(),
        unwired
            .attempt(digest, CodeDigest::from_bytes([0; 32]), Code::GUESSES)
            .await
            .unwrap_err(),
        unwired.code_request(PEER, &digest).await.unwrap_err(),
        SignInLimits::verify(&unwired, PEER).await.unwrap_err(),
        SignInLimits::sign_in(&unwired, PEER).await.unwrap_err(),
        unwired.reserve().map(drop).unwrap_err(),
        NonceStore::store(&unwired, &nonce, Duration::MINUTE)
            .await
            .unwrap_err(),
        unwired.consume(&nonce).await.unwrap_err(),
        IdTokenVerifier::verify(
            &unwired,
            Provider::Apple,
            &IdToken::parse("eyJ.eyJ.sig").unwrap(),
            &nonce,
            now,
        )
        .map(drop)
        .unwrap_err(),
    ];
    let stores = [
        unwired
            .sign_up_or_in(&email(), &consent(), session(), now)
            .await
            .map(drop)
            .unwrap_err(),
        unwired
            .sign_in_with_provider(
                &ProviderIdentity {
                    provider: Provider::Apple,
                    subject: "001.a".to_owned(),
                    email: None,
                    email_verified: false,
                    hosted_domain: None,
                },
                &consent(),
                session(),
                now,
            )
            .await
            .map(drop)
            .unwrap_err(),
        unwired
            .rotate(
                TokenHash::from_bytes([0; 32]),
                TokenHash::from_bytes([1; 32]),
                now,
                SessionLifetimes::STANDARD,
            )
            .await
            .map(drop)
            .unwrap_err(),
        unwired
            .end(TokenHash::from_bytes([0; 32]), now)
            .await
            .unwrap_err(),
        unwired
            .live(asker.user, now, SessionLifetimes::STANDARD)
            .await
            .map(drop)
            .unwrap_err(),
        unwired
            .close(asker, asker.session, now, SessionLifetimes::STANDARD)
            .await
            .unwrap_err(),
        unwired
            .close_others(asker, now, SessionLifetimes::STANDARD)
            .await
            .map(drop)
            .unwrap_err(),
        unwired
            .set_details(UserId::generate(), &PersonName::parse("Ana").unwrap(), None)
            .await
            .unwrap_err(),
        DeletionStore::request(
            &unwired,
            asker,
            RetentionDigest::from_bytes([0; 32]),
            now,
            now,
            SessionLifetimes::STANDARD,
        )
        .await
        .map(drop)
        .unwrap_err(),
        DeletionStore::cancel(&unwired, asker, now, SessionLifetimes::STANDARD)
            .await
            .map(drop)
            .unwrap_err(),
        unwired
            .retained(&RetentionDigest::from_bytes([0; 32]))
            .await
            .map(drop)
            .unwrap_err(),
        SecretSource::code(&unwired).map(drop).unwrap_err(),
        unwired.refresh_token().map(drop).unwrap_err(),
        SecretSource::nonce(&unwired).map(drop).unwrap_err(),
        SecretSource::ceremony(&unwired).map(drop).unwrap_err(),
        unwired
            .issue(
                UserId::generate(),
                SessionId::generate(),
                Role::Trader,
                Entitlements::lite(),
                now,
                now,
            )
            .map(drop)
            .unwrap_err(),
    ];

    for error in sign_in {
        assert_eq!(error.code(), "SIGN_IN_UNAVAILABLE");
        assert_eq!(
            error.source().unwrap().to_string(),
            "identity is not wired: this app serves no requests"
        );
    }
    for error in stores {
        assert_eq!(error.code(), "IDENTITY_UNAVAILABLE");
    }
    // Never kept: the store that would keep it refuses first.
    assert_eq!(
        RetentionDigester::address(&unwired, &email()),
        RetentionDigest::from_bytes([0; 32])
    );
}

#[tokio::test]
async fn everybody_is_on_lite_until_pro_is_sold() {
    let plan = EverybodyOnLite.of(UserId::generate()).await.unwrap();

    assert_eq!(plan, Entitlements::lite());
}

#[tokio::test(flavor = "current_thread")]
async fn a_plan_that_could_not_be_read_is_one_warning_that_names_nobody() {
    let error = store_unavailable();

    for plans in [&EverybodyOnLite as &dyn Plans, &Unwired] {
        let ((), text, lines) = logged(async { plans.report_unread(&error) }).await;

        assert_eq!(lines.len(), 1, "{text}");
        assert_eq!(lines[0]["level"], "WARN", "{text}");
        assert_eq!(
            lines[0]["fields"],
            json!({
                "message": "a plan could not be read: the session went on with Lite",
                "code": "IDENTITY_UNAVAILABLE",
                "error": "the identity store is unavailable: \
                          identity is not wired: this app serves no requests",
            })
        );
    }
}
