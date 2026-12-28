SET LOCAL lock_timeout = '2s';
SET LOCAL statement_timeout = '5min';

-- One way: a server from before this reads the column as numeric and fails. Drain those first, and go
-- back only to a build that knows this file, or to a copy from before it.
--
-- Issues get an order that a person can change. It starts as the number, which is the order the
-- lists had until now. Double precision holds exactly what travels as JSON, numeric does not.
-- The rewrite sets every row of every workspace at once, whatever row security says.
-- Nothing reads the column yet, and the trigger below stands in for the default.
ALTER TABLE issues
    -- squawk-ignore ban-drop-default
    ALTER COLUMN position DROP DEFAULT,
    -- squawk-ignore changing-column-type
    ALTER COLUMN position TYPE double precision USING number;

-- A default cannot read another column. Whoever brings a number and no place gets the place of it.
CREATE FUNCTION zack_issue_position() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    NEW.position := coalesce(NEW.position,NEW.number);
    RETURN NEW;
END $$;
CREATE TRIGGER issue_position BEFORE INSERT ON issues FOR EACH ROW EXECUTE FUNCTION zack_issue_position();
-- All issues of a workspace stand in one line, whatever their priority.
CREATE INDEX issue_order ON issues(workspace_id,position);

-- Where a move took its issue from, for the undo alone. The history that people read cannot say it:
-- the issue before that place may be somebody else's secret. Null means it stood before all others.
ALTER TABLE audit_events ADD COLUMN came_from uuid;
