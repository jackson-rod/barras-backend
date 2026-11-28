//! A request that asks for a websocket upgrade loses `Accept-Encoding` before the compression
//! layer reads it (plan, refinement 2). Its answer is a 101, which has no body to encode, and
//! when that header refuses every encoding, tower-http 0.7.1 turns the 101 into a 406 after the
//! handler has run, and hyper still upgrades the connection: the gateway would start a session
//! on a socket the client has given up.

use axum::http::header::{ACCEPT_ENCODING, CONNECTION, UPGRADE};
use axum::http::{HeaderMap, HeaderName, Request};

/// `request` without `Accept-Encoding` when it asks for a websocket upgrade; as it came
/// otherwise.
pub(super) fn drop_accept_encoding_of_upgrades<B>(mut request: Request<B>) -> Request<B> {
    if asks_for_websocket(request.headers()) {
        request.headers_mut().remove(ACCEPT_ENCODING);
    }
    request
}

/// Whether `headers` ask for a websocket upgrade: `Connection` lists `upgrade` and `Upgrade`
/// lists `websocket`, in any case (RFC 6455 §4.2.1).
fn asks_for_websocket(headers: &HeaderMap) -> bool {
    lists(headers, &CONNECTION, "upgrade") && lists(headers, &UPGRADE, "websocket")
}

/// Whether a header `name` of `headers` lists `token` among its comma-separated values, in any
/// case.
fn lists(headers: &HeaderMap, name: &HeaderName, token: &str) -> bool {
    headers.get_all(name).iter().any(|value| {
        value
            .as_bytes()
            .split(|&byte| byte == b',')
            .any(|listed| listed.trim_ascii().eq_ignore_ascii_case(token.as_bytes()))
    })
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;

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

    #[test]
    fn an_upgrade_to_websocket_is_asked_for_in_any_case_among_other_tokens() {
        let asking: [&[(&str, &[u8])]; 5] = [
            &[("connection", b"upgrade"), ("upgrade", b"websocket")],
            &[("connection", b"Upgrade"), ("upgrade", b"WebSocket")],
            &[
                ("connection", b"keep-alive, Upgrade"),
                ("upgrade", b"websocket"),
            ],
            &[
                ("connection", b" UPGRADE ,close"),
                ("upgrade", b"h2c, websocket"),
            ],
            &[
                ("connection", b"keep-alive"),
                ("connection", b"upgrade"),
                ("upgrade", b"websocket"),
            ],
        ];
        for lines in asking {
            assert!(asks_for_websocket(&headers(lines)), "{lines:?}");
        }
    }

    #[test]
    fn anything_else_asks_for_no_websocket_upgrade() {
        let other: [&[(&str, &[u8])]; 7] = [
            &[],
            &[("connection", b"upgrade")],
            &[("upgrade", b"websocket")],
            &[("connection", b"keep-alive"), ("upgrade", b"websocket")],
            &[("connection", b"upgrade"), ("upgrade", b"h2c")],
            &[("connection", b"upgraded"), ("upgrade", b"websocket")],
            &[("connection", b"upgrade\xff"), ("upgrade", b"websocket")],
        ];
        for lines in other {
            assert!(!asks_for_websocket(&headers(lines)), "{lines:?}");
        }
    }

    #[test]
    fn only_a_websocket_upgrade_loses_its_accept_encoding() {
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
