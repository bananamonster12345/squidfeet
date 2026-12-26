-- Lets an AI app or another program use the MCP server in the name of a user.
CREATE TABLE access_key (
  id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  user_id uuid NOT NULL REFERENCES app_user ON DELETE CASCADE,
  name text NOT NULL,
  -- Only a hash of the key is stored, as for sessions.
  key_hash bytea NOT NULL UNIQUE,
  -- Each level includes the ones before it.
  level text NOT NULL CHECK (level IN ('read', 'run', 'build')),
  created_at timestamptz NOT NULL DEFAULT now(),
  last_used_at timestamptz
);

ALTER TABLE execution
  DROP CONSTRAINT execution_trigger_check,
  ADD CONSTRAINT execution_trigger_check CHECK (trigger IN ('manual', 'schedule', 'webhook', 'mcp'));
