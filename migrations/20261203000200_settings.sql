-- Settings an admin edits. Defaults live in code; a row exists only for
-- settings that were changed. Infrastructure settings are environment
-- variables and never stored here.
--
-- Secret settings (SMTP password, storage keys) are stored only encrypted with
-- XChaCha20-Poly1305 and LEAFSHUTTER_SECRET_KEY, so a dump reveals no
-- credentials. key_id names the key that encrypted the value.

CREATE TABLE settings (
    key         text PRIMARY KEY,
    value       jsonb,
    ciphertext  bytea,
    nonce       bytea CHECK (length(nonce) = 24),
    key_id      text,
    updated_at  timestamptz NOT NULL DEFAULT now(),
    updated_by  uuid REFERENCES users (id) ON DELETE SET NULL,
    CHECK ((value IS NULL) <> (ciphertext IS NULL)),
    CHECK ((ciphertext IS NULL) = (nonce IS NULL) AND (ciphertext IS NULL) = (key_id IS NULL))
);
