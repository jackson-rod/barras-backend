//! The frames a client sends (spec §6.2 to §6.4): JSON objects keyed on `type`, read with
//! serde's internal tag, whose errors name the frame's type (plan, appendix A.6).

use std::fmt;

use serde::Deserialize;
use thiserror::Error;
use utoipa::ToSchema;

/// A frame a client sends, keyed on `type`. A member a frame does not know is ignored, so that
/// an app newer than the server still talks to it.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ClientFrame {
    /// The first frame, within 5 seconds of the upgrade, and each re-authentication before the
    /// token expires, with a token of the same user.
    #[serde(rename_all = "camelCase")]
    Auth {
        /// The access token. It is never logged, echoed or kept once it is verified.
        #[schema(value_type = String)]
        token: AccessToken,
        /// On the first frame, the `id` of the last `UserEvent` the client received, to resume
        /// after it: only a user event's id resumes, and any other is answered `resync`. Ignored
        /// on a re-authentication.
        last_event_id: Option<String>,
    },
    /// Joins channels: `market:{symbol}`, at most 50 of them, and `trends`.
    Subscribe { channels: Vec<String> },
    /// Leaves channels.
    Unsubscribe { channels: Vec<String> },
}

impl ClientFrame {
    /// The frame `text` holds, or why it holds none.
    pub fn read(text: &str) -> Result<Self, MalformedFrame> {
        serde_json::from_str(text).map_err(|error| {
            if error.is_data() {
                MalformedFrame::NotAFrame
            } else {
                MalformedFrame::NotJson
            }
        })
    }
}

/// An access token as a client sent it: its `Debug` shows none of it, and only
/// [`expose`](Self::expose) reaches it, for the verifier.
#[derive(Deserialize)]
#[serde(transparent)]
pub struct AccessToken(String);

impl AccessToken {
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for AccessToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AccessToken([redacted])")
    }
}

/// Why a client's frame could not be read. The sentence is fixed: the frame may hold a token, so
/// nothing of it is quoted, to the client or to the log (spec §6.8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum MalformedFrame {
    /// A binary frame: every frame is JSON text.
    #[error("a binary frame")]
    NotText,
    /// A text frame that is not JSON.
    #[error("a text frame that is not JSON")]
    NotJson,
    /// JSON that is no frame: not an object, an unknown `type`, or a member missing or of the
    /// wrong type.
    #[error("JSON that is not a frame")]
    NotAFrame,
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "eyJhbGciOiJFZERTQSJ9.e30.c2lnbmF0dXJl";

    #[test]
    fn an_auth_frame_reads_its_token_and_its_last_event_id() {
        let text = format!(r#"{{"type":"auth","token":"{TOKEN}","lastEventId":"17-0"}}"#);

        let frame = ClientFrame::read(&text).unwrap();

        let ClientFrame::Auth {
            token,
            last_event_id,
        } = frame
        else {
            panic!("not an auth frame: {frame:?}");
        };
        assert_eq!(token.expose(), TOKEN);
        assert_eq!(last_event_id.as_deref(), Some("17-0"));
    }

    #[test]
    fn an_auth_frame_needs_no_last_event_id() {
        for text in [
            r#"{"type":"auth","token":"t"}"#,
            r#"{"type":"auth","token":"t","lastEventId":null}"#,
        ] {
            let frame = ClientFrame::read(text).unwrap();

            assert!(
                matches!(
                    &frame,
                    ClientFrame::Auth {
                        last_event_id: None,
                        ..
                    }
                ),
                "{text}: {frame:?}"
            );
        }
    }

    #[test]
    fn subscribe_and_unsubscribe_read_their_channels_as_given() {
        let subscribe =
            ClientFrame::read(r#"{"type":"subscribe","channels":["market:BTC-COP","trends"]}"#);
        let unsubscribe = ClientFrame::read(r#"{"channels":["nope"],"type":"unsubscribe"}"#);

        let Ok(ClientFrame::Subscribe { channels }) = subscribe else {
            panic!("{subscribe:?}");
        };
        assert_eq!(channels, ["market:BTC-COP", "trends"]);
        let Ok(ClientFrame::Unsubscribe { channels }) = unsubscribe else {
            panic!("{unsubscribe:?}");
        };
        assert_eq!(channels, ["nope"]);
    }

    #[test]
    fn a_member_a_frame_does_not_know_is_ignored() {
        let frame = ClientFrame::read(r#"{"type":"subscribe","channels":[],"since":"v2"}"#);

        assert!(
            matches!(&frame, Ok(ClientFrame::Subscribe { channels }) if channels.is_empty()),
            "{frame:?}"
        );
    }

    #[test]
    fn text_that_is_not_json_is_not_json() {
        for text in [
            "",
            " ",
            "{",
            "auth",
            r#"{"type":"auth","token":"t""#,
            "\u{feff}{}",
        ] {
            assert_eq!(
                ClientFrame::read(text).unwrap_err(),
                MalformedFrame::NotJson,
                "{text:?}"
            );
        }
    }

    #[test]
    fn json_that_is_no_frame_is_not_a_frame() {
        for text in [
            "null",
            "[]",
            "3",
            r#""auth""#,
            "{}",
            r#"{"token":"t"}"#,
            r#"{"type":"hello"}"#,
            r#"{"type":"Auth","token":"t"}"#,
            r#"{"type":"ready"}"#,
            r#"{"type":"auth"}"#,
            r#"{"type":"auth","token":7}"#,
            r#"{"type":"auth","token":"t","lastEventId":17}"#,
            r#"{"type":"subscribe"}"#,
            r#"{"type":"subscribe","channels":"trends"}"#,
            r#"{"type":"unsubscribe","channels":[1]}"#,
            r#"{"type":7}"#,
        ] {
            assert_eq!(
                ClientFrame::read(text).unwrap_err(),
                MalformedFrame::NotAFrame,
                "{text}"
            );
        }
    }

    #[test]
    fn an_auth_frame_never_shows_its_token() {
        let text = format!(r#"{{"type":"auth","token":"{TOKEN}"}}"#);

        let frame = ClientFrame::read(&text).unwrap();

        let shown = format!("{frame:?} {frame:#?}");
        assert!(!shown.contains(TOKEN), "{shown}");
        assert!(shown.contains("[redacted]"), "{shown}");
    }

    #[test]
    fn no_refusal_quotes_the_frame() {
        let quoting = format!(r#"{{"type":"auth","token":{{"secret":"{TOKEN}"}}}}"#);
        let refused = ClientFrame::read(&quoting).unwrap_err();

        for error in [
            refused,
            MalformedFrame::NotText,
            MalformedFrame::NotJson,
            MalformedFrame::NotAFrame,
        ] {
            let shown = format!("{error} {error:?}");
            assert!(
                !shown.contains(TOKEN) && !shown.contains("secret"),
                "{shown}"
            );
        }
    }
}
