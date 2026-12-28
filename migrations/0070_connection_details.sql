SET LOCAL lock_timeout = '2s';
SET LOCAL statement_timeout = '1min';

-- What a person needs to tell their computers apart: what each one calls itself, and when it was
-- last here. Older connections have neither and are shown by their label.
ALTER TABLE connections ADD COLUMN host text;
ALTER TABLE connections ADD COLUMN last_used_at timestamptz;
