-- What became of answers in the session that waited for them. Newest last, a short list.
SET LOCAL lock_timeout = '2s';
SET LOCAL statement_timeout = '5min';
ALTER TABLE agent_sessions ADD COLUMN receipts jsonb NOT NULL DEFAULT '[]';
ALTER TABLE agent_sessions
    ADD CONSTRAINT receipts_are_a_list CHECK (jsonb_typeof(receipts) = 'array') NOT VALID;
