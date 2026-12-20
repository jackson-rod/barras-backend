//! A client for a real socket, without reqwest: what the tests of a served app, or of a running
//! binary, and the load test of the dashboard send their requests with (appendix A.6 of the
//! plan; BAR-26 plan S9).

use std::net::SocketAddr;
use std::time::Duration;

use axum::body::{Body, to_bytes};
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::TokioExecutor;
use tokio::time::timeout;

use super::test_client::{TestRequest, TestResponse};

/// How long a request waits for its whole answer: far longer than any route takes, so that only
/// a server that does not answer reaches it.
const ANSWER_LIMIT: Duration = Duration::from_secs(30);

/// Sends requests to the server at one address, over HTTP/1.1. It keeps the connections it
/// opens and sends each request on one that is free, opening another when none is, as an app
/// does.
pub struct HttpClient {
    addr: SocketAddr,
    client: Client<HttpConnector, Body>,
}

impl HttpClient {
    /// A client of the server at `addr`, which connects when it sends.
    pub fn new(addr: SocketAddr) -> Self {
        Self {
            addr,
            client: Client::builder(TokioExecutor::new()).build_http(),
        }
    }

    /// The answer to `request`, read whole. The test fails when the request cannot be sent,
    /// when the answer cannot be read, or when it is not whole within thirty seconds, rather
    /// than wait for ever.
    pub async fn send(&self, request: TestRequest) -> TestResponse {
        let mut request = request.into_http();
        let url = format!("http://{}{}", self.addr, request.uri());
        let named = format!("{} {url}", request.method());
        *request.uri_mut() = url.parse().unwrap();
        let exchange = async {
            let response = self
                .client
                .request(request)
                .await
                .unwrap_or_else(|error| panic!("{named}: {error}"));
            let (parts, body) = response.into_parts();
            let body = to_bytes(Body::new(body), usize::MAX).await.unwrap();
            TestResponse::new(parts, body)
        };
        let limit = ANSWER_LIMIT.as_secs();
        timeout(ANSWER_LIMIT, exchange)
            .await
            .unwrap_or_else(|_| panic!("{named}: no whole answer within {limit} seconds"))
    }
}

/// `GET path` to the server at `addr`, on a connection of its own, its answer read whole, as
/// [`HttpClient::send`] reads it.
pub async fn fetch(addr: SocketAddr, path: &str) -> TestResponse {
    HttpClient::new(addr)
        .send(TestRequest::new("GET", path))
        .await
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;
    use std::sync::{Arc, Mutex};

    use axum::Router;
    use axum::extract::{ConnectInfo, Request};
    use axum::routing::any;
    use tokio::net::TcpListener;
    use tokio::task::yield_now;

    use super::*;

    /// What a server saw of a request: the port it came from, one per connection, and its
    /// method, its path with its query, its `x-fixture` header and its body.
    type Seen = (u16, String);

    /// A server that answers every request `ok`, with what it has seen.
    async fn listening() -> (SocketAddr, Arc<Mutex<Vec<Seen>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let saw = Arc::clone(&seen);
        let answer = move |ConnectInfo(peer): ConnectInfo<SocketAddr>, request: Request| {
            let saw = Arc::clone(&saw);
            async move {
                let (parts, body) = request.into_parts();
                let body = to_bytes(body, usize::MAX).await.unwrap();
                let fixture = parts
                    .headers
                    .get("x-fixture")
                    .map(|value| value.to_str().unwrap());
                let body = String::from_utf8(body.to_vec()).unwrap();
                let (method, uri) = (parts.method, parts.uri);
                let request = format!("{method} {uri} {fixture:?} {body}");
                saw.lock().unwrap().push((peer.port(), request));
                "ok"
            }
        };
        let app = Router::new().fallback(any(answer));
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let service = app.into_make_service_with_connect_info::<SocketAddr>();
        tokio::spawn(async move { axum::serve(listener, service).await });
        (addr, seen)
    }

    #[tokio::test]
    async fn a_client_sends_each_request_whole_and_keeps_its_connection() {
        let (addr, seen) = listening().await;
        let client = HttpClient::new(addr);

        for (method, body) in [("POST", "first"), ("PUT", "second")] {
            let request = TestRequest::new(method, "/goals?page=2")
                .header("x-fixture", "kept")
                .body(body);
            let answer = client.send(request).await;
            assert_eq!((answer.status, answer.bytes()), (200, b"ok".as_slice()));
            // The client takes the connection back in a task of its own: let it run.
            for _ in 0..10 {
                yield_now().await;
            }
        }

        let seen = seen.lock().unwrap();
        let requests: Vec<_> = seen.iter().map(|(_, request)| request.as_str()).collect();
        assert_eq!(
            requests,
            [
                r#"POST /goals?page=2 Some("kept") first"#,
                r#"PUT /goals?page=2 Some("kept") second"#
            ]
        );
        assert_eq!(
            seen[0].0, seen[1].0,
            "each request came on a connection of its own"
        );
    }

    // The paused clock moves on whenever the runtime has nothing else to do, so the wait for an
    // answer that never comes takes no time at all.
    #[tokio::test(start_paused = true)]
    #[should_panic(expected = "no whole answer within 30 seconds")]
    async fn a_server_that_never_answers_fails_the_test_instead_of_hanging_it() {
        // Bound, so the connection is made, and never accepted, so nothing ever answers.
        let silent = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();

        fetch(silent.local_addr().unwrap(), "/health").await;
    }
}
