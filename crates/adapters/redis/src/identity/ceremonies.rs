//! The passkeys' ceremonies, each kept by its id until it is taken or its lifetime ends (BAR-95
//! plan R1).

use async_trait::async_trait;
use barras_identity::domain::ceremony::{Ceremony, CeremonyId, CeremonyKind, PasskeyState};
use barras_identity::domain::errors::IdentityError;
use barras_identity::ports::CeremonyStore;
use barras_kernel::UserId;
use redis::Value;
use serde_json::{Map, Value as Json, json};
use time::Duration;

use super::code_challenges::{ms_of, unavailable};
use super::nonces::kept;
use crate::ValkeyError;
use crate::client::Commands;

/// The prefix of each ceremony's key, `barras:auth:ceremony:{ceremony id}`.
const CEREMONY_PREFIX: &str = "barras:auth:ceremony:";

/// The kinds of ceremony, as their JSON names them.
const REGISTRATION: &str = "registration";
const SIGN_IN: &str = "sign_in";

/// The ceremonies in Valkey, one key each, which holds the ceremony as JSON. Every step is one
/// command, which Valkey runs whole, so no script is needed: two finishes racing on one ceremony
/// cannot both take it (BAR-95 plan R1). Cloning shares the connection.
#[derive(Clone)]
pub struct ValkeyCeremonies {
    commands: Commands,
}

impl ValkeyCeremonies {
    pub(crate) fn new(commands: Commands) -> Self {
        Self { commands }
    }

    /// Keeps `ceremony` under `id` for `lifetime` unless the id is held already: `true` when it
    /// was kept.
    async fn keep(
        &self,
        id: &CeremonyId,
        ceremony: &Ceremony,
        lifetime: Duration,
    ) -> Result<bool, ValkeyError> {
        let mut command = redis::cmd("SET");
        command
            .arg(ceremony_key(id))
            .arg(json_of(ceremony))
            .arg("NX")
            .arg("PX")
            .arg(ms_of(lifetime));
        kept(self.commands.query(&command).await?)
    }

    /// Reads and deletes the ceremony of `id` in one step, `GETDEL`, which finds no expired key.
    async fn get_and_delete(&self, id: &CeremonyId) -> Result<Option<Ceremony>, ValkeyError> {
        let mut command = redis::cmd("GETDEL");
        command.arg(ceremony_key(id));
        taken(self.commands.query(&command).await?)
    }
}

#[async_trait]
impl CeremonyStore for ValkeyCeremonies {
    /// An id held already is refused, not kept again: two draws of 32 random bytes that meet
    /// within a ceremony's lifetime mean the random source has failed.
    async fn store(
        &self,
        id: &CeremonyId,
        ceremony: &Ceremony,
        lifetime: Duration,
    ) -> Result<(), IdentityError> {
        if self
            .keep(id, ceremony, lifetime)
            .await
            .map_err(unavailable)?
        {
            Ok(())
        } else {
            Err(IdentityError::SignInUnavailable(
                "a ceremony id drawn is held already".into(),
            ))
        }
    }

    /// A take can land and still answer [`IdentityError::SignInUnavailable`], when Valkey ran it
    /// but its answer came after the second, and so does a value that is not a ceremony: either
    /// way the ceremony is spent, and the person asks for new options.
    async fn take(&self, id: &CeremonyId) -> Result<Option<Ceremony>, IdentityError> {
        self.get_and_delete(id).await.map_err(unavailable)
    }
}

fn ceremony_key(id: &CeremonyId) -> String {
    format!("{CEREMONY_PREFIX}{}", id.as_str())
}

/// `ceremony` as the JSON its key holds: its kind, the user of a registration, and the passkey
/// library's state.
fn json_of(ceremony: &Ceremony) -> String {
    let state = ceremony.state.as_str();
    let value = match ceremony.kind {
        CeremonyKind::Registration(user) => {
            json!({ "kind": REGISTRATION, "user": user.to_string(), "state": state })
        }
        CeremonyKind::SignIn => json!({ "kind": SIGN_IN, "state": state }),
    };
    value.to_string()
}

/// What `GETDEL` answered, read: nil when no ceremony was held, its value when one was.
fn taken(answer: Value) -> Result<Option<Ceremony>, ValkeyError> {
    match answer {
        Value::Nil => Ok(None),
        Value::BulkString(bytes) => ceremony_of(&bytes).map(Some),
        _ => Err(ValkeyError::unreadable(
            "the ceremony's take answered neither a value nor nil",
        )),
    }
}

/// The ceremony of the JSON its key holds, which has exactly the members [`json_of`] writes.
fn ceremony_of(bytes: &[u8]) -> Result<Ceremony, ValkeyError> {
    let Ok(Json::Object(members)) = serde_json::from_slice::<Json>(bytes) else {
        return Err(not_a_ceremony());
    };
    let state = text(&members, "state")
        .and_then(|state| PasskeyState::new(state.to_owned()).ok())
        .ok_or_else(not_a_ceremony)?;
    let (kind, member_count) = match text(&members, "kind") {
        Some(REGISTRATION) => {
            let user = text(&members, "user")
                .and_then(|user| UserId::parse(user).ok())
                .ok_or_else(not_a_ceremony)?;
            (CeremonyKind::Registration(user), 3)
        }
        Some(SIGN_IN) => (CeremonyKind::SignIn, 2),
        _ => return Err(not_a_ceremony()),
    };
    if members.len() == member_count {
        Ok(Ceremony { kind, state })
    } else {
        Err(not_a_ceremony())
    }
}

/// The member `name` of `members`, when it is a string.
fn text<'a>(members: &'a Map<String, Json>, name: &str) -> Option<&'a str> {
    members.get(name).and_then(Json::as_str)
}

/// The error of a value that is not a ceremony, which quotes nothing of it.
fn not_a_ceremony() -> ValkeyError {
    ValkeyError::unreadable("the value held is not a ceremony")
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJ0189-_Q";
    const USER: &str = "0195f1e4-7a2b-7c3d-8e4f-5a6b7c8d9e0f";

    fn registration() -> Ceremony {
        Ceremony {
            kind: CeremonyKind::Registration(UserId::parse(USER).unwrap()),
            state: PasskeyState::new(r#"{"rs":1}"#.to_owned()).unwrap(),
        }
    }

    fn sign_in() -> Ceremony {
        Ceremony {
            kind: CeremonyKind::SignIn,
            state: PasskeyState::new(r#"{"ast":2}"#.to_owned()).unwrap(),
        }
    }

    fn written(ceremony: &Ceremony) -> Json {
        serde_json::from_str(&json_of(ceremony)).unwrap()
    }

    fn assert_unreadable<T: std::fmt::Debug>(answer: Result<T, ValkeyError>, what: &str) {
        let error = answer.unwrap_err();
        assert!(
            matches!(error, ValkeyError::Unreadable(_)),
            "{what} gave {error:?}"
        );
    }

    #[test]
    fn a_ceremony_s_key_is_named_by_its_id_as_it_is() {
        assert_eq!(
            ceremony_key(&CeremonyId::parse(ID).unwrap()),
            format!("barras:auth:ceremony:{ID}")
        );
    }

    #[test]
    fn a_registration_is_written_with_its_kind_its_user_and_its_state() {
        assert_eq!(
            written(&registration()),
            json!({ "kind": "registration", "user": USER, "state": r#"{"rs":1}"# })
        );
    }

    #[test]
    fn a_sign_in_is_written_with_its_kind_and_its_state() {
        assert_eq!(
            written(&sign_in()),
            json!({ "kind": "sign_in", "state": r#"{"ast":2}"# })
        );
    }

    #[test]
    fn each_kind_is_read_from_the_json_its_key_holds() {
        let registration_json =
            format!(r#"{{"kind":"registration","user":"{USER}","state":"{{\"rs\":1}}"}}"#);
        let sign_in_json = r#"{"state":"{\"ast\":2}","kind":"sign_in"}"#;

        assert_eq!(
            ceremony_of(registration_json.as_bytes()).unwrap(),
            registration()
        );
        assert_eq!(ceremony_of(sign_in_json.as_bytes()).unwrap(), sign_in());
    }

    #[test]
    fn each_kind_reads_back_as_it_was_written() {
        for ceremony in [registration(), sign_in()] {
            assert_eq!(
                ceremony_of(json_of(&ceremony).as_bytes()).unwrap(),
                ceremony
            );
        }
    }

    #[test]
    fn a_value_of_another_shape_is_no_ceremony() {
        let extra_user = format!(r#"{{"kind":"sign_in","user":"{USER}","state":"s"}}"#);
        let extra_member =
            format!(r#"{{"kind":"registration","user":"{USER}","state":"s","x":1}}"#);
        for bad in [
            &b"\xff\xfe"[..],
            b"not json",
            b"[]",
            b"\"sign_in\"",
            br#"{"kind":"sign_in"}"#,
            br#"{"kind":"sign_in","state":""}"#,
            br#"{"kind":"sign_in","state":1}"#,
            br#"{"kind":"login","state":"s"}"#,
            br#"{"kind":1,"state":"s"}"#,
            br#"{"state":"s"}"#,
            br#"{"kind":"registration","state":"s"}"#,
            br#"{"kind":"registration","user":"someone","state":"s"}"#,
            br#"{"kind":"registration","user":7,"state":"s"}"#,
            extra_user.as_bytes(),
            extra_member.as_bytes(),
        ] {
            assert_unreadable(ceremony_of(bad), &String::from_utf8_lossy(bad));
        }
    }

    #[test]
    fn a_take_answered_nil_found_none_and_one_answered_a_value_found_its_ceremony() {
        assert_eq!(taken(Value::Nil).unwrap(), None);
        assert_eq!(
            taken(Value::BulkString(json_of(&sign_in()).into_bytes())).unwrap(),
            Some(sign_in())
        );
    }

    #[test]
    fn a_take_answered_anything_else_is_unreadable() {
        for bad in [
            Value::Okay,
            Value::Int(1),
            Value::SimpleString(json_of(&sign_in())),
            Value::Array(vec![]),
        ] {
            assert_unreadable(taken(bad.clone()), &format!("{bad:?}"));
        }
    }
}
