CREATE TABLE workflow (
  id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  name text NOT NULL,
  draft jsonb NOT NULL,
  -- Raised by every save, so that two open editors cannot overwrite each other unnoticed.
  revision integer NOT NULL DEFAULT 1,
  created_at timestamptz NOT NULL DEFAULT now(),
  updated_at timestamptz NOT NULL DEFAULT now()
);

-- A frozen copy of the definition. Runs point here, so editing never changes a run in progress.
CREATE TABLE workflow_version (
  id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  workflow_id uuid NOT NULL REFERENCES workflow ON DELETE CASCADE,
  number integer NOT NULL,
  definition jsonb NOT NULL,
  created_at timestamptz NOT NULL DEFAULT now(),
  UNIQUE (workflow_id, number)
);

CREATE TABLE execution (
  id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  workflow_id uuid NOT NULL REFERENCES workflow ON DELETE CASCADE,
  version_id uuid NOT NULL REFERENCES workflow_version ON DELETE CASCADE,
  status text NOT NULL DEFAULT 'running' CHECK (status IN ('running', 'succeeded', 'failed')),
  started_at timestamptz NOT NULL DEFAULT now(),
  finished_at timestamptz
);
CREATE INDEX execution_workflow ON execution (workflow_id, started_at DESC);
CREATE INDEX execution_started ON execution (started_at DESC);

-- One row for each step that has been reached. The row is also the queue entry: a worker claims a row
-- with FOR UPDATE SKIP LOCKED, so there is no separate queue that could disagree with this table.
CREATE TABLE step (
  execution_id uuid NOT NULL REFERENCES execution ON DELETE CASCADE,
  node_id text NOT NULL,
  status text NOT NULL CHECK (status IN ('queued', 'running', 'waiting', 'succeeded', 'failed', 'skipped', 'cancelled')),
  -- When a queued step may start, or when a waiting delay ends. Empty for an approval.
  run_at timestamptz DEFAULT now(),
  -- Counts how often the step was claimed. Only the latest claim may save a result.
  attempt integer NOT NULL DEFAULT 0,
  lease_until timestamptz,
  input jsonb,
  output_name text,
  output jsonb,
  error text,
  question text,
  decided_by uuid REFERENCES app_user ON DELETE SET NULL,
  started_at timestamptz,
  finished_at timestamptz,
  PRIMARY KEY (execution_id, node_id)
);
CREATE INDEX step_due ON step (run_at) WHERE status IN ('queued', 'waiting');
CREATE INDEX step_lease ON step (lease_until) WHERE status = 'running';

CREATE TABLE step_attempt (
  execution_id uuid NOT NULL,
  node_id text NOT NULL,
  attempt integer NOT NULL,
  started_at timestamptz NOT NULL DEFAULT now(),
  finished_at timestamptz,
  outcome text CHECK (outcome IN ('completed', 'failed', 'interrupted')),
  PRIMARY KEY (execution_id, node_id, attempt),
  FOREIGN KEY (execution_id, node_id) REFERENCES step ON DELETE CASCADE
);
