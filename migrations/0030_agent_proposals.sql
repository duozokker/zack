-- An agent's change to something that belongs to somebody else waits as a proposal. Until now only
-- issues and pages could wait.
ALTER TABLE proposals DROP CONSTRAINT IF EXISTS proposals_op_check;
ALTER TABLE proposals ADD CONSTRAINT proposals_op_check
    CHECK (op IN ('issue.create','issue.update','issue.transition','page.save','project.save','label.save'));
