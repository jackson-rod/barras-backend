//! The rule a Valkey URL follows: it names its host and port, and nothing in it contests the
//! settings the client gives itself.

use std::fmt;
use std::time::Duration;

use redis::io::tcp::TcpSettings;
use redis::io::tcp::socket2::TcpKeepalive;
use redis::{ConnectionInfo, IntoConnectionInfo, ProtocolVersion};
use url::Url;

/// How long a connection stays silent before the operating system probes it, how far apart its
/// probes go, and how many go unanswered before it gives the connection up: a connection that
/// died without a FIN or a RST then ends within about 25 seconds, and reconnects, rather than
/// waiting for an answer that never comes.
const KEEPALIVE_IDLE: Duration = Duration::from_secs(10);
const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(5);
const KEEPALIVE_PROBES: u32 = 3;

/// On Linux, how long data the server has not acknowledged may wait before the connection ends,
/// which keepalive alone does not bound.
#[cfg(target_os = "linux")]
const USER_TIMEOUT: Duration = Duration::from_secs(25);

/// A Valkey URL that names its host and port, such as `redis://127.0.0.1:6380`, or one with a
/// user and a password, as a deployed server may ask for (spec §5). A `rediss://` one connects
/// over TLS and verifies the server against the system's roots (BAR-12 spec §3.7).
///
/// It holds the password, so its `Debug` shows nothing of it: the URL would print the password,
/// and the driver's settings the user name.
pub struct ValkeyUrl {
    info: ConnectionInfo,
}

impl fmt::Debug for ValkeyUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ValkeyUrl([redacted])")
    }
}

impl ValkeyUrl {
    /// The URL `text`, or the first problem it has: its scheme is `redis`, or `rediss` with TLS;
    /// it names its host and its port; it has no query string, through which the driver would
    /// take settings, such as the protocol, that the client sets itself; it has no fragment; and
    /// the driver can read it.
    pub fn parse(text: &str) -> Result<Self, UrlProblem> {
        let url = Url::parse(text).map_err(|_| UrlProblem::NotAUrl)?;
        if !matches!(url.scheme(), "redis" | "rediss") {
            return Err(UrlProblem::NotRedis);
        }
        if url.host_str().is_none_or(str::is_empty) {
            return Err(UrlProblem::NoHost);
        }
        if url.port().is_none() {
            return Err(UrlProblem::NoPort);
        }
        // An empty one too: no setting of the client comes from the URL.
        if url.query().is_some() {
            return Err(UrlProblem::QueryString);
        }
        // The driver reads `#insecure` as leave the server's certificate unchecked; no other
        // fragment means anything, so none, an empty one included, is let through.
        if url.fragment().is_some() {
            return Err(UrlProblem::Fragment);
        }
        let info = url
            .into_connection_info()
            .map_err(|_| UrlProblem::Unreadable)?;
        // RESP3 carries the pushes of pub/sub on the connection the commands use, which the
        // connection manager needs to resubscribe on its own (plan, appendix A.1). Set here, since
        // the URL may not say it.
        let settings = info
            .redis_settings()
            .clone()
            .set_protocol(ProtocolVersion::RESP3);
        Ok(Self {
            info: info
                .set_redis_settings(settings)
                .set_tcp_settings(tcp_settings()),
        })
    }

    /// The settings every connection of the client starts from.
    pub(crate) fn connection_info(&self) -> ConnectionInfo {
        self.info.clone()
    }
}

/// The settings of each connection's socket: keepalive, and on Linux a time limit on data the
/// server has not acknowledged.
fn tcp_settings() -> TcpSettings {
    let keepalive = TcpKeepalive::new()
        .with_time(KEEPALIVE_IDLE)
        .with_interval(KEEPALIVE_INTERVAL)
        .with_retries(KEEPALIVE_PROBES);
    let settings = TcpSettings::default().set_keepalive(keepalive);
    #[cfg(target_os = "linux")]
    let settings = settings.set_user_timeout(USER_TIMEOUT);
    settings
}

/// Why a text is not a Valkey URL: one sentence of a fixed set, which never quotes the text,
/// since a URL may hold a password.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UrlProblem {
    /// It is not a URL at all.
    NotAUrl,
    /// Its scheme is neither `redis` nor `rediss`.
    NotRedis,
    /// It names no host.
    NoHost,
    /// It names no port.
    NoPort,
    /// It has a query string, through which the driver would take settings, such as the
    /// protocol, that the client sets itself.
    QueryString,
    /// It has a fragment, through which the driver would take a setting, leaving the server's
    /// certificate unchecked.
    Fragment,
    /// It follows the rule, but the driver cannot read it, as with a database that is not a
    /// number or a password that decodes to something other than UTF-8.
    Unreadable,
}

impl fmt::Display for UrlProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotAUrl => "it is not a URL",
            Self::NotRedis => "its scheme is neither redis nor rediss",
            Self::NoHost => "it names no host",
            Self::NoPort => "it names no port",
            Self::QueryString => "it has a query string",
            Self::Fragment => "it has a fragment",
            Self::Unreadable => "the driver cannot read it",
        })
    }
}

impl std::error::Error for UrlProblem {}

#[cfg(test)]
mod tests {
    use redis::ConnectionAddr;

    use super::*;

    /// What a URL may hold, and no problem may show.
    const PASSWORD: &str = "hunter2-secret";

    fn problem(text: &str) -> UrlProblem {
        ValkeyUrl::parse(text).err().unwrap()
    }

    #[test]
    fn a_url_with_a_host_and_a_port_connects_there_with_resp3() {
        let url = ValkeyUrl::parse("redis://127.0.0.1:6380").unwrap();

        let info = url.connection_info();
        assert_eq!(
            info.addr(),
            &ConnectionAddr::Tcp("127.0.0.1".to_owned(), 6380)
        );
        assert_eq!(info.redis_settings().protocol(), ProtocolVersion::RESP3);
        assert_eq!(info.redis_settings().password(), None);
        assert_eq!(info.redis_settings().db(), 0);
    }

    #[test]
    fn each_connection_keeps_itself_alive() {
        let url = ValkeyUrl::parse("redis://127.0.0.1:6380").unwrap();

        let tcp = url.connection_info().tcp_settings().clone();

        assert!(tcp.keepalive().is_some());
        #[cfg(target_os = "linux")]
        assert_eq!(tcp.user_timeout(), Some(Duration::from_secs(25)));
    }

    #[test]
    fn a_user_a_password_and_a_database_reach_the_driver() {
        let url =
            ValkeyUrl::parse(&format!("redis://barras:{PASSWORD}@valkey.example:6379/2")).unwrap();

        let info = url.connection_info();
        assert_eq!(
            info.addr(),
            &ConnectionAddr::Tcp("valkey.example".to_owned(), 6379)
        );
        assert_eq!(info.redis_settings().username(), Some("barras"));
        assert_eq!(info.redis_settings().password(), Some(PASSWORD));
        assert_eq!(info.redis_settings().db(), 2);
        assert_eq!(info.redis_settings().protocol(), ProtocolVersion::RESP3);
    }

    #[test]
    fn a_rediss_url_connects_over_tls_verified_against_the_systems_roots() {
        let url =
            ValkeyUrl::parse(&format!("rediss://barras:{PASSWORD}@valkey.example:6380/1")).unwrap();

        let info = url.connection_info();
        // No parameters of its own: the client trusts the system's roots alone.
        assert!(
            matches!(
                info.addr(),
                ConnectionAddr::TcpTls { host, port: 6380, insecure: false, tls_params: None }
                    if host == "valkey.example"
            ),
            "{:?}",
            info.addr()
        );
        assert_eq!(info.redis_settings().username(), Some("barras"));
        assert_eq!(info.redis_settings().password(), Some(PASSWORD));
        assert_eq!(info.redis_settings().db(), 1);
        assert_eq!(info.redis_settings().protocol(), ProtocolVersion::RESP3);
        assert!(info.tcp_settings().keepalive().is_some());
    }

    #[test]
    fn debug_shows_nothing_of_the_url() {
        for text in [
            format!("redis://barras:{PASSWORD}@valkey.example:6379"),
            format!("rediss://barras:{PASSWORD}@valkey.example:6380"),
        ] {
            let shown = format!("{:?}", ValkeyUrl::parse(&text).unwrap());

            assert_eq!(shown, "ValkeyUrl([redacted])");
        }
    }

    #[test]
    fn an_ipv6_address_in_brackets_is_a_host() {
        let url = ValkeyUrl::parse("redis://[::1]:6380").unwrap();

        assert_eq!(
            url.connection_info().addr(),
            &ConnectionAddr::Tcp("::1".to_owned(), 6380)
        );
    }

    #[test]
    fn each_problem_is_found() {
        for (text, expected) in [
            ("not a url", UrlProblem::NotAUrl),
            ("valkey://127.0.0.1:6380", UrlProblem::NotRedis),
            ("valkeys://127.0.0.1:6380", UrlProblem::NotRedis),
            ("http://127.0.0.1:6380", UrlProblem::NotRedis),
            ("redis://:6380", UrlProblem::NotAUrl),
            ("redis:///0", UrlProblem::NoHost),
            ("redis://127.0.0.1", UrlProblem::NoPort),
            (
                "redis://127.0.0.1:6380?protocol=resp2",
                UrlProblem::QueryString,
            ),
            ("redis://127.0.0.1:6380/?", UrlProblem::QueryString),
            // The driver reads this one as leave the server's certificate unchecked.
            ("rediss://127.0.0.1:6380#insecure", UrlProblem::Fragment),
            ("rediss://127.0.0.1:6380/#insecure", UrlProblem::Fragment),
            ("rediss://127.0.0.1:6380#", UrlProblem::Fragment),
            ("rediss://127.0.0.1:6380#secure", UrlProblem::Fragment),
            ("redis://127.0.0.1:6380#insecure", UrlProblem::Fragment),
            ("redis://127.0.0.1:6380#", UrlProblem::Fragment),
            ("redis://127.0.0.1:6380/zero", UrlProblem::Unreadable),
            ("redis://0.0.0.0:6380", UrlProblem::Unreadable),
            ("redis://:%FF@127.0.0.1:6380", UrlProblem::Unreadable),
        ] {
            assert_eq!(problem(text), expected, "{text}");
        }
    }

    #[test]
    fn each_problem_is_a_fixed_sentence() {
        for (problem, sentence) in [
            (UrlProblem::NotAUrl, "it is not a URL"),
            (
                UrlProblem::NotRedis,
                "its scheme is neither redis nor rediss",
            ),
            (UrlProblem::NoHost, "it names no host"),
            (UrlProblem::NoPort, "it names no port"),
            (UrlProblem::QueryString, "it has a query string"),
            (UrlProblem::Fragment, "it has a fragment"),
            (UrlProblem::Unreadable, "the driver cannot read it"),
        ] {
            assert_eq!(problem.to_string(), sentence);
        }
    }

    #[test]
    fn no_problem_shows_the_url() {
        for text in [
            format!("valkeys://:{PASSWORD}@127.0.0.1:6380"),
            format!("rediss://:{PASSWORD}@127.0.0.1:6380#{PASSWORD}"),
            format!("redis://:{PASSWORD}@127.0.0.1"),
            format!("redis://:{PASSWORD}@127.0.0.1:6380?{PASSWORD}"),
            format!("redis://:{PASSWORD}@127.0.0.1:6380/{PASSWORD}"),
        ] {
            let problem = problem(&text);

            for shown in [problem.to_string(), format!("{problem:?}")] {
                assert!(!shown.contains(PASSWORD), "{shown}");
            }
        }
    }
}
