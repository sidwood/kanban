-- 0069 reader minimum
--
-- The oldest build that may open this database, counted in schema
-- versions. An additive migration leaves it where it is; a migration
-- that rebuilds, removes, or renames something an earlier build reads
-- raises it to that migration's own version, in the same transaction.
-- A build whose newest known version is below it refuses to open the
-- database and points to the backup taken before the migration ran.
--
-- One row holds the whole fact, so no key ever names a second one.
-- The migration runner writes the row: it seeds it here from the
-- classification of every earlier migration and raises it with each
-- later migration that is marked as raising. The triggers below refuse
-- to lower it, replace it, or delete it, and the column check refuses
-- any value that is not an integer, so no ordinary write can let an
-- older build back in or leave a value no build can read. Earlier
-- builds never touch this table, so nothing here refuses a write an
-- earlier build makes. Every statement is guarded, so a repeated
-- upgrade does not fail.

CREATE TABLE IF NOT EXISTS reader_minimum (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    minimum_version INTEGER NOT NULL
        CHECK (typeof(minimum_version) = 'integer' AND minimum_version >= 0)
);

CREATE TRIGGER IF NOT EXISTS reader_minimum_never_lowered
BEFORE UPDATE ON reader_minimum
WHEN NEW.minimum_version < OLD.minimum_version
BEGIN
    SELECT RAISE(ABORT, 'the minimum reader version only rises');
END;

CREATE TRIGGER IF NOT EXISTS reader_minimum_refuse_delete
BEFORE DELETE ON reader_minimum
BEGIN
    SELECT RAISE(ABORT, 'the minimum reader version is never deleted');
END;

-- REPLACE can bypass the delete trigger when recursive triggers are
-- off, so the insert itself is refused once the row exists.
CREATE TRIGGER IF NOT EXISTS reader_minimum_refuse_replace
BEFORE INSERT ON reader_minimum
WHEN EXISTS (SELECT 1 FROM reader_minimum)
BEGIN
    SELECT RAISE(ABORT, 'the minimum reader version is never replaced');
END;
