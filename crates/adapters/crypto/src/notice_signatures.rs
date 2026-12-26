//! `WebhookSignatures`: whether a notice comes from RevenueCat (BAR-53 spec §3.4; BAR-54 plan R9).

use std::fmt;

use barras_billing::domain::errors::BillingError;
use barras_billing::ports::NoticeSignatures;
use ring::hmac;
use thiserror::Error;
use time::{Duration, OffsetDateTime};

/// How far from now, before or after, a notice may have been signed: a notice caught on its way
/// cannot be sent again for ever.
const TOLERANCE: Duration = Duration::minutes(5);

/// The length of an HMAC-SHA-256.
const MAC_BYTES: usize = 32;

/// Checks the header `t=<unix seconds>,v1=<hex>`, whose `v1` is the HMAC-SHA-256 of `<t>.<body>`
/// under the signing secret of the webhook.
pub struct WebhookSignatures {
    key: hmac::Key,
}

/// A signing secret that is empty, under which anybody could sign.
#[derive(Debug, Error, PartialEq, Eq)]
#[error("the signing secret of the webhook is empty")]
pub struct NoSecret;

impl WebhookSignatures {
    /// Signatures made with `secret`, as RevenueCat shows it.
    pub fn new(secret: &str) -> Result<Self, NoSecret> {
        if secret.is_empty() {
            return Err(NoSecret);
        }
        Ok(Self {
            key: hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes()),
        })
    }

    fn accepts(&self, body: &[u8], header: &str, now: OffsetDateTime) -> Option<()> {
        let Header { time, mac } = Header::parse(header)?;
        let signed_at = OffsetDateTime::from_unix_timestamp(time.parse().ok()?).ok()?;
        if (now - signed_at).abs() > TOLERANCE {
            return None;
        }
        let signed = [time.as_bytes(), b".", body].concat();
        // In constant time, so that how long a refusal takes says nothing of the right one.
        hmac::verify(&self.key, &signed, &mac).ok()
    }
}

impl NoticeSignatures for WebhookSignatures {
    fn check(&self, body: &[u8], signature: &str, now: OffsetDateTime) -> Result<(), BillingError> {
        self.accepts(body, signature, now)
            .ok_or(BillingError::NoticeRefused)
    }
}

impl fmt::Debug for WebhookSignatures {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("WebhookSignatures(******)")
    }
}

/// The two parts of the header. The time is kept as it was written, since that text is signed.
struct Header<'a> {
    time: &'a str,
    mac: [u8; MAC_BYTES],
}

impl<'a> Header<'a> {
    /// Each part once; a part of another name, as a later version would add, is passed over.
    fn parse(text: &'a str) -> Option<Self> {
        let (mut time, mut mac) = (None, None);
        for part in text.split(',') {
            let (name, value) = part.trim().split_once('=')?;
            let first = match name {
                "t" => time.replace(value).is_none(),
                "v1" => mac.replace(value).is_none(),
                _ => true,
            };
            if !first {
                return None;
            }
        }
        let time = time.filter(|time| time.bytes().all(|byte| byte.is_ascii_digit()))?;
        Some(Self {
            time,
            mac: bytes_of(mac?)?,
        })
    }
}

/// The bytes that `hex` writes, in either case.
fn bytes_of(hex: &str) -> Option<[u8; MAC_BYTES]> {
    let digit = |byte: &u8| char::from(*byte).to_digit(16);
    let bytes = hex
        .as_bytes()
        .chunks(2)
        .map(|pair| {
            let [high, low] = pair else { return None };
            u8::try_from(digit(high)? * 16 + digit(low)?).ok()
        })
        .collect::<Option<Vec<u8>>>()?;
    bytes.try_into().ok()
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError as _;

    use super::*;

    const SECRET: &str = "whsec_test";
    const BODY: &[u8] = br#"{"event":{"id":"n-1"}}"#;
    const SIGNED_AT: i64 = 1_800_000_000;
    /// What `openssl dgst -sha256 -hmac whsec_test` says of `1800000000.` and `BODY`.
    const MAC: &str = "d9b3e0b419f09fd92f4a9f1685992d283b3d3d21045b9032c40b3fc0fc3572df";

    fn checked(body: &[u8], header: &str, seconds_later: i64) -> Result<(), &'static str> {
        let now = OffsetDateTime::from_unix_timestamp(SIGNED_AT + seconds_later).unwrap();
        WebhookSignatures::new(SECRET)
            .unwrap()
            .check(body, header, now)
            .map_err(|error| error.code())
    }

    fn header() -> String {
        format!("t={SIGNED_AT},v1={MAC}")
    }

    const REFUSED: Result<(), &str> = Err("NOTICE_SIGNATURE_INVALID");

    #[test]
    fn a_notice_signed_with_the_secret_is_taken() {
        assert_eq!(checked(BODY, &header(), 0), Ok(()));
        let spaced = format!("v1={}, t={SIGNED_AT}, v2=later", MAC.to_uppercase());
        assert_eq!(checked(BODY, &spaced, 0), Ok(()));
    }

    #[test]
    fn it_is_taken_for_five_minutes_before_and_after_and_no_longer() {
        for (seconds, taken) in [(300, true), (-300, true), (301, false), (-301, false)] {
            assert_eq!(
                checked(BODY, &header(), seconds).is_ok(),
                taken,
                "{seconds}"
            );
        }
    }

    #[test]
    fn a_changed_body_time_mac_or_secret_is_refused() {
        let another_time = format!("t={},v1={MAC}", SIGNED_AT + 1);
        let another_mac = format!("t={SIGNED_AT},v1={}", "0".repeat(64));

        assert_eq!(checked(b"{}", &header(), 0), REFUSED);
        assert_eq!(checked(BODY, &another_time, 0), REFUSED);
        assert_eq!(checked(BODY, &another_mac, 0), REFUSED);
        let other = WebhookSignatures::new("another").unwrap();
        let now = OffsetDateTime::from_unix_timestamp(SIGNED_AT).unwrap();
        assert!(other.check(BODY, &header(), now).is_err());
    }

    #[test]
    fn a_header_of_another_shape_is_refused() {
        let headers = [
            String::new(),
            MAC.to_owned(),
            format!("t={SIGNED_AT}"),
            format!("v1={MAC}"),
            format!("t=,v1={MAC}"),
            format!("t=+{SIGNED_AT},v1={MAC}"),
            format!("t=99999999999999999999,v1={MAC}"),
            format!("t=999999999999999,v1={MAC}"),
            format!("t={SIGNED_AT},v1={}", &MAC[1..]),
            format!("t={SIGNED_AT},v1={}", &MAC[2..]),
            format!("t={SIGNED_AT},v1=é{}", &MAC[2..]),
            format!("t={SIGNED_AT},t={SIGNED_AT},v1={MAC}"),
            format!("t={SIGNED_AT},v1={MAC},v1={MAC}"),
        ];
        for header in headers {
            assert_eq!(checked(BODY, &header, 0), REFUSED, "{header}");
        }
    }

    #[test]
    fn an_empty_secret_is_refused_and_a_secret_is_never_shown() {
        assert_eq!(WebhookSignatures::new("").unwrap_err(), NoSecret);
        let shown = format!("{:?}", WebhookSignatures::new(SECRET).unwrap());
        assert_eq!(shown, "WebhookSignatures(******)");
    }
}
