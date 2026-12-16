//! The door of the association files (BAR-95 plan R8, S3): the two files at the root of the
//! domain, served through every layer of the stack beside the documented routes, by GET and HEAD
//! alone, each a 200 as JSON with the file as its body and no envelope, and neither of them an
//! operation of the document. `build` refuses an app given the files twice.

use serde_json::{Value, json};

use super::support::{assert_error, fixture_metrics, fixture_routes};
use crate::testing::{TestClient, TestRequest};
use crate::{ApiError, AssociationFiles, HttpApp, metadata_problems};

/// The fingerprint that Android's guide gives as its example, as it writes it.
const EXAMPLE: &str = "14:6D:E9:83:C5:73:06:50:D8:EE:B9:95:2F:34:FC:64:16:A0:83:42:E6:1D:BE:A8:8A:\
                       04:96:B2:3F:CF:44:E5";

/// `written`, pairs of hex digits joined by `:`, as the 32 bytes it stands for.
fn bytes_of(written: &str) -> [u8; 32] {
    let bytes: Vec<u8> = written
        .split(':')
        .map(|pair| u8::from_str_radix(pair, 16).unwrap())
        .collect();
    bytes.try_into().unwrap()
}

/// The files of two iOS apps and one Android package signed by two certificates.
fn files() -> AssociationFiles {
    AssociationFiles::new(
        ["ABCDE12345.co.barras.app", "ABCDE12345.co.barras.beta"],
        [
            ("co.barras.app", bytes_of(EXAMPLE)),
            ("co.barras.app", [0xab; 32]),
        ],
    )
}

/// The fixture app, with the association files of [`files`].
fn app() -> HttpApp {
    HttpApp::builder(fixture_metrics())
        .routes(fixture_routes())
        .association_files(files())
        .build()
        .unwrap()
}

#[tokio::test]
async fn each_file_answers_200_as_json_with_the_apps_it_names_and_no_envelope() {
    let client = TestClient::new(&app());
    let fetched = |path| TestRequest::new("GET", path).header("x-request-id", "file-probe-1");

    let apple = client.send(fetched(AssociationFiles::APPLE_PATH)).await;
    let android = client.send(fetched(AssociationFiles::ANDROID_PATH)).await;

    for file in [&apple, &android] {
        assert_eq!(file.status, 200);
        assert_eq!(file.header("content-type"), Some("application/json"));
        assert_eq!(file.header("x-request-id"), Some("file-probe-1"));
    }
    assert_eq!(
        apple.json(),
        json!({
            "webcredentials": {
                "apps": ["ABCDE12345.co.barras.app", "ABCDE12345.co.barras.beta"]
            }
        })
    );
    let both = [EXAMPLE.to_owned(), vec!["AB"; 32].join(":")];
    assert_eq!(
        android.json(),
        json!([{
            "relation": [
                "delegate_permission/common.handle_all_urls",
                "delegate_permission/common.get_login_creds",
            ],
            "target": {
                "namespace": "android_app",
                "package_name": "co.barras.app",
                "sha256_cert_fingerprints": both,
            },
        }])
    );
}

#[tokio::test]
async fn head_answers_the_head_of_get_without_its_body() {
    let client = TestClient::new(&app());

    for path in [AssociationFiles::APPLE_PATH, AssociationFiles::ANDROID_PATH] {
        let head = client.send(TestRequest::new("HEAD", path)).await;
        let get = client.get(path).await;

        assert_eq!(head.status, 200, "{path}");
        assert_eq!(head.header("content-type"), Some("application/json"));
        assert_eq!(head.header("content-length"), get.header("content-length"));
        assert!(head.bytes().is_empty(), "{path}");
        assert!(head.header("x-request-id").is_some(), "{path}");
    }
}

#[tokio::test]
async fn another_method_answers_405_method_not_allowed_as_on_any_route() {
    let client = TestClient::new(&app());

    for path in [AssociationFiles::APPLE_PATH, AssociationFiles::ANDROID_PATH] {
        for method in ["POST", "PUT", "PATCH", "DELETE", "OPTIONS"] {
            let response = client.send(TestRequest::new(method, path)).await;

            assert_error(&response, 405, ApiError::METHOD_NOT_ALLOWED);
            assert_eq!(
                response.header("allow"),
                Some("GET,HEAD"),
                "{method} {path}"
            );
            assert!(response.header("x-request-id").is_some(), "{method} {path}");
        }
    }
}

#[test]
fn neither_file_is_an_operation_of_the_document() {
    let app = app();

    let document: Value = serde_json::from_str(&app.openapi_json().unwrap()).unwrap();

    for path in [AssociationFiles::APPLE_PATH, AssociationFiles::ANDROID_PATH] {
        assert!(!app.openapi().paths.paths.contains_key(path), "{path}");
        assert!(!document.to_string().contains(path), "{path}");
    }
    assert_eq!(metadata_problems(app.openapi()), Vec::<String>::new());
}

#[tokio::test]
async fn the_internal_port_serves_neither_file() {
    let app = app();
    let internal = TestClient::internal(app.internal());

    for path in [AssociationFiles::APPLE_PATH, AssociationFiles::ANDROID_PATH] {
        let response = internal.get(path).await;

        assert_eq!(response.status, 404, "{path}");
    }
}

#[test]
fn an_app_given_the_association_files_twice_is_not_built() {
    let builder = HttpApp::builder(fixture_metrics())
        .association_files(files())
        .association_files(AssociationFiles::none());

    let Err(error) = builder.build() else {
        panic!("an app given the association files twice was built");
    };

    assert_eq!(
        error.problems(),
        ["a second set of association files: the app serves one"]
    );
}
