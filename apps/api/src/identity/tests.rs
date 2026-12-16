use std::net::Ipv4Addr;

use barras_identity::application::{
    AcceptConsentInput, RequestEmailCodeInput, SignInWithProviderInput, VerifyEmailCodeInput,
};
use barras_identity::domain::id_token::IdToken;
use barras_identity::domain::provider::Provider;
use barras_kernel::AppError;

use super::*;

const PEER: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

fn email() -> EmailAddress {
    EmailAddress::parse("ana@barras.test").unwrap()
}

fn consent() -> ConsentVersion {
    ConsentVersion::parse("v1").unwrap()
}

fn refresh_token() -> RefreshToken {
    RefreshToken::parse(&"a".repeat(43)).unwrap()
}

fn offline() -> IdentityUseCases {
    IdentityPorts::offline().use_cases()
}

#[tokio::test]
async fn offline_the_stores_answer_that_identity_is_unavailable() {
    let use_cases = offline();
    let user = UserId::generate();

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
            peer: PEER,
        })
        .await;

    // The limit is counted first, so Valkey's refuses first.
    assert_eq!(issue.unwrap_err().code(), "SIGN_IN_UNAVAILABLE");
    assert_eq!(sign_in.unwrap_err().code(), "SIGN_IN_UNAVAILABLE");
}

#[tokio::test]
async fn offline_each_port_refuses_by_its_kind_of_failure() {
    let unwired = Unwired;
    let digest = AddressDigest::from_bytes([0; 32]);
    let now = OffsetDateTime::UNIX_EPOCH;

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
        unwired.sign_in(PEER).await.unwrap_err(),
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
            .sign_up_or_in(&email(), &consent(), TokenHash::from_bytes([0; 32]), now)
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
                TokenHash::from_bytes([0; 32]),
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
}
