//! A source that answers from a recording, for the contract tests of the providers.

use std::collections::BTreeMap;
use std::fs;
use std::net::{Ipv4Addr, TcpListener};
use std::path::Path;
use std::time::Duration;

use serde::Deserialize;
use wiremock::http::Method;
use wiremock::matchers::any;
use wiremock::{Match, Mock, MockServer, Request, ResponseTemplate};

/// A source that answers from a recording, for a provider's contract tests (BAR-6 spec §4.4): a
/// wiremock server on a port of `127.0.0.1` that the system picks.
///
/// Each exchange of the recording answers one request, the first that matches it; exchanges that
/// match the same request answer it in the recording's order, as a source answers a request made
/// again. A request that no exchange is left for is answered 404, and fails the test when the
/// source is dropped, as an exchange that no request asked for does.
#[derive(Debug)]
pub struct RecordedSource {
    server: MockServer,
}

impl RecordedSource {
    /// Serves the recording at `recording`, a JSON file:
    ///
    /// ```json
    /// {
    ///   "origin": "Captured from https://api.example.com/v1/items?page=1 on 2026-12-08.",
    ///   "exchanges": [
    ///     {
    ///       "request": { "method": "GET", "path": "/v1/items", "query": "page=1" },
    ///       "response": {
    ///         "status": 200,
    ///         "headers": { "content-type": "application/json" },
    ///         "body": "items.json",
    ///         "delayMs": 0
    ///       }
    ///     }
    ///   ]
    /// }
    /// ```
    ///
    /// - `origin` says where the exchanges come from: the source's URL and the date of the
    ///   capture, or that they were written by hand. A recording without one is refused.
    /// - A request matches an exchange when its method, its path and its query, as sent, are the
    ///   recorded ones; without `query`, a request with none.
    /// - `body` names a file beside the recording, sent as it is; without it, the answer has no
    ///   body. `headers` and `delayMs`, which holds the answer back as a slow source would, may be
    ///   left out.
    ///
    /// Panics when the recording or a body cannot be read.
    pub async fn start(recording: impl AsRef<Path>) -> Self {
        let path = recording.as_ref();
        let text = fs::read_to_string(path)
            .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
        let recording: Recording = serde_json::from_str(&text)
            .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
        assert!(
            !recording.origin.trim().is_empty(),
            "the recording {} holds no origin: say where its exchanges come from",
            path.display()
        );
        let folder = path.parent().unwrap_or(Path::new("."));

        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .unwrap_or_else(|error| panic!("cannot find a free port of 127.0.0.1: {error}"));
        let server = MockServer::builder().listener(listener).start().await;
        for (number, exchange) in recording.exchanges.into_iter().enumerate() {
            let name = format!(
                "exchange {} of {}: {} {}",
                number + 1,
                path.display(),
                exchange.request.method,
                exchange.request.target()
            );
            Mock::given(exchange.request.matcher(path))
                .respond_with(exchange.response.template(folder))
                .up_to_n_times(1)
                .expect(1)
                .named(name)
                .mount(&server)
                .await;
        }
        // Last of all, any request that no exchange is left for, which must never come.
        Mock::given(any())
            .respond_with(ResponseTemplate::new(404))
            .with_priority(u8::MAX)
            .expect(0)
            .named(format!(
                "a request that {} holds no exchange for",
                path.display()
            ))
            .mount(&server)
            .await;
        Self { server }
    }

    /// The source's base URL, as `http://127.0.0.1:<port>`.
    pub fn url(&self) -> String {
        self.server.uri()
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Recording {
    origin: String,
    exchanges: Vec<Exchange>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Exchange {
    request: RecordedRequest,
    response: RecordedResponse,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RecordedRequest {
    method: String,
    path: String,
    query: Option<String>,
}

impl RecordedRequest {
    /// The path and the query, as a request line holds them.
    fn target(&self) -> String {
        match &self.query {
            Some(query) => format!("{}?{query}", self.path),
            None => self.path.clone(),
        }
    }

    fn matcher(&self, recording: &Path) -> Exactly {
        let method = self.method.parse().unwrap_or_else(|error| {
            panic!(
                "{} records the method `{}`, which is none: {error}",
                recording.display(),
                self.method
            )
        });
        Exactly {
            method,
            path: self.path.clone(),
            query: self.query.clone(),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RecordedResponse {
    status: u16,
    #[serde(default)]
    headers: BTreeMap<String, String>,
    body: Option<String>,
    delay_ms: Option<u64>,
}

impl RecordedResponse {
    /// The answer, its body read from the file it names in `folder`.
    fn template(&self, folder: &Path) -> ResponseTemplate {
        let body = self.body.as_ref().map_or_else(Vec::new, |name| {
            let file = folder.join(name);
            fs::read(&file)
                .unwrap_or_else(|error| panic!("cannot read {}: {error}", file.display()))
        });
        let mut template = ResponseTemplate::new(self.status).set_body_bytes(body);
        for (name, value) in &self.headers {
            template = template.insert_header(name.as_str(), value.as_str());
        }
        if let Some(delay) = self.delay_ms {
            template = template.set_delay(Duration::from_millis(delay));
        }
        template
    }
}

/// Matches a request with exactly this method, this path and this query, or no query.
#[derive(Debug)]
struct Exactly {
    method: Method,
    path: String,
    query: Option<String>,
}

impl Match for Exactly {
    fn matches(&self, request: &Request) -> bool {
        request.method == self.method
            && request.url.path() == self.path
            && request.url.query() == self.query.as_deref()
    }
}
