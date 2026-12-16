//! The association files of the passkeys (BAR-95 plan R8, S3): what Apple's devices and Android's
//! verifier read at the root of the app's domain to learn which apps may use its passkeys. Each
//! is written once, when the app is built, and served as it is: no envelope, and no operation of
//! the OpenAPI document, since the app never asks for them.

use axum::Router;
use axum::body::Bytes;
use axum::http::HeaderValue;
use axum::http::header::CONTENT_TYPE;
use axum::routing::{MethodRouter, get};
use serde_json::{Value, json};

/// The two association files, each written once from the apps that may use the passkeys.
#[derive(Clone, Debug)]
pub struct AssociationFiles {
    /// Apple's: `{"webcredentials":{"apps":[…]}}`.
    apple: Bytes,
    /// Android's: a list of one statement per package.
    android: Bytes,
}

impl AssociationFiles {
    /// Where Apple's devices read the apps that may use the domain's passkeys.
    pub const APPLE_PATH: &str = "/.well-known/apple-app-site-association";

    /// Where Android's verifier reads them.
    pub const ANDROID_PATH: &str = "/.well-known/assetlinks.json";

    /// The files that name `apple_app_ids`, each `<team id>.<bundle id>`, and `android_apps`,
    /// each a package and the SHA-256 of one of its signing certificates: a package signed by
    /// two certificates comes twice.
    pub fn new<'a>(
        apple_app_ids: impl IntoIterator<Item = &'a str>,
        android_apps: impl IntoIterator<Item = (&'a str, [u8; 32])>,
    ) -> Self {
        let apps: Vec<&str> = apple_app_ids.into_iter().collect();
        let apple = json!({ "webcredentials": { "apps": apps } });
        let mut packages: Vec<(&str, Vec<String>)> = Vec::new();
        for (package, fingerprint) in android_apps {
            let written = written(&fingerprint);
            match packages.iter_mut().find(|(known, _)| *known == package) {
                Some((_, fingerprints)) => fingerprints.push(written),
                None => packages.push((package, vec![written])),
            }
        }
        let android: Vec<Value> = packages
            .into_iter()
            .map(|(package, fingerprints)| statement(package, &fingerprints))
            .collect();
        Self {
            apple: Bytes::from(apple.to_string()),
            android: Bytes::from(Value::Array(android).to_string()),
        }
    }

    /// The files that name no app, as an app with no identity of its own serves them.
    pub fn none() -> Self {
        Self::new(Vec::new(), Vec::new())
    }

    /// The routes of both files, each at its path: GET and HEAD alone reach them.
    pub(crate) fn router(self) -> Router {
        Router::new()
            .route(Self::APPLE_PATH, served(self.apple))
            .route(Self::ANDROID_PATH, served(self.android))
    }
}

/// The route of a file: 200 as JSON, `file` as its body, as it is.
fn served(file: Bytes) -> MethodRouter {
    get(move || async move {
        (
            [(CONTENT_TYPE, HeaderValue::from_static("application/json"))],
            file,
        )
    })
}

/// The statement of Android's file that lets `package`, signed by a certificate of
/// `fingerprints`, use the domain's passkeys: both relations, as Android's guide writes them.
fn statement(package: &str, fingerprints: &[String]) -> Value {
    json!({
        "relation": [
            "delegate_permission/common.handle_all_urls",
            "delegate_permission/common.get_login_creds",
        ],
        "target": {
            "namespace": "android_app",
            "package_name": package,
            "sha256_cert_fingerprints": fingerprints,
        },
    })
}

/// `fingerprint` as Android's file writes it: pairs of upper-case hex digits joined by `:`.
fn written(fingerprint: &[u8; 32]) -> String {
    let pairs: Vec<String> = fingerprint
        .iter()
        .map(|byte| format!("{byte:02X}"))
        .collect();
    pairs.join(":")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The SHA-256 of a signing certificate whose every byte is `byte`.
    fn fingerprint(byte: u8) -> [u8; 32] {
        [byte; 32]
    }

    /// The fingerprint of [`fingerprint`] as Android's file writes it.
    fn written(pair: &str) -> String {
        vec![pair; 32].join(":")
    }

    fn parsed(file: &Bytes) -> Value {
        serde_json::from_slice(file).unwrap()
    }

    /// One statement of Android's file: `package`, with both relations and `fingerprints`.
    fn statement(package: &str, fingerprints: &[String]) -> Value {
        json!({
            "relation": [
                "delegate_permission/common.handle_all_urls",
                "delegate_permission/common.get_login_creds",
            ],
            "target": {
                "namespace": "android_app",
                "package_name": package,
                "sha256_cert_fingerprints": fingerprints,
            },
        })
    }

    #[test]
    fn apples_file_names_every_app_id_in_the_order_given() {
        let files = AssociationFiles::new(
            ["ABCDE12345.co.barras.app", "ABCDE12345.co.barras.beta"],
            [],
        );

        assert_eq!(
            parsed(&files.apple),
            json!({
                "webcredentials": {
                    "apps": ["ABCDE12345.co.barras.app", "ABCDE12345.co.barras.beta"]
                }
            })
        );
    }

    #[test]
    fn androids_file_has_one_statement_per_package_with_its_fingerprints_in_upper_case() {
        let files = AssociationFiles::new(
            [],
            [
                ("co.barras.app", fingerprint(0xab)),
                ("co.barras.beta", fingerprint(0x6d)),
                ("co.barras.app", fingerprint(0x0f)),
            ],
        );

        assert_eq!(
            parsed(&files.android),
            json!([
                statement("co.barras.app", &[written("AB"), written("0F")]),
                statement("co.barras.beta", &[written("6D")]),
            ])
        );
    }

    #[test]
    fn the_files_of_no_app_name_none() {
        let files = AssociationFiles::none();

        assert_eq!(
            parsed(&files.apple),
            json!({ "webcredentials": { "apps": [] } })
        );
        assert_eq!(parsed(&files.android), json!([]));
    }
}
