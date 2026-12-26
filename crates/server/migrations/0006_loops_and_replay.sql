-- Each item of a loop is a run of its own, below the run with the loop step. So everything that a run can
-- do works inside a loop too: approvals, delays, repetitions and recovery after a crash.
ALTER TABLE execution
  ADD parent_id uuid REFERENCES execution ON DELETE CASCADE,
  ADD parent_node text,
  ADD item_index integer,
  -- The run that a person or a trigger started. Empty for that run itself. This is no foreign key, because
  -- the check of the key would lock that run from inside, which could block a person who stops it.
  ADD root_id uuid,
  -- True as soon as the loop step has taken notice of the end of this item.
  ADD accounted boolean NOT NULL DEFAULT false,
  ADD replay_of uuid REFERENCES execution ON DELETE SET NULL,
  ADD CONSTRAINT execution_item CHECK (num_nulls(parent_id, parent_node, item_index, root_id) IN (0, 4)),
  ADD UNIQUE (parent_id, parent_node, item_index),
  DROP CONSTRAINT execution_trigger_check,
  ADD CONSTRAINT execution_trigger_check
    CHECK (trigger IN ('manual', 'schedule', 'webhook', 'mcp', 'loop', 'replay'));
CREATE INDEX execution_ended_item ON execution (finished_at)
  WHERE parent_id IS NOT NULL AND status <> 'running' AND NOT accounted;
CREATE INDEX execution_root ON execution (root_id) WHERE root_id IS NOT NULL;
CREATE INDEX execution_replay ON execution (replay_of) WHERE replay_of IS NOT NULL;

-- The result was taken over from the run that is replayed.
ALTER TABLE step ADD reused boolean NOT NULL DEFAULT false;
