-- Built inside the migration transaction, so task writes wait while it runs: well under a second at a few hundred tasks. On a large task table, run this statement with CONCURRENTLY, outside a transaction, before migrating; IF NOT EXISTS then skips it here.
CREATE INDEX IF NOT EXISTS "task_body_trgm" ON "task" USING gin (lower(coalesce("body", '')) gin_trgm_ops);
