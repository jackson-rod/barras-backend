//! The client's address behind proxies (BAR-12 spec §3.5). Behind a load balancer every peer is
//! the load balancer, so the limit on upgrades would count every user as one. Each proxy in front
//! of the public port appends the address it saw to `X-Forwarded-For`, so with `n` of them the
//! client is the `n`-th entry from the right: a client can write entries on the left, but never
//! the ones a trusted proxy appends after them.
//!
//! The layer puts the client's address where the peer's was, `ConnectInfo<SocketAddr>`, so that a
//! handler that reads its peer, as the realtime gateway does, reads the client.

use std::net::{IpAddr, SocketAddr};

use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, HeaderName, Request};

const X_FORWARDED_FOR: HeaderName = HeaderName::from_static("x-forwarded-for");

/// How many proxies in front of the public port append the address they saw to
/// `X-Forwarded-For`: from 0 to [`ProxyHops::MOST`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProxyHops(u8);

impl ProxyHops {
    /// No proxy: the header is ignored, and the peer is the client.
    pub const NONE: Self = Self(0);

    /// No deployment puts a longer chain of proxies in front of the public port, so a larger
    /// number is a mistake, which would count every client as the load balancer.
    pub const MOST: u8 = 8;

    /// `hops`, or `None` above [`ProxyHops::MOST`].
    pub fn new(hops: u8) -> Option<Self> {
        (hops <= Self::MOST).then_some(Self(hops))
    }

    /// The number of proxies.
    pub fn get(self) -> u8 {
        self.0
    }
}

/// What a layer does to each request with `hops` proxies in front: hands the client's address in
/// place of the peer's, as `ConnectInfo<SocketAddr>`.
pub(super) fn with_client_address<B>(hops: ProxyHops) -> impl Fn(Request<B>) -> Request<B> + Clone {
    move |mut request| {
        if let Some(&ConnectInfo(peer)) = request.extensions().get::<ConnectInfo<SocketAddr>>() {
            let client = client_address(peer, request.headers(), hops);
            request.extensions_mut().insert(ConnectInfo(client));
        }
        request
    }
}

/// The address of the client whose request came from `peer` with `headers`, `hops` proxies in
/// front: the `hops`-th entry of `X-Forwarded-For` from the right, with port 0, every such header
/// read in order as one list. `peer` itself with no hop, or when that entry is missing or is not
/// an address alone: only the load balancer's own health checks come without it.
fn client_address(peer: SocketAddr, headers: &HeaderMap, hops: ProxyHops) -> SocketAddr {
    let Some(from_the_right) = usize::from(hops.get()).checked_sub(1) else {
        return peer;
    };
    headers
        .get_all(X_FORWARDED_FOR)
        .iter()
        .rev()
        // Bytes, not text: an entry that is not UTF-8 then spoils no other entry of its header.
        .flat_map(|value| value.as_bytes().rsplit(|&byte| byte == b','))
        .nth(from_the_right)
        .and_then(address)
        .map_or(peer, |ip| SocketAddr::new(ip, 0))
}

/// The address `entry` holds alone, spaces and tabs around it aside: never with a port, brackets
/// or a zone.
fn address(entry: &[u8]) -> Option<IpAddr> {
    std::str::from_utf8(entry.trim_ascii()).ok()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;

    use super::*;

    /// The load balancer, as the public port sees it.
    const PEER: &str = "10.0.1.20:41234";

    fn hops(hops: u8) -> ProxyHops {
        ProxyHops::new(hops).unwrap()
    }

    /// A map of one `X-Forwarded-For` header for each of `values`, in order.
    fn forwarded_for(values: &[&[u8]]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for value in values {
            let value = HeaderValue::from_bytes(value).unwrap();
            headers.append(X_FORWARDED_FOR, value);
        }
        headers
    }

    /// The client's address that a request from [`PEER`] with the `X-Forwarded-For` headers
    /// `values` counts as, `n` proxies in front, written as a socket address.
    fn client(n: u8, values: &[&[u8]]) -> String {
        let peer = PEER.parse().unwrap();
        client_address(peer, &forwarded_for(values), hops(n)).to_string()
    }

    #[test]
    fn from_zero_to_eight_hops_are_taken_and_nine_are_refused() {
        assert_eq!(ProxyHops::NONE.get(), 0);
        for n in 0..=8 {
            assert_eq!(ProxyHops::new(n).map(ProxyHops::get), Some(n));
        }
        assert_eq!(ProxyHops::new(9), None);
        assert_eq!(ProxyHops::new(u8::MAX), None);
    }

    #[test]
    fn with_no_hop_the_header_is_ignored_and_the_peer_kept_with_its_port() {
        assert_eq!(client(0, &[b"203.0.113.7"]), PEER);
        assert_eq!(client(0, &[]), PEER);
    }

    #[test]
    fn one_hop_takes_the_rightmost_entry_with_port_0() {
        assert_eq!(client(1, &[b"203.0.113.7"]), "203.0.113.7:0");
        assert_eq!(client(1, &[b"198.51.100.1, 203.0.113.7"]), "203.0.113.7:0");
    }

    #[test]
    fn two_hops_take_the_second_entry_from_the_right() {
        let list: &[u8] = b"198.51.100.1, 203.0.113.7, 10.0.0.5";

        assert_eq!(client(2, &[list]), "203.0.113.7:0");
    }

    #[test]
    fn as_many_hops_as_entries_take_the_leftmost() {
        let list: &[u8] = b"203.0.113.7, 10.0.0.5, 10.0.0.6";

        assert_eq!(client(3, &[list]), "203.0.113.7:0");
    }

    #[test]
    fn several_headers_are_read_in_order_as_one_list() {
        let values: &[&[u8]] = &[b"198.51.100.1, 203.0.113.7", b"10.0.0.5"];

        assert_eq!(client(1, values), "10.0.0.5:0");
        assert_eq!(client(2, values), "203.0.113.7:0");
        assert_eq!(client(3, values), "198.51.100.1:0");
    }

    // A client writes what it likes on the left; the proxies append on the right.
    #[test]
    fn entries_a_client_wrote_on_the_left_are_ignored() {
        let spoofed: &[&[u8]] = &[b"1.1.1.1, not an address", b"2.2.2.2, 203.0.113.7"];

        assert_eq!(client(1, spoofed), "203.0.113.7:0");
    }

    #[test]
    fn a_list_shorter_than_the_hops_falls_back_to_the_peer() {
        assert_eq!(client(2, &[b"203.0.113.7"]), PEER);
        assert_eq!(client(4, &[b"203.0.113.7, 10.0.0.5", b"10.0.0.6"]), PEER);
        assert_eq!(client(1, &[]), PEER);
    }

    #[test]
    fn an_entry_that_is_not_an_address_alone_falls_back_to_the_peer() {
        let refused: [&[u8]; 11] = [
            b"garbage",
            b"203.0.113.7:8080",
            b"[2001:db8::1]",
            b"[2001:db8::1]:443",
            b"fe80::1%eth0",
            b"203.0.113",
            b"barras.example",
            b"",
            b"203.0.113.7,",
            b"unknown",
            b"\xff\xfe",
        ];
        for value in refused {
            assert_eq!(client(1, &[value]), PEER, "{:?}", value.escape_ascii());
        }
    }

    // An empty entry holds its place in the list: counting past it would take another entry.
    #[test]
    fn an_empty_entry_counts_as_an_entry() {
        assert_eq!(client(2, &[b"203.0.113.7,,10.0.0.5"]), PEER);
        assert_eq!(client(3, &[b"203.0.113.7,,10.0.0.5"]), "203.0.113.7:0");
    }

    #[test]
    fn an_entry_that_is_not_utf8_elsewhere_in_the_list_changes_nothing() {
        let values: &[&[u8]] = &[b"\xff\xfe, 203.0.113.7"];

        assert_eq!(client(1, values), "203.0.113.7:0");
    }

    #[test]
    fn ipv6_entries_are_taken() {
        assert_eq!(client(1, &[b"2001:db8::7"]), "[2001:db8::7]:0");
        assert_eq!(
            client(2, &[b"2001:db8::7, ::ffff:10.0.0.5"]),
            "[2001:db8::7]:0"
        );
        assert_eq!(
            client(1, &[b"::ffff:203.0.113.7"]),
            "[::ffff:203.0.113.7]:0"
        );
    }

    #[test]
    fn spaces_and_tabs_around_an_entry_are_ignored() {
        assert_eq!(
            client(1, &[b"198.51.100.1 ,\t 203.0.113.7 "]),
            "203.0.113.7:0"
        );
        assert_eq!(
            client(2, &[b"  198.51.100.1\t,203.0.113.7"]),
            "198.51.100.1:0"
        );
    }

    /// `request` once the layer of `n` hops has handled it.
    fn handled(n: u8, request: Request<()>) -> Request<()> {
        with_client_address(hops(n))(request)
    }

    fn handed(request: &Request<()>) -> Option<String> {
        request
            .extensions()
            .get::<ConnectInfo<SocketAddr>>()
            .map(|ConnectInfo(address)| address.to_string())
    }

    #[test]
    fn the_layer_hands_the_client_s_address_in_place_of_the_peer_s() {
        let mut request = Request::new(());
        request
            .extensions_mut()
            .insert(ConnectInfo::<SocketAddr>(PEER.parse().unwrap()));
        *request.headers_mut() = forwarded_for(&[b"198.51.100.1, 203.0.113.7"]);

        let request = handled(1, request);

        assert_eq!(handed(&request).as_deref(), Some("203.0.113.7:0"));
        assert_eq!(request.headers().get_all(X_FORWARDED_FOR).iter().count(), 1);
    }

    // Without the server's peer the request is not the layer's to complete: a handler that reads
    // it answers as it would without the layer.
    #[test]
    fn the_layer_leaves_a_request_without_a_peer_as_it_came() {
        let mut request = Request::new(());
        *request.headers_mut() = forwarded_for(&[b"203.0.113.7"]);

        let request = handled(1, request);

        assert_eq!(handed(&request), None);
    }
}
