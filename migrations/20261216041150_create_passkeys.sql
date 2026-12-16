-- The passkeys (BAR-95): each one's credential id and the record the passkey library keeps of it,
-- its public key and its counter among them. Never a biometric, which never leaves the device
-- (ADR-0038).

CREATE TABLE barras.passkeys (
    -- UUID v7, as every id is (ADR-0008).
    id uuid PRIMARY KEY,
    -- The user the passkey signs in, who is also its user handle (BAR-95 plan R11).
    user_id uuid NOT NULL REFERENCES barras.users (id),
    -- The authenticator's id of the credential, which names the passkey at a sign-in. Named, so
    -- that the adapter tells a credential held already from any other refusal by its name.
    credential_id bytea NOT NULL CONSTRAINT passkeys_credential_id_key UNIQUE
        -- WebAuthn allows 1 to 1023 bytes (`CredentialId::new`); the table refuses a write that
        -- skips the domain, since an id no authenticator can send would never sign in.
        CHECK (octet_length(credential_id) BETWEEN 1 AND 1023),
    -- The library's record of the passkey, as its JSON (ADR-0041): jsonb, so that a later
    -- migration can read it, and an object, since the library writes nothing else.
    record jsonb NOT NULL CHECK (jsonb_typeof(record) = 'object'),
    created_at timestamptz NOT NULL,
    -- Its latest sign-in; null until the first.
    last_used_at timestamptz
);

-- A registration counts the passkeys of its user, and its options list their credential ids.
CREATE INDEX passkeys_user_id_idx ON barras.passkeys (user_id);
