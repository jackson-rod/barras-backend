//! The rules both passkey answers share (BAR-95 plan R5). WebAuthn's JSON writes each binary value
//! in base64url without padding; each is read here once, at the boundary, so that identity
//! receives bytes and never JSON.

use barras_identity::domain::passkey::CredentialId;
use barras_kernel::UserId;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use uuid::Uuid;

use crate::extract::IS_NOT_VALID;

/// A value a rule refuses. It names nothing: the field's message, `is not valid`, is all the
/// caller gets.
#[derive(Debug)]
pub(super) struct NotValid;

/// The bytes of `text`, not empty. The text must be canonical base64url without padding: padding
/// and trailing bits are refused, so that one value has one spelling.
pub(super) fn bytes(text: &str) -> Result<Vec<u8>, NotValid> {
    URL_SAFE_NO_PAD
        .decode(text)
        .ok()
        .filter(|bytes| !bytes.is_empty())
        .ok_or(NotValid)
}

/// A credential's id: 1 to 1023 bytes, WebAuthn's limit.
pub(super) fn credential_id(text: &str) -> Result<CredentialId, NotValid> {
    CredentialId::new(bytes(text)?).map_err(|_| NotValid)
}

/// The user handle: the 16 bytes of the user's id, which the registration's options gave the
/// authenticator.
pub(super) fn user_id(text: &str) -> Result<UserId, NotValid> {
    let bytes: [u8; 16] = bytes(text)?.try_into().map_err(|_| NotValid)?;
    Ok(UserId::from_uuid(Uuid::from_bytes(bytes)))
}

/// WebAuthn's one type of credential.
pub(super) fn public_key(text: &str) -> Result<(), NotValid> {
    (text == "public-key").then_some(()).ok_or(NotValid)
}

/// The garde rule that a credential's `id` holds the bytes of its `rawId`. While `rawId` is not
/// valid, its own rule answers, and `id` is held to its shape alone.
pub(super) fn same_bytes_as(raw_id: &str) -> impl FnOnce(&String, &()) -> garde::Result + '_ {
    move |id, ()| match (credential_id(id), credential_id(raw_id)) {
        (Ok(id), Ok(raw_id)) if id == raw_id => Ok(()),
        (Ok(_), Err(NotValid)) => Ok(()),
        _ => Err(garde::Error::new(IS_NOT_VALID)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checked(id: &str, raw_id: &str) -> garde::Result {
        same_bytes_as(raw_id)(&id.to_owned(), &())
    }

    #[test]
    fn bytes_reads_canonical_base64url_and_nothing_else() {
        assert_eq!(bytes("AQI").unwrap(), [1, 2]);
        assert_eq!(bytes("-_8").unwrap(), [0xfb, 0xff]);

        for refused in ["", "AQI=", "AQJ", "AQ+/", "A", "AQI "] {
            assert!(bytes(refused).is_err(), "{refused:?}");
        }
    }

    #[test]
    fn a_credential_id_is_1_to_1023_bytes() {
        let longest = URL_SAFE_NO_PAD.encode([7; 1023]);
        let too_long = URL_SAFE_NO_PAD.encode([7; 1024]);

        assert_eq!(credential_id("Bw").unwrap().as_bytes(), [7]);
        assert_eq!(credential_id(&longest).unwrap().as_bytes(), [7; 1023]);
        assert!(credential_id(&too_long).is_err());
    }

    #[test]
    fn a_user_handle_is_the_16_bytes_of_a_users_id() {
        let user = UserId::generate();
        let handle = URL_SAFE_NO_PAD.encode(user.as_uuid().as_bytes());

        assert_eq!(user_id(&handle).unwrap(), user);
        assert!(user_id(&URL_SAFE_NO_PAD.encode([1; 15])).is_err());
        assert!(user_id(&URL_SAFE_NO_PAD.encode([1; 17])).is_err());
    }

    #[test]
    fn the_one_type_is_public_key() {
        assert!(public_key("public-key").is_ok());
        assert!(public_key("Public-Key").is_err());
    }

    #[test]
    fn an_id_must_hold_the_bytes_of_its_raw_id() {
        assert!(checked("AQI", "AQI").is_ok());

        let refused = checked("AQM", "AQI").unwrap_err();

        assert_eq!(refused.message(), IS_NOT_VALID);
        assert!(checked("AQI=", "AQI").is_err());
    }

    #[test]
    fn an_id_beside_a_raw_id_that_is_not_valid_is_held_to_its_shape_alone() {
        assert!(checked("AQI", "AQI=").is_ok());
        assert!(checked("AQI=", "AQI=").is_err());
    }
}
