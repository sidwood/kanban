-- 0068 append-only replace guards
--
-- Append-only tables already refuse UPDATE and DELETE. A replace
-- (INSERT OR REPLACE) deletes the row it displaces, and SQLite fires
-- delete triggers for that implicit delete only on a connection that
-- turned PRAGMA recursive_triggers on. These triggers refuse the insert
-- itself whenever a row already holds the same primary key or any other
-- unique key, so the guard lives in the schema and holds for a
-- connection that forgot the pragma. Each trigger raises the message
-- its table's other triggers already raise.
--
-- A table whose primary key is composite keeps a hidden row identifier
-- that is a unique key too, and a replace may name it. Those tables
-- (plan_version_specs, plan_version_edges, finding_promotions) refuse a
-- matching row identifier as well. A BEFORE INSERT trigger sees -1 as
-- the row identifier of an insert that names none, so a row never
-- stored at -1 is assumed.
--
-- Tables whose earlier migrations already carry a complete insert guard
-- (rulings, deferrals, submissions, review_slot_verdicts,
-- task_occurrences, attention_acknowledgements) are not repeated here;
-- their row identifier is their integer primary key. Every trigger is
-- created only when absent, so a repeated upgrade does not fail.

CREATE TRIGGER IF NOT EXISTS audit_events_no_replace BEFORE INSERT ON audit_events
WHEN EXISTS (SELECT 1 FROM audit_events WHERE id = NEW.id)
BEGIN
    SELECT RAISE(ABORT, 'audit_events is append-only');
END;

CREATE TRIGGER IF NOT EXISTS timeline_events_no_replace BEFORE INSERT ON timeline_events
WHEN EXISTS (SELECT 1 FROM timeline_events WHERE id = NEW.id)
BEGIN
    SELECT RAISE(ABORT, 'timeline_events is append-only');
END;

CREATE TRIGGER IF NOT EXISTS comment_revisions_no_replace BEFORE INSERT ON comment_revisions
WHEN EXISTS (
    SELECT 1 FROM comment_revisions
    WHERE id = NEW.id
       OR (comment_id = NEW.comment_id AND revision = NEW.revision)
)
BEGIN
    SELECT RAISE(ABORT, 'comment_revisions is append-only');
END;

CREATE TRIGGER IF NOT EXISTS evidence_items_no_replace BEFORE INSERT ON evidence_items
WHEN EXISTS (SELECT 1 FROM evidence_items WHERE id = NEW.id)
BEGIN
    SELECT RAISE(ABORT, 'evidence_items is append-only');
END;

CREATE TRIGGER IF NOT EXISTS plan_versions_no_replace BEFORE INSERT ON plan_versions
WHEN EXISTS (
    SELECT 1 FROM plan_versions
    WHERE id = NEW.id
       OR (plan_id = NEW.plan_id AND number = NEW.number)
)
BEGIN
    SELECT RAISE(ABORT, 'plan_versions is append-only');
END;

CREATE TRIGGER IF NOT EXISTS plan_version_specs_no_replace BEFORE INSERT ON plan_version_specs
WHEN EXISTS (
    SELECT 1 FROM plan_version_specs
    WHERE (version_id = NEW.version_id AND spec_number = NEW.spec_number)
       OR rowid = NEW.rowid
)
BEGIN
    SELECT RAISE(ABORT, 'plan_version_specs is append-only');
END;

CREATE TRIGGER IF NOT EXISTS plan_version_edges_no_replace BEFORE INSERT ON plan_version_edges
WHEN EXISTS (
    SELECT 1 FROM plan_version_edges
    WHERE (version_id = NEW.version_id
           AND from_spec = NEW.from_spec
           AND to_spec = NEW.to_spec)
       OR rowid = NEW.rowid
)
BEGIN
    SELECT RAISE(ABORT, 'plan_version_edges is append-only');
END;

-- The older insert guard on this table checks every declared key but not
-- the row identifier, and it raises the message reused here.
CREATE TRIGGER IF NOT EXISTS finding_promotions_no_rowid_replace BEFORE INSERT ON finding_promotions
WHEN EXISTS (SELECT 1 FROM finding_promotions WHERE rowid = NEW.rowid)
BEGIN
    SELECT RAISE(ABORT, 'finding already promoted');
END;

CREATE TRIGGER IF NOT EXISTS review_execution_attempts_no_replace BEFORE INSERT ON review_execution_attempts
WHEN EXISTS (
    SELECT 1 FROM review_execution_attempts
    WHERE id = NEW.id
       OR (ticket_id = NEW.ticket_id AND attempt = NEW.attempt)
)
BEGIN
    SELECT RAISE(ABORT, 'review attempts are immutable');
END;

-- A run holds at most one retry, a unique key of its own besides the
-- plain (run_id, sequence) and ruling_id keys.
CREATE TRIGGER IF NOT EXISTS run_recoveries_no_replace BEFORE INSERT ON run_recoveries
WHEN EXISTS (
    SELECT 1 FROM run_recoveries
    WHERE id = NEW.id
       OR (run_id = NEW.run_id AND sequence = NEW.sequence)
       OR ruling_id = NEW.ruling_id
       OR (NEW.action = 'retry' AND action = 'retry' AND run_id = NEW.run_id)
)
BEGIN
    SELECT RAISE(ABORT, 'run recovery history is immutable');
END;
