-- An older backup can revisit both a sequence and its epoch. Choose a fresh
-- 62-bit value on each restore, leaving room for subsequent ACL changes.
SET LOCAL row_security = off;
-- The archive can predate migration 0023. Never reuse the same generation
-- on two restores of one backup, even if its counter was zero both times.
ALTER TABLE public.workspaces ADD COLUMN IF NOT EXISTS restores bigint NOT NULL DEFAULT 0;
UPDATE public.workspaces
SET restores = GREATEST(restores + 1, (extract(epoch FROM clock_timestamp()) * 1000000)::bigint),
    access_epoch = 1 + (('x' || replace(gen_random_uuid()::text, '-', ''))::bit(62))::bigint
RETURNING id, access_epoch, restores;
