-- A login for another service. ADR 0006 explains the encryption.
CREATE TABLE credential (
  id uuid PRIMARY KEY,
  user_id uuid NOT NULL REFERENCES app_user ON DELETE CASCADE,
  name text NOT NULL,
  kind text NOT NULL CHECK (kind IN ('bearer', 'header', 'query', 'basic')),
  -- The name of the header or parameter, or the user name. Not a secret.
  field text NOT NULL,
  -- The only hosts that receive the secret.
  hosts text[] NOT NULL CHECK (cardinality(hosts) > 0),
  -- The secret, encrypted with its own key, and that key, encrypted with the master key.
  secret bytea NOT NULL,
  wrapped_key bytea NOT NULL,
  -- Says which master key was used, without revealing it.
  master_key_id bytea NOT NULL,
  created_at timestamptz NOT NULL DEFAULT now(),
  last_used_at timestamptz
);

-- The workflows that a person allowed to use the credential.
CREATE TABLE credential_grant (
  credential_id uuid REFERENCES credential ON DELETE CASCADE,
  workflow_id uuid REFERENCES workflow ON DELETE CASCADE,
  created_at timestamptz NOT NULL DEFAULT now(),
  PRIMARY KEY (credential_id, workflow_id)
);

-- What an HTTP step sent: method, address, headers, body and the name of the credential, never its secret.
ALTER TABLE step_attempt ADD request jsonb;
