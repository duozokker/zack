SET LOCAL lock_timeout = '2s';
SET LOCAL statement_timeout = '5min';

-- An agent's change to something that belongs to somebody else waits as a proposal. Until now only
-- issues and pages could wait.
-- squawk-ignore ban-drop-constraint
ALTER TABLE proposals DROP CONSTRAINT IF EXISTS proposals_op_check;
-- The table is small, so the check may scan it right away.
-- squawk-ignore constraint-missing-not-valid
ALTER TABLE proposals ADD CONSTRAINT proposals_op_check
    CHECK (op IN ('issue.create','issue.update','issue.transition','page.save','project.save','label.save'));
