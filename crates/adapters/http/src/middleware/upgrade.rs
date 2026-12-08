//! A request that carries an `Upgrade` header loses `Accept-Encoding` before the compression
//! layer reads it (plan, refinement 2). The answer to an upgrade is a 101, which has no body to
//! encode, and when that header refuses every encoding, tower-http 0.7.1 turns the 101 into a
//! 406 after the handler has run, and hyper still upgrades the connection: a session would run
//! behind an answer the stack logged and counted as a refusal.
//!
//! The test is hyper's own, not the websocket handshake's: hyper 1.12 sets up an upgrade for
//! every request with an `Upgrade` header, whatever its value, and axum 0.8.9's extractor takes
//! any first `Connection` value that holds `upgrade`, as `Upgraded` and `x-upgrade` do. A
//! narrower test would leave requests that still upgrade behind a 406.

use axum::http::Request;
use axum::http::header::{ACCEPT_ENCODING, UPGRADE};

/// `request` without `Accept-Encoding` when it carries an `Upgrade` header; as it came
/// otherwise.
pub(super) fn drop_accept_encoding_of_upgrades<B>(mut request: Request<B>) -> Request<B> {
    if request.headers().contains_key(UPGRADE) {
        request.headers_mut().remove(ACCEPT_ENCODING);
    }
    request
}

#[cfg(test)]
mod tests {
    use axum::http::{HeaderMap, HeaderName, HeaderValue};

    use super::*;

    /// A map of the headers `lines`, each a name and its value, in order.
    fn headers(lines: &[(&str, &[u8])]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for &(name, value) in lines {
            let name = HeaderName::from_bytes(name.as_bytes()).unwrap();
            headers.append(name, HeaderValue::from_bytes(value).unwrap());
        }
        headers
    }

    /// Whether a request with the headers `lines` and an `Accept-Encoding` that refuses every
    /// encoding reaches compression without that header.
    fn loses_its_accept_encoding(lines: &[(&str, &[u8])]) -> bool {
        let mut request = Request::new(());
        *request.headers_mut() = headers(lines);
        let refusal = HeaderValue::from_static("identity;q=0");
        request.headers_mut().append(ACCEPT_ENCODING, refusal);

        let request = drop_accept_encoding_of_upgrades(request);

        !request.headers().contains_key(ACCEPT_ENCODING)
    }

    // hyper 1.12 sets up an upgrade for every request with an `Upgrade` header, and axum 0.8.9's
    // extractor takes any first `Connection` value that holds `upgrade`, as `upgraded` does.
    #[test]
    fn a_request_with_an_upgrade_header_loses_its_accept_encoding_whatever_its_values() {
        let asking: [&[(&str, &[u8])]; 11] = [
            &[("connection", b"upgrade"), ("upgrade", b"websocket")],
            &[("connection", b"Upgrade"), ("upgrade", b"WebSocket")],
            &[("connection", b"upgraded"), ("upgrade", b"websocket")],
            &[
                ("connection", b"Upgraded, close"),
                ("upgrade", b"websocket"),
            ],
            &[
                ("connection", b"keep-alive upgrade, close"),
                ("upgrade", b"websocket"),
            ],
            &[
                ("connection", b"close, x-upgrade"),
                ("upgrade", b"websocket"),
            ],
            &[("connection", b"keep-alive"), ("upgrade", b"websocket")],
            &[("upgrade", b"websocket")],
            &[("connection", b"upgrade"), ("upgrade", b"h2c")],
            &[("upgrade", b"")],
            &[("connection", b"upgrade\xff"), ("upgrade", b"\xff")],
        ];
        for lines in asking {
            assert!(loses_its_accept_encoding(lines), "{:?}", headers(lines));
        }
    }

    #[test]
    fn a_request_without_an_upgrade_header_keeps_its_accept_encoding() {
        let other: [&[(&str, &[u8])]; 3] = [
            &[],
            &[("connection", b"upgrade")],
            &[
                ("connection", b"keep-alive, Upgrade"),
                ("sec-websocket-version", b"13"),
            ],
        ];
        for lines in other {
            assert!(!loses_its_accept_encoding(lines), "{:?}", headers(lines));
        }
    }

    #[test]
    fn an_upgrade_loses_every_accept_encoding_and_nothing_else() {
        let encodings: [(&str, &[u8]); 2] = [
            ("accept-encoding", b"identity;q=0"),
            ("accept-encoding", b"*;q=0"),
        ];
        let upgrade = [
            ("connection", b"upgrade".as_slice()),
            ("upgrade", b"websocket"),
        ];
        let mut request = Request::new(());
        *request.headers_mut() = headers(&[&upgrade[..], &encodings[..]].concat());
        let mut plain = Request::new(());
        *plain.headers_mut() = headers(&encodings);

        let request = drop_accept_encoding_of_upgrades(request);
        let plain = drop_accept_encoding_of_upgrades(plain);

        assert!(!request.headers().contains_key(ACCEPT_ENCODING));
        assert_eq!(request.headers().len(), 2, "{:?}", request.headers());
        assert_eq!(plain.headers().get_all(ACCEPT_ENCODING).iter().count(), 2);
    }
}
