SET LOCAL lock_timeout = '2s';
SET LOCAL statement_timeout = '1min';

-- Part of the fact itself, with the same audience and immutable after insertion.
ALTER TABLE memory_facts ADD COLUMN IF NOT EXISTS source text, ADD COLUMN IF NOT EXISTS quote text;

-- No review is implied for existing pages or old versions.
ALTER TABLE pages ADD COLUMN IF NOT EXISTS review jsonb;
ALTER TABLE page_versions ADD COLUMN IF NOT EXISTS review jsonb;
