-- An older backup can revisit both a sequence and its epoch. Choose a fresh
-- 62-bit value on each restore, leaving room for subsequent ACL changes.
SET LOCAL row_security = off;
UPDATE public.workspaces
SET access_epoch = 1 + (('x' || replace(gen_random_uuid()::text, '-', ''))::bit(62))::bigint
RETURNING id, access_epoch;
