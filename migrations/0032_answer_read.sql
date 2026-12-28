-- When the agent that asked read the answer. The list in agent_sessions is short, this stays.
SET LOCAL lock_timeout = '2s';
SET LOCAL statement_timeout = '5min';
ALTER TABLE requests ADD COLUMN read_at timestamptz;
-- In its own transaction, so nobody who reads the table waits for it.
ALTER TABLE agent_sessions VALIDATE CONSTRAINT receipts_are_a_list;
