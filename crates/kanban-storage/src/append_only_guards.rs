//! The schema alone keeps append-only rows immutable.
//!
//! Every attempt below runs on a raw connection that never switched
//! `recursive_triggers` on, so a refusal here comes from a trigger in
//! the schema and not from the pragma the product connections carry.

use std::path::Path;

use rusqlite::Connection;
use rusqlite::types::Value;

use crate::migrations::{AllowAllMigrations, LATEST_SCHEMA_VERSION};
use crate::test_support::scratch_database;

/// One append-only table: the row it starts with, the statements that
/// must be refused, and the abort message each refusal carries.
struct AppendOnlyTable {
    table: &'static str,
    /// Statements that commit the rows every attempt works against.
    seed: &'static [&'static str],
    /// Selects one seeded row.
    row: &'static str,
    /// An assignment that would change that row.
    change: &'static str,
    update_message: &'static str,
    delete_message: &'static str,
    replace_message: &'static str,
    /// One `INSERT OR REPLACE` per key the table keeps unique, each
    /// colliding with a seeded row on that key alone.
    replaces: &'static [(&'static str, &'static str)],
}

const AUDIT_EVENTS: AppendOnlyTable = AppendOnlyTable {
    table: "audit_events",
    seed: &["INSERT INTO audit_events (id, kind, detail) VALUES (9001, 'probe.kind', '{}')"],
    row: "id = 9001",
    change: "kind = 'tampered'",
    update_message: "audit_events is append-only",
    delete_message: "audit_events is append-only",
    replace_message: "audit_events is append-only",
    replaces: &[(
        "id",
        "INSERT OR REPLACE INTO audit_events (id, kind, detail)
         VALUES (9001, 'tampered', '{}')",
    )],
};

const TIMELINE_EVENTS: AppendOnlyTable = AppendOnlyTable {
    table: "timeline_events",
    seed: &["INSERT INTO timeline_events (id, kind, detail, project_id)
             VALUES (1, 'probe.kind', '{}', 'kan')"],
    row: "id = 1",
    change: "kind = 'tampered'",
    update_message: "timeline_events is append-only",
    delete_message: "timeline_events is append-only",
    replace_message: "timeline_events is append-only",
    replaces: &[(
        "id",
        "INSERT OR REPLACE INTO timeline_events (id, kind, detail, project_id)
         VALUES (1, 'tampered', '{}', 'kan')",
    )],
};

const COMMENT_REVISIONS: AppendOnlyTable = AppendOnlyTable {
    table: "comment_revisions",
    seed: &[
        "INSERT INTO comment_revisions (id, comment_id, revision, text)
             VALUES (1, 1, 1, 'first')",
    ],
    row: "id = 1",
    change: "text = 'tampered'",
    update_message: "comment_revisions is append-only",
    delete_message: "comment_revisions is append-only",
    replace_message: "comment_revisions is append-only",
    replaces: &[
        (
            "id",
            "INSERT OR REPLACE INTO comment_revisions (id, comment_id, revision, text)
             VALUES (1, 2, 1, 'tampered')",
        ),
        (
            "comment_id and revision",
            "INSERT OR REPLACE INTO comment_revisions (id, comment_id, revision, text)
             VALUES (2, 1, 1, 'tampered')",
        ),
    ],
};

const RULINGS: AppendOnlyTable = AppendOnlyTable {
    table: "rulings",
    seed: &[
        "INSERT INTO rulings (id, project_id, summary) VALUES (1, 'kan', 'first')",
        "INSERT INTO rulings (id, project_id, summary, supersedes_id)
         VALUES (2, 'kan', 'second', 1)",
    ],
    row: "id = 1",
    change: "summary = 'tampered'",
    update_message: "rulings is append-only",
    delete_message: "rulings is append-only",
    replace_message: "rulings is append-only",
    replaces: &[
        (
            "id",
            "INSERT OR REPLACE INTO rulings (id, project_id, summary)
             VALUES (1, 'kan', 'tampered')",
        ),
        (
            "supersedes_id",
            "INSERT OR REPLACE INTO rulings (id, project_id, summary, supersedes_id)
             VALUES (3, 'kan', 'tampered', 1)",
        ),
    ],
};

const DEFERRALS: AppendOnlyTable = AppendOnlyTable {
    table: "deferrals",
    seed: &[
        "INSERT INTO deferrals (id, project_id, finding_id, reason)
         VALUES (1, 'kan', 'finding-1', 'first')",
        "INSERT INTO deferrals (id, project_id, finding_id, reason, supersedes_id)
         VALUES (2, 'kan', 'finding-1', 'second', 1)",
    ],
    row: "id = 1",
    change: "reason = 'tampered'",
    update_message: "deferrals is append-only",
    delete_message: "deferrals is append-only",
    replace_message: "deferrals is append-only",
    replaces: &[
        (
            "id",
            "INSERT OR REPLACE INTO deferrals (id, project_id, finding_id, reason)
             VALUES (1, 'kan', 'finding-1', 'tampered')",
        ),
        (
            "supersedes_id",
            "INSERT OR REPLACE INTO deferrals
                 (id, project_id, finding_id, reason, supersedes_id)
             VALUES (3, 'kan', 'finding-1', 'tampered', 1)",
        ),
    ],
};

const EVIDENCE_ITEMS: AppendOnlyTable = AppendOnlyTable {
    table: "evidence_items",
    seed: &[
        "INSERT INTO evidence_items (id, project_id, entity_kind, entity_id, kind)
             VALUES (1, '1', 'ticket', '1', 'repository')",
    ],
    row: "id = 1",
    change: "entity_id = 'tampered'",
    update_message: "evidence_items is append-only",
    delete_message: "evidence_items is append-only",
    replace_message: "evidence_items is append-only",
    replaces: &[(
        "id",
        "INSERT OR REPLACE INTO evidence_items (id, project_id, entity_kind, entity_id, kind)
         VALUES (1, '1', 'ticket', 'tampered', 'repository')",
    )],
};

const PLAN_VERSIONS: AppendOnlyTable = AppendOnlyTable {
    table: "plan_versions",
    seed: &["INSERT INTO plan_versions (id, plan_id, number) VALUES (1, 1, 1)"],
    row: "id = 1",
    change: "number = 9",
    update_message: "plan_versions is append-only",
    delete_message: "plan_versions is append-only",
    replace_message: "plan_versions is append-only",
    replaces: &[
        (
            "id",
            "INSERT OR REPLACE INTO plan_versions (id, plan_id, number) VALUES (1, 2, 1)",
        ),
        (
            "plan_id and number",
            "INSERT OR REPLACE INTO plan_versions (id, plan_id, number) VALUES (2, 1, 1)",
        ),
    ],
};

const PLAN_VERSION_SPECS: AppendOnlyTable = AppendOnlyTable {
    table: "plan_version_specs",
    seed: &[
        "INSERT INTO plan_version_specs (version_id, position, spec_number)
             VALUES (1, 0, 1)",
    ],
    row: "version_id = 1 AND spec_number = 1",
    change: "position = 5",
    update_message: "plan_version_specs is append-only",
    delete_message: "plan_version_specs is append-only",
    replace_message: "plan_version_specs is append-only",
    replaces: &[
        (
            "version_id and spec_number",
            "INSERT OR REPLACE INTO plan_version_specs (version_id, position, spec_number)
             VALUES (1, 3, 1)",
        ),
        (
            "the row identifier",
            "INSERT OR REPLACE INTO plan_version_specs
                 (rowid, version_id, position, spec_number)
             VALUES (1, 9, 0, 9)",
        ),
    ],
};

const PLAN_VERSION_EDGES: AppendOnlyTable = AppendOnlyTable {
    table: "plan_version_edges",
    seed: &["INSERT INTO plan_version_edges (version_id, from_spec, to_spec) VALUES (1, 1, 2)"],
    row: "version_id = 1 AND from_spec = 1 AND to_spec = 2",
    change: "to_spec = 3",
    update_message: "plan_version_edges is append-only",
    delete_message: "plan_version_edges is append-only",
    replace_message: "plan_version_edges is append-only",
    replaces: &[
        (
            "version_id, from_spec and to_spec",
            "INSERT OR REPLACE INTO plan_version_edges (version_id, from_spec, to_spec)
             VALUES (1, 1, 2)",
        ),
        (
            "the row identifier",
            "INSERT OR REPLACE INTO plan_version_edges
                 (rowid, version_id, from_spec, to_spec)
             VALUES (1, 9, 8, 9)",
        ),
    ],
};

const SUBMISSIONS: AppendOnlyTable = AppendOnlyTable {
    table: "submissions",
    seed: &[
        "INSERT INTO submissions (id, project_id, ticket_id, run_id, capability_id, record)
             VALUES (1, 1, 1, 1, 1, '{}')",
    ],
    row: "id = 1",
    change: r#"record = '{"tampered":true}'"#,
    update_message: "submissions are append-only",
    delete_message: "submissions are append-only",
    replace_message: "submissions are append-only",
    replaces: &[
        (
            "id",
            "INSERT OR REPLACE INTO submissions
                 (id, project_id, ticket_id, run_id, capability_id, record)
             VALUES (1, 1, 1, 2, 1, '{}')",
        ),
        (
            "run_id",
            "INSERT OR REPLACE INTO submissions
                 (id, project_id, ticket_id, run_id, capability_id, record)
             VALUES (2, 1, 1, 1, 1, '{}')",
        ),
    ],
};

const REVIEW_SLOT_VERDICTS: AppendOnlyTable = AppendOnlyTable {
    table: "review_slot_verdicts",
    seed: &["INSERT INTO review_slot_verdicts (slot_id, record) VALUES (1, '{}')"],
    row: "slot_id = 1",
    change: r#"record = '{"tampered":true}'"#,
    update_message: "review verdicts are immutable",
    delete_message: "review verdicts are immutable",
    replace_message: "review verdicts are immutable",
    replaces: &[(
        "slot_id",
        r#"INSERT OR REPLACE INTO review_slot_verdicts (slot_id, record)
           VALUES (1, '{"tampered":true}')"#,
    )],
};

const FINDING_PROMOTIONS: AppendOnlyTable = AppendOnlyTable {
    table: "finding_promotions",
    seed: &[
        "INSERT INTO finding_promotions (project_id, finding_id, deferral_id, ticket_id)
             VALUES (1, 'finding-1', 1, 1)",
    ],
    row: "project_id = 1 AND finding_id = 'finding-1'",
    change: "ticket_id = 9",
    update_message: "finding promotions are immutable",
    delete_message: "finding promotions are immutable",
    replace_message: "finding already promoted",
    replaces: &[
        (
            "project_id and finding_id",
            "INSERT OR REPLACE INTO finding_promotions
                 (project_id, finding_id, deferral_id, ticket_id)
             VALUES (1, 'finding-1', 2, 2)",
        ),
        (
            "deferral_id",
            "INSERT OR REPLACE INTO finding_promotions
                 (project_id, finding_id, deferral_id, ticket_id)
             VALUES (1, 'finding-2', 1, 2)",
        ),
        (
            "ticket_id",
            "INSERT OR REPLACE INTO finding_promotions
                 (project_id, finding_id, deferral_id, ticket_id)
             VALUES (1, 'finding-3', 2, 1)",
        ),
        (
            "the row identifier",
            "INSERT OR REPLACE INTO finding_promotions
                 (rowid, project_id, finding_id, deferral_id, ticket_id)
             VALUES (1, 9, 'finding-9', 9, 9)",
        ),
    ],
};

const REVIEW_EXECUTION_ATTEMPTS: AppendOnlyTable = AppendOnlyTable {
    table: "review_execution_attempts",
    seed: &["INSERT INTO review_execution_attempts
                 (id, ticket_id, review_id, attempt, outcome, verdicts, invalidations)
             VALUES (1, 1, NULL, 1, 'open', '[]', '[]')"],
    row: "id = 1",
    change: "outcome = 'failed'",
    update_message: "review attempts are immutable",
    delete_message: "review attempts are immutable",
    replace_message: "review attempts are immutable",
    replaces: &[
        (
            "id",
            "INSERT OR REPLACE INTO review_execution_attempts
                 (id, ticket_id, review_id, attempt, outcome, verdicts, invalidations)
             VALUES (1, 2, NULL, 1, 'failed', '[]', '[]')",
        ),
        (
            "ticket_id and attempt",
            "INSERT OR REPLACE INTO review_execution_attempts
                 (id, ticket_id, review_id, attempt, outcome, verdicts, invalidations)
             VALUES (2, 1, NULL, 1, 'failed', '[]', '[]')",
        ),
    ],
};

const TASK_OCCURRENCES: AppendOnlyTable = AppendOnlyTable {
    table: "task_occurrences",
    seed: &["INSERT INTO task_occurrences
                 (id, schedule_id, template_ticket_id, occurrence_ticket_id, window_at)
             VALUES (1, 1, 1, 2, '2026-01-01T00:00:00Z')"],
    row: "id = 1",
    change: "window_at = '2026-02-02T00:00:00Z'",
    update_message: "occurrence lineage is immutable",
    delete_message: "occurrence lineage is retained",
    replace_message: "occurrence lineage cannot be replaced",
    replaces: &[
        (
            "id",
            "INSERT OR REPLACE INTO task_occurrences
                 (id, schedule_id, template_ticket_id, occurrence_ticket_id, window_at)
             VALUES (1, 1, 3, 4, '2026-02-02T00:00:00Z')",
        ),
        (
            "occurrence_ticket_id",
            "INSERT OR REPLACE INTO task_occurrences
                 (id, schedule_id, template_ticket_id, occurrence_ticket_id, window_at)
             VALUES (2, 1, 3, 2, '2026-02-02T00:00:00Z')",
        ),
        (
            "template_ticket_id and window_at",
            "INSERT OR REPLACE INTO task_occurrences
                 (id, schedule_id, template_ticket_id, occurrence_ticket_id, window_at)
             VALUES (3, 1, 1, 5, '2026-01-01T00:00:00Z')",
        ),
    ],
};

const ATTENTION_ACKNOWLEDGEMENTS: AppendOnlyTable = AppendOnlyTable {
    table: "attention_acknowledgements",
    seed: &["INSERT INTO attention_acknowledgements
                 (id, item_id, item_version, who, acknowledged_at, snapshot)
             VALUES (1, 'item-1', 1, 'operator', '2026-01-01T00:00:00Z', '{}')"],
    row: "id = 1",
    change: "who = 'tampered'",
    update_message: "acknowledgement history is immutable",
    delete_message: "acknowledgement history is retained",
    replace_message: "acknowledgement history cannot be replaced",
    replaces: &[
        (
            "id",
            "INSERT OR REPLACE INTO attention_acknowledgements
                 (id, item_id, item_version, who, acknowledged_at, snapshot)
             VALUES (1, 'item-2', 1, 'tampered', '2026-01-01T00:00:00Z', '{}')",
        ),
        (
            "item_id and item_version",
            "INSERT OR REPLACE INTO attention_acknowledgements
                 (id, item_id, item_version, who, acknowledged_at, snapshot)
             VALUES (2, 'item-1', 1, 'tampered', '2026-01-01T00:00:00Z', '{}')",
        ),
    ],
};

const RUN_RECOVERIES: AppendOnlyTable = AppendOnlyTable {
    table: "run_recoveries",
    seed: &["INSERT INTO run_recoveries
                 (id, run_id, ruling_id, action, replacement_dispatch_request_id, sequence)
             VALUES (1, 1, 1, 'retry', 1, 1)"],
    row: "id = 1",
    change: "sequence = 9",
    update_message: "run recovery history is immutable",
    delete_message: "run recovery history is immutable",
    replace_message: "run recovery history is immutable",
    replaces: &[
        (
            "id",
            "INSERT OR REPLACE INTO run_recoveries
                 (id, run_id, ruling_id, action, replacement_dispatch_request_id, sequence)
             VALUES (1, 2, 2, 'operator_ruling', NULL, 1)",
        ),
        (
            "run_id and sequence",
            "INSERT OR REPLACE INTO run_recoveries
                 (id, run_id, ruling_id, action, replacement_dispatch_request_id, sequence)
             VALUES (2, 1, 2, 'operator_ruling', NULL, 1)",
        ),
        (
            "ruling_id",
            "INSERT OR REPLACE INTO run_recoveries
                 (id, run_id, ruling_id, action, replacement_dispatch_request_id, sequence)
             VALUES (3, 2, 1, 'operator_ruling', NULL, 1)",
        ),
        (
            "run_id for a retry",
            "INSERT OR REPLACE INTO run_recoveries
                 (id, run_id, ruling_id, action, replacement_dispatch_request_id, sequence)
             VALUES (4, 1, 3, 'retry', 2, 2)",
        ),
    ],
};

/// The version of the migration that added the replace guards.
const REPLACE_GUARDS_VERSION: i64 = 68;

/// The tables the replace-guards migration guards or completes; every
/// other append-only table already carried a full guard.
const GUARDED_BY_REPLACE_GUARDS_MIGRATION: [&AppendOnlyTable; 10] = [
    &AUDIT_EVENTS,
    &TIMELINE_EVENTS,
    &COMMENT_REVISIONS,
    &EVIDENCE_ITEMS,
    &PLAN_VERSIONS,
    &PLAN_VERSION_SPECS,
    &PLAN_VERSION_EDGES,
    &FINDING_PROMOTIONS,
    &REVIEW_EXECUTION_ATTEMPTS,
    &RUN_RECOVERIES,
];

/// A raw connection with the pragmas a careless writer would leave:
/// recursive triggers off, and no foreign key checks for the fixtures.
fn raw_connection(directory: &Path) -> Connection {
    let conn =
        Connection::open(directory.join("kanban.sqlite")).expect("the scratch database opens");
    conn.pragma_update(None, "foreign_keys", "OFF")
        .expect("foreign keys switch off");
    let recursive: i64 = conn
        .query_row("PRAGMA recursive_triggers", [], |row| row.get(0))
        .expect("the pragma is readable");
    assert_eq!(recursive, 0, "the raw connection must not recurse triggers");
    conn
}

fn snapshot(conn: &Connection, table: &str) -> Vec<Vec<Value>> {
    let mut statement = conn
        .prepare(&format!("SELECT * FROM {table} ORDER BY rowid"))
        .expect("the table is readable");
    let width = statement.column_count();
    statement
        .query_map([], |row| {
            (0..width).map(|index| row.get::<_, Value>(index)).collect()
        })
        .expect("the rows are readable")
        .collect::<Result<Vec<_>, _>>()
        .expect("the rows decode")
}

fn assert_refused(conn: &Connection, sql: &str, message: &str, attempt: &str) {
    let error = conn
        .execute(sql, [])
        .expect_err(&format!("the schema must refuse {attempt}"));
    assert!(
        error.to_string().contains(message),
        "{attempt} should abort with {message:?}, got: {error}"
    );
}

fn assert_refuses_rewrites(case: &AppendOnlyTable) {
    let (dir, mut database) = scratch_database();
    database
        .migrate(&AllowAllMigrations)
        .expect("the schema applies");
    let conn = raw_connection(dir.path());
    for statement in case.seed {
        conn.execute(statement, [])
            .expect("the fixture row commits");
    }
    let committed = snapshot(&conn, case.table);
    assert!(!committed.is_empty(), "{} holds committed rows", case.table);
    let table = case.table;

    assert_refused(
        &conn,
        &format!("UPDATE {table} SET {} WHERE {}", case.change, case.row),
        case.update_message,
        "an update",
    );
    assert_refused(
        &conn,
        &format!("DELETE FROM {table} WHERE {}", case.row),
        case.delete_message,
        "a delete",
    );
    assert_refused(
        &conn,
        &format!("DELETE FROM {table}"),
        case.delete_message,
        "a delete with no WHERE clause",
    );
    for (key, sql) in case.replaces {
        assert_refused(
            &conn,
            sql,
            case.replace_message,
            &format!("a replace on {key}"),
        );
    }

    assert_eq!(
        snapshot(&conn, table),
        committed,
        "{table} is unchanged by every refused attempt"
    );
}

#[test]
fn audit_events_refuse_rewrites_and_replacement() {
    assert_refuses_rewrites(&AUDIT_EVENTS);
}

#[test]
fn timeline_events_refuse_rewrites_and_replacement() {
    assert_refuses_rewrites(&TIMELINE_EVENTS);
}

#[test]
fn comment_revisions_refuse_rewrites_and_replacement() {
    assert_refuses_rewrites(&COMMENT_REVISIONS);
}

#[test]
fn rulings_refuse_rewrites_and_replacement() {
    assert_refuses_rewrites(&RULINGS);
}

#[test]
fn deferrals_refuse_rewrites_and_replacement() {
    assert_refuses_rewrites(&DEFERRALS);
}

#[test]
fn evidence_items_refuse_rewrites_and_replacement() {
    assert_refuses_rewrites(&EVIDENCE_ITEMS);
}

#[test]
fn plan_versions_refuse_rewrites_and_replacement() {
    assert_refuses_rewrites(&PLAN_VERSIONS);
}

#[test]
fn plan_version_specs_refuse_rewrites_and_replacement() {
    assert_refuses_rewrites(&PLAN_VERSION_SPECS);
}

#[test]
fn plan_version_edges_refuse_rewrites_and_replacement() {
    assert_refuses_rewrites(&PLAN_VERSION_EDGES);
}

#[test]
fn submissions_refuse_rewrites_and_replacement() {
    assert_refuses_rewrites(&SUBMISSIONS);
}

#[test]
fn review_slot_verdicts_refuse_rewrites_and_replacement() {
    assert_refuses_rewrites(&REVIEW_SLOT_VERDICTS);
}

#[test]
fn finding_promotions_refuse_rewrites_and_replacement() {
    assert_refuses_rewrites(&FINDING_PROMOTIONS);
}

#[test]
fn review_execution_attempts_refuse_rewrites_and_replacement() {
    assert_refuses_rewrites(&REVIEW_EXECUTION_ATTEMPTS);
}

#[test]
fn task_occurrences_refuse_rewrites_and_replacement() {
    assert_refuses_rewrites(&TASK_OCCURRENCES);
}

#[test]
fn attention_acknowledgements_refuse_rewrites_and_replacement() {
    assert_refuses_rewrites(&ATTENTION_ACKNOWLEDGEMENTS);
}

#[test]
fn run_recoveries_refuse_rewrites_and_replacement() {
    assert_refuses_rewrites(&RUN_RECOVERIES);
}

/// Rows a populated database holds before the guards exist: every
/// parent the guarded tables reference, so foreign key checks pass.
const PARENT_ROWS: &[&str] = &[
    "INSERT INTO projects
         (code, name, repository, seed_workspace, default_branch, herdr_workspace, version)
     VALUES ('CORE', 'Control plane', '/repositories/kanban', '/workspaces/kanban.seed',
             'main', 'kanban.seed', 1)",
    "INSERT INTO tickets
         (project_id, number, kind, priority, state, title, criteria,
          subtype, mode, completion, version)
     VALUES (1, 1, 'task', 'normal', 'draft', 'One slice', '[]',
             'operational', 'human', '[\"done\"]', 1)",
    "INSERT INTO comments (id, project_id, entity_kind, entity_id, version)
     VALUES (1, '1', 'ticket', '1', 1)",
    "INSERT INTO plans (id, project_id, number, state, version)
     VALUES (1, 1, 1, 'draft', 1)",
    "INSERT INTO rulings (id, project_id, summary) VALUES (1, 'kan', 'parent')",
    "INSERT INTO deferrals (id, project_id, finding_id, reason)
     VALUES (1, 'kan', 'parent', 'parent')",
    "INSERT INTO dispatch_requests
         (id, project_id, ticket_id, status, priority, ready, harness, model,
          usage_pool, created_at, version)
     VALUES (1, 1, 1, 'claimed', 'normal', 1, 'harness', 'model', 'pool', 0, 1)",
    "INSERT INTO runs
         (id, project_id, ticket_id, dispatch_request_id, status,
          requested_name, requested_harness, requested_model, requested_effort,
          requested_usage_pool, effective_name, effective_harness, effective_model,
          effective_effort, effective_usage_pool, fallback, created_at, version)
     VALUES (1, 1, 1, 1, 'executing', 'name', 'harness', 'model', 'effort', 'pool',
             'name', 'harness', 'model', 'effort', 'pool', 0, 0, 1)",
];

fn trigger_names(conn: &Connection, table: &str) -> Vec<String> {
    let mut statement = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'trigger' AND tbl_name = ?1")
        .expect("sqlite_master is readable");
    statement
        .query_map([table], |row| row.get(0))
        .expect("the triggers are readable")
        .collect::<Result<Vec<_>, _>>()
        .expect("the names decode")
}

#[test]
fn replacement_guards_apply_to_a_populated_database_from_the_previous_version() {
    let (dir, mut database) = scratch_database();
    crate::migrations::apply_through(&database.connection(), REPLACE_GUARDS_VERSION - 1)
        .expect("the previous schema applies");
    let conn = raw_connection(dir.path());
    conn.pragma_update(None, "foreign_keys", "ON")
        .expect("foreign keys switch on for honest fixtures");
    for statement in PARENT_ROWS {
        conn.execute(statement, []).expect("the parent row commits");
    }
    for case in GUARDED_BY_REPLACE_GUARDS_MIGRATION {
        for statement in case.seed {
            conn.execute(statement, [])
                .expect("the fixture row commits");
        }
    }
    let before: Vec<_> = GUARDED_BY_REPLACE_GUARDS_MIGRATION
        .iter()
        .map(|case| snapshot(&conn, case.table))
        .collect();
    let guards_before: Vec<_> = GUARDED_BY_REPLACE_GUARDS_MIGRATION
        .iter()
        .map(|case| trigger_names(&conn, case.table).len())
        .collect();

    let report = database
        .migrate(&AllowAllMigrations)
        .expect("the migration applies to a populated database");

    assert_eq!(
        report.applied,
        (REPLACE_GUARDS_VERSION..=LATEST_SCHEMA_VERSION).collect::<Vec<_>>()
    );
    for (index, case) in GUARDED_BY_REPLACE_GUARDS_MIGRATION.iter().enumerate() {
        let after = snapshot(&conn, case.table);
        if case.table == "audit_events" {
            assert_eq!(
                after[..before[index].len()],
                before[index][..],
                "audit_events keeps every earlier row in order"
            );
        } else {
            assert_eq!(after, before[index], "{} keeps every row", case.table);
        }
        assert!(
            trigger_names(&conn, case.table).len() > guards_before[index],
            "{} gains a trigger",
            case.table
        );
    }
    conn.pragma_update(None, "foreign_keys", "OFF")
        .expect("foreign keys switch off again");
    for case in GUARDED_BY_REPLACE_GUARDS_MIGRATION {
        for (key, sql) in case.replaces {
            assert_refused(
                &conn,
                sql,
                case.replace_message,
                &format!("a replace on {} {key}", case.table),
            );
        }
    }
}
