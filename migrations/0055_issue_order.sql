SET LOCAL lock_timeout = '2s';
SET LOCAL statement_timeout = '5min';

-- Issues get an order that a person can change. It starts as the number, which is the order the
-- lists had until now. Double precision holds exactly what travels as JSON, numeric does not.
-- The rewrite sets every row of every workspace at once, whatever row security says.
-- squawk-ignore changing-column-type
ALTER TABLE issues
    ALTER COLUMN position DROP DEFAULT,
    ALTER COLUMN position TYPE double precision USING number;

-- A default cannot read another column. Whoever inserts an issue without a place gets it at the end.
CREATE FUNCTION zack_issue_position() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    NEW.position := coalesce(NEW.position,NEW.number);
    RETURN NEW;
END $$;
CREATE TRIGGER issue_position BEFORE INSERT ON issues FOR EACH ROW EXECUTE FUNCTION zack_issue_position();
CREATE INDEX issue_order ON issues(workspace_id,priority,position);
