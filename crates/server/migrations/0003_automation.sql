-- A workflow that is on starts by itself, always with the frozen version named here.
ALTER TABLE workflow
  ADD active_version_id uuid REFERENCES workflow_version ON DELETE SET NULL,
  ADD next_run_at timestamptz,
  -- The secret part of the webhook address. Only its hash is stored, as for sessions.
  ADD hook_hash bytea UNIQUE;
CREATE INDEX workflow_due ON workflow (next_run_at) WHERE next_run_at IS NOT NULL;

ALTER TABLE execution
  ADD trigger text NOT NULL DEFAULT 'manual' CHECK (trigger IN ('manual', 'schedule', 'webhook')),
  ADD trigger_data jsonb,
  DROP CONSTRAINT execution_status_check,
  ADD CONSTRAINT execution_status_check CHECK (status IN ('running', 'succeeded', 'failed', 'cancelled'));
CREATE INDEX execution_open ON execution (workflow_id) WHERE status = 'running';
CREATE INDEX execution_finished ON execution (finished_at) WHERE finished_at IS NOT NULL;

ALTER TABLE step
  -- True while a request is on its way that must not be sent twice. If the server dies then, nobody
  -- knows whether the request arrived, so the step becomes 'uncertain' and a person decides.
  ADD at_risk boolean NOT NULL DEFAULT false,
  DROP CONSTRAINT step_status_check,
  ADD CONSTRAINT step_status_check
    CHECK (status IN ('queued', 'running', 'waiting', 'uncertain', 'succeeded', 'failed', 'skipped', 'cancelled'));

ALTER TABLE step_attempt
  ADD error text,
  DROP CONSTRAINT step_attempt_outcome_check,
  ADD CONSTRAINT step_attempt_outcome_check
    CHECK (outcome IN ('completed', 'failed', 'interrupted', 'uncertain', 'cancelled'));
