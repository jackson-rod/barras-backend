//! How the mailer connects, and how long a send may take.

use std::time::Duration;

/// The settings of the mailer: in the binary, the defaults, which the BAR-14 spec sets (§3.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmtpSettings {
    /// How long the TCP connection may take to open: 2 seconds by default.
    pub connect_timeout: Duration,
    /// How long one attempt may take, from the start of its connection to the server's answer to
    /// the message, by which it has succeeded: 10 seconds by default. The QUIT that follows gets
    /// what is left of it. The connection's own timeout bounds no reply, so this one does.
    pub send_deadline: Duration,
    /// A root certificate, in PEM, trusted beside the system's, as a database URL's `sslrootcert`
    /// is: a test's certificate authority. None by default.
    pub extra_root: Option<String>,
}

impl Default for SmtpSettings {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(2),
            send_deadline: Duration::from_secs(10),
            extra_root: None,
        }
    }
}
