SET LOCAL lock_timeout = '2s';
SET LOCAL statement_timeout = '5s';

-- An agent's change to something that belongs to somebody else waits as a proposal. Until now only
-- issues and pages could wait. The wider check below takes the place of this one at once.
-- squawk-ignore ban-drop-constraint
ALTER TABLE proposals DROP CONSTRAINT IF EXISTS proposals_op_check;
-- One row per suggestion: the check reads the whole table in milliseconds, under the limits above.
-- squawk-ignore constraint-missing-not-valid
ALTER TABLE proposals ADD CONSTRAINT proposals_op_check
    CHECK (op IN ('issue.create','issue.update','issue.transition','page.save','project.save','label.save'));

-- When GitHub says a pull request was merged. A merge from before an issue was opened again is no
-- proof of what was done since. Links that were merged earlier have no time and prove nothing.
ALTER TABLE pr_links ADD COLUMN IF NOT EXISTS merged_at timestamptz;
