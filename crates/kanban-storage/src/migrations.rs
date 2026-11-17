//! Forward-only migrations from an empty schema.

use rusqlite::{Connection, OptionalExtension};

use crate::db::WriteSpan;
use crate::error::StorageError;

/// One embedded, forward-only SQL migration. Versions are strictly
/// increasing and no migration is ever reverted or rewritten.
pub struct Migration {
    /// The migration version; also the file prefix.
    pub version: i64,
    /// The human name, matching the file stem.
    pub name: &'static str,
    /// The SQL applied inside one transaction.
    sql: &'static str,
    /// What the migration does to the oldest build that may open the
    /// database. Every entry chooses; there is no default.
    classification: Classification,
}

/// How a migration changes which builds may open the database.
///
/// A build at or above the recorded minimum may open a database that
/// holds newer migrations it does not know, so a migration is
/// additive only when such a build keeps working on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Classification {
    /// Leaves the minimum where it is: a new table, a new nullable or
    /// defaulted column, a new index, a trigger that refuses nothing
    /// an earlier build writes, or an in-place data repair.
    Additive,
    /// Raises the minimum to the migration's own version: it rebuilds
    /// a table, removes or renames a table, column, index, or row set
    /// an earlier build reads, or adds a refusal an earlier build
    /// would trip.
    RaisesMinimum,
}

/// A migration that is about to be applied, as seen by the
/// pre-migration hook.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PendingMigration {
    /// The migration version.
    pub version: i64,
    /// The human name.
    pub name: &'static str,
}

/// The seam a cautious caller uses to gate schema change: it
/// refuses to proceed without a verified backup.
pub trait PreMigrationHook {
    /// Runs once before any pending migration is applied. Returning
    /// an error aborts the run and leaves the schema untouched.
    fn before_migrate(&self, pending: &[PendingMigration]) -> Result<(), StorageError>;
}

/// Runs migrations without taking a verified backup. Tests and
/// greenfield installs that pre-seed backups use this.
pub struct AllowAllMigrations;

impl PreMigrationHook for AllowAllMigrations {
    fn before_migrate(&self, _pending: &[PendingMigration]) -> Result<(), StorageError> {
        Ok(())
    }
}

/// What a migration run did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct MigrationReport {
    /// Versions applied by this run, in order.
    pub applied: Vec<i64>,
}

/// Every known migration, embedded at build time in strictly
/// increasing version order.
const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        name: "initial schema",
        sql: include_str!("../migrations/0001_initial_schema.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 2,
        name: "initiatives",
        sql: include_str!("../migrations/0002_initiatives.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 3,
        name: "timeline envelope",
        sql: include_str!("../migrations/0003_timeline_envelope.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 4,
        name: "comments",
        sql: include_str!("../migrations/0004_comments.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 5,
        name: "rulings and deferrals",
        sql: include_str!("../migrations/0005_rulings_deferrals.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 6,
        name: "idempotency outcomes",
        sql: include_str!("../migrations/0006_idempotency.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 7,
        name: "timeline scope",
        sql: include_str!("../migrations/0007_timeline_scope.sql"),
        // Drops the project-recorded timeline index for a scope-led one.
        classification: Classification::RaisesMinimum,
    },
    Migration {
        version: 8,
        name: "evidence",
        sql: include_str!("../migrations/0008_evidence.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 9,
        name: "projects",
        sql: include_str!("../migrations/0009_projects.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 10,
        name: "herdr_settings",
        sql: include_str!("../migrations/0010_herdr_settings.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 11,
        name: "plans",
        sql: include_str!("../migrations/0011_plans.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 12,
        name: "plan versions append-only",
        sql: include_str!("../migrations/0012_plan_versions_append_only.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 13,
        name: "workspaces",
        sql: include_str!("../migrations/0013_workspaces.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 14,
        name: "specs",
        sql: include_str!("../migrations/0014_specs.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 15,
        name: "project Herdr workspace binding",
        sql: include_str!("../migrations/0015_project_herdr_binding.sql"),
        // Rebuilds projects to drop its uniqueness rule.
        classification: Classification::RaisesMinimum,
    },
    Migration {
        version: 16,
        name: "workspace unlanded guard",
        sql: include_str!("../migrations/0016_workspace_unlanded.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 17,
        name: "project timeline identity",
        sql: include_str!("../migrations/0017_project_timeline_identity.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 18,
        name: "supersession unique",
        sql: include_str!("../migrations/0018_supersession_unique.sql"),
        // Unique successor indexes refuse duplicates earlier builds wrote.
        classification: Classification::RaisesMinimum,
    },
    Migration {
        version: 19,
        name: "workspace detached head",
        sql: include_str!("../migrations/0019_workspace_detached_head.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 20,
        name: "tickets",
        sql: include_str!("../migrations/0020_tickets.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 21,
        name: "workspace unobserved health",
        sql: include_str!("../migrations/0021_workspace_unobserved_health.sql"),
        // Rebuilds workspaces to relax its health columns.
        classification: Classification::RaisesMinimum,
    },
    Migration {
        version: 22,
        name: "ticket dependencies",
        sql: include_str!("../migrations/0022_ticket_dependencies.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 23,
        name: "tickets bug qualification",
        sql: include_str!("../migrations/0023_tickets_bug_qualification.sql"),
        // Shape triggers refuse Bug inserts that earlier builds wrote.
        classification: Classification::RaisesMinimum,
    },
    Migration {
        version: 24,
        name: "task fields",
        sql: include_str!("../migrations/0024_task_fields.sql"),
        // Rebuilds tickets with per-kind field bounds.
        classification: Classification::RaisesMinimum,
    },
    Migration {
        version: 25,
        name: "lanes",
        sql: include_str!("../migrations/0025_lanes.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 26,
        name: "execution profiles",
        sql: include_str!("../migrations/0026_execution_profiles.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 27,
        name: "capacity",
        sql: include_str!("../migrations/0027_capacity.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 28,
        name: "tickets pinned version",
        sql: include_str!("../migrations/0028_tickets_pinned_version.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 29,
        name: "ticket graph proposals",
        sql: include_str!("../migrations/0029_ticket_graph_proposals.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 30,
        name: "tickets predecessor",
        sql: include_str!("../migrations/0030_tickets_predecessor.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 31,
        name: "dispatch requests",
        sql: include_str!("../migrations/0031_dispatch_requests.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 32,
        name: "schedules",
        sql: include_str!("../migrations/0032_schedules.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 33,
        name: "runs",
        sql: include_str!("../migrations/0033_runs.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 34,
        name: "capabilities",
        sql: include_str!("../migrations/0034_capabilities.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 35,
        name: "saved views",
        sql: include_str!("../migrations/0035_saved_views.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 36,
        name: "ticket review configurations",
        sql: include_str!("../migrations/0036_ticket_review_configurations.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 37,
        name: "submissions",
        sql: include_str!("../migrations/0037_submissions.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 38,
        name: "clone creation intents",
        sql: include_str!("../migrations/0038_clone_creation_intents.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 39,
        name: "review execution",
        sql: include_str!("../migrations/0039_review_execution.sql"),
        // Drops the open-dispatch index and replaces it with a narrower one.
        classification: Classification::RaisesMinimum,
    },
    Migration {
        version: 40,
        name: "finding promotions",
        sql: include_str!("../migrations/0040_finding_promotions.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 41,
        name: "criterion bindings",
        sql: include_str!("../migrations/0041_criterion_bindings.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 42,
        name: "gate revalidation",
        sql: include_str!("../migrations/0042_gate_revalidation.sql"),
        // Rebuilds review_executions to widen its checks.
        classification: Classification::RaisesMinimum,
    },
    Migration {
        version: 43,
        name: "landings",
        sql: include_str!("../migrations/0043_landings.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 44,
        name: "recurrence",
        sql: include_str!("../migrations/0044_recurrence.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 45,
        name: "attention inbox",
        sql: include_str!("../migrations/0045_attention.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 46,
        name: "run recovery",
        sql: include_str!("../migrations/0046_run_recovery.sql"),
        // Drops the review-slot dispatch index and replaces it with a narrower one.
        classification: Classification::RaisesMinimum,
    },
    Migration {
        version: 47,
        name: "submitted run settlement",
        sql: include_str!("../migrations/0047_submitted_run_settlement.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 48,
        name: "resume delivery",
        sql: include_str!("../migrations/0048_resume_delivery.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 49,
        name: "shell preferences",
        sql: include_str!("../migrations/0049_shell_preferences.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 50,
        name: "voided approvals",
        sql: include_str!("../migrations/0050_voided_approvals.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 51,
        name: "landing command fingerprint",
        sql: include_str!("../migrations/0051_landing_command_fingerprint.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 52,
        name: "walkthrough bindings",
        sql: include_str!("../migrations/0052_walkthrough_bindings.sql"),
        // Rebuilds criterion_bindings to carry walkthrough bindings.
        classification: Classification::RaisesMinimum,
    },
    Migration {
        version: 53,
        name: "linear issue model",
        sql: include_str!("../migrations/0053_linear_issue_model.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 54,
        name: "linear issue relaxation",
        sql: include_str!("../migrations/0054_linear_issue_relaxation.sql"),
        // Rebuilds tickets to relax its kind checks and add issue columns.
        classification: Classification::RaisesMinimum,
    },
    Migration {
        version: 55,
        name: "duplicate ticket state",
        sql: include_str!("../migrations/0055_duplicate_ticket_state.sql"),
        // Rebuilds tickets so its state check accepts duplicate.
        classification: Classification::RaisesMinimum,
    },
    Migration {
        version: 56,
        name: "comment author",
        sql: include_str!("../migrations/0056_comment_author.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 57,
        name: "project auto close setting",
        sql: include_str!("../migrations/0057_project_auto_close_setting.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 58,
        name: "comment thread",
        sql: include_str!("../migrations/0058_comment_thread.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 59,
        name: "issue assignee",
        sql: include_str!("../migrations/0059_issue_assignee.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 60,
        name: "linear issue fidelity",
        sql: include_str!("../migrations/0060_linear_issue_fidelity.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 61,
        name: "loose issue dates",
        sql: include_str!("../migrations/0061_loose_issue_dates.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 62,
        name: "canonical comment addresses",
        sql: include_str!("../migrations/0062_canonical_comment_addresses.sql"),
        // Rewrites comment addresses and may drop and re-add target_key.
        classification: Classification::RaisesMinimum,
    },
    Migration {
        version: 63,
        name: "block edges share dependencies",
        sql: include_str!("../migrations/0063_block_edges_share_dependencies.sql"),
        // Deletes the blocks rows that moved out of issue_relations.
        classification: Classification::RaisesMinimum,
    },
    Migration {
        version: 64,
        name: "task checklist repair",
        sql: include_str!("../migrations/0064_task_checklist_repair.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 65,
        name: "project close sub-issues setting",
        sql: include_str!("../migrations/0065_project_close_sub_issues_setting.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 66,
        name: "label milestone name case",
        sql: include_str!("../migrations/0066_label_milestone_name_case.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 67,
        name: "issue creator",
        sql: include_str!("../migrations/0067_issue_creator.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 68,
        name: "append-only replace guards",
        sql: include_str!("../migrations/0068_append_only_replace_guards.sql"),
        classification: Classification::Additive,
    },
    Migration {
        version: 69,
        name: "reader minimum",
        sql: include_str!("../migrations/0069_reader_minimum.sql"),
        classification: Classification::Additive,
    },
];

/// The version a fully migrated database reports: the last entry in
/// `MIGRATIONS`. Callers that must name the current schema derive it
/// here rather than repeating the number, so adding a migration
/// cannot leave a stale expectation behind.
pub const LATEST_SCHEMA_VERSION: i64 = MIGRATIONS[MIGRATIONS.len() - 1].version;

/// Applies every pending migration, newest last. A database that
/// holds migrations this build does not know opens untouched when this
/// build is at or above the oldest reader the database records, and is
/// refused otherwise; any other history this build does not recognise
/// is refused.
pub(crate) fn run(
    conn: &Connection,
    hook: &dyn PreMigrationHook,
) -> Result<MigrationReport, StorageError> {
    ensure_bookkeeping(conn)?;
    let applied = applied_versions(conn)?;
    let known = MIGRATIONS
        .iter()
        .zip(&applied)
        .all(|(migration, version)| migration.version == *version);
    if !known {
        return Err(StorageError::HistoryMismatch { applied });
    }
    if let Some(minimum) = stored_minimum(conn)?
        && minimum > LATEST_SCHEMA_VERSION
    {
        return Err(StorageError::BuildTooOld {
            minimum,
            build: LATEST_SCHEMA_VERSION,
            backups: backups_directory(conn)?,
        });
    }
    if applied.len() > MIGRATIONS.len() {
        return Ok(MigrationReport::default());
    }

    let pending = &MIGRATIONS[applied.len()..];
    if pending.is_empty() {
        return Ok(MigrationReport::default());
    }

    let visible: Vec<PendingMigration> = pending
        .iter()
        .map(|migration| PendingMigration {
            version: migration.version,
            name: migration.name,
        })
        .collect();
    hook.before_migrate(&visible)?;

    let mut report = MigrationReport::default();
    for migration in pending {
        apply_one(conn, migration)?;
        report.applied.push(migration.version);
    }
    Ok(report)
}

/// The oldest build that may open the database, or `None` before the
/// migration that records it has run.
fn stored_minimum(conn: &Connection) -> Result<Option<i64>, StorageError> {
    if !has_reader_minimum(conn)? {
        return Ok(None);
    }
    Ok(conn
        .query_row(
            "SELECT minimum_version FROM reader_minimum WHERE id = 1",
            [],
            |row| row.get(0),
        )
        .optional()?)
}

fn has_reader_minimum(conn: &Connection) -> Result<bool, StorageError> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master
                        WHERE type = 'table' AND name = 'reader_minimum')",
        [],
        |row| row.get(0),
    )?)
}

/// Where the verified pre-migration backups live: the backups
/// directory beside the database file.
fn backups_directory(conn: &Connection) -> Result<std::path::PathBuf, StorageError> {
    let file = crate::backup::main_database_file(conn)?;
    let root = file
        .as_deref()
        .and_then(std::path::Path::parent)
        .unwrap_or_else(|| std::path::Path::new("."));
    Ok(crate::paths::backups_dir(root))
}

/// Keeps the recorded minimum in step with `migration`, inside the
/// migration's own transaction. The migration that creates the record
/// seeds it with the newest raising migration up to itself; a later
/// raising migration sets it to its own version; an additive one
/// leaves it. The minimum only rises, so a migration re-applied after
/// a newer one has already raised it leaves the higher value.
fn record_minimum(conn: &Connection, migration: &Migration) -> Result<(), StorageError> {
    if !has_reader_minimum(conn)? {
        return Ok(());
    }
    if stored_minimum(conn)?.is_none() {
        let seed = MIGRATIONS
            .iter()
            .filter(|entry| {
                entry.version <= migration.version
                    && entry.classification == Classification::RaisesMinimum
            })
            .map(|entry| entry.version)
            .max()
            .unwrap_or(0);
        conn.execute(
            "INSERT INTO reader_minimum (id, minimum_version) VALUES (1, ?1)",
            [seed],
        )?;
    } else if migration.classification == Classification::RaisesMinimum {
        conn.execute(
            "UPDATE reader_minimum SET minimum_version = ?1
             WHERE id = 1 AND minimum_version < ?1",
            [migration.version],
        )?;
    }
    Ok(())
}

/// Applies every migration up to and including `version`, for tests
/// that must fabricate the state an older schema left behind.
#[cfg(any(test, feature = "test-support"))]
pub fn apply_through(conn: &Connection, version: i64) -> Result<(), StorageError> {
    ensure_bookkeeping(conn)?;
    for migration in MIGRATIONS.iter().filter(|entry| entry.version <= version) {
        apply_one(conn, migration)?;
    }
    Ok(())
}

/// Creates the runner's own bookkeeping table. It records state,
/// not domain history, so it exists outside the migration files.
fn ensure_bookkeeping(conn: &Connection) -> Result<(), StorageError> {
    conn.execute(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
             version    INTEGER PRIMARY KEY,
             name       TEXT NOT NULL,
             applied_at TEXT NOT NULL
                 DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
         )",
        [],
    )?;
    Ok(())
}

/// The applied versions, ascending.
fn applied_versions(conn: &Connection) -> Result<Vec<i64>, StorageError> {
    let mut statement = conn.prepare("SELECT version FROM schema_migrations ORDER BY version")?;
    let versions = statement
        .query_map([], |row| row.get::<_, i64>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(versions)
}

/// The applied schema version, or 0 before any migration has run.
///
/// The bookkeeping table itself first appears during the earliest
/// migration, so a database that has not migrated yet has no table
/// to read: its absence reads as version 0, as does an empty table.
pub(crate) fn current_schema_version_from(conn: &Connection) -> Result<i64, StorageError> {
    let version: Option<i64> = conn
        .query_row("SELECT MAX(version) FROM schema_migrations", [], |row| {
            row.get(0)
        })
        .unwrap_or(None);
    Ok(version.unwrap_or(0))
}

/// Applies one migration and records it in the same write: either
/// the schema change and its bookkeeping land together or neither
/// does.
///
/// A migration may rebuild a table other rows still reference, which
/// SQLite only allows with foreign key enforcement off. Enforcement
/// is therefore suspended around the span — the pragma is a no-op
/// inside a transaction, so it toggles before the span opens — and a
/// foreign key check inside the span refuses to commit a schema that
/// left any reference dangling, so the off window never widens past
/// one validated migration.
fn apply_one(conn: &Connection, migration: &Migration) -> Result<(), StorageError> {
    conn.execute_batch("PRAGMA foreign_keys = OFF")
        .map_err(|source| StorageError::Migration {
            version: migration.version,
            name: migration.name,
            source,
        })?;
    let outcome = apply_inside_span(conn, migration);
    conn.execute_batch("PRAGMA foreign_keys = ON")
        .map_err(|source| StorageError::Migration {
            version: migration.version,
            name: migration.name,
            source,
        })?;
    outcome
}

/// Apply one migration inside its span, with the foreign key check
/// that gates the commit.
fn apply_inside_span(conn: &Connection, migration: &Migration) -> Result<(), StorageError> {
    let span = WriteSpan::begin(conn)?;
    if migration.version == 53 {
        crate::linear_issue_migration::apply_linear_issue_model_in_span(&span).map_err(
            |source| StorageError::Migration {
                version: migration.version,
                name: migration.name,
                source,
            },
        )?;
    } else if migration.version == 54 {
        crate::linear_issue_migration::apply_linear_issue_relaxation_in_span(&span).map_err(
            |source| StorageError::Migration {
                version: migration.version,
                name: migration.name,
                source,
            },
        )?;
    } else if migration.version == 55 {
        crate::linear_issue_migration::apply_duplicate_ticket_state_in_span(&span).map_err(
            |source| StorageError::Migration {
                version: migration.version,
                name: migration.name,
                source,
            },
        )?;
    } else if migration.version == 56 {
        crate::linear_issue_migration::apply_comment_author_column_in_span(&span).map_err(
            |source| StorageError::Migration {
                version: migration.version,
                name: migration.name,
                source,
            },
        )?;
    } else if migration.version == 57 {
        crate::linear_issue_migration::apply_project_auto_close_setting_in_span(&span).map_err(
            |source| StorageError::Migration {
                version: migration.version,
                name: migration.name,
                source,
            },
        )?;
    } else if migration.version == 58 {
        crate::linear_issue_migration::apply_comment_thread_columns_in_span(&span).map_err(
            |source| StorageError::Migration {
                version: migration.version,
                name: migration.name,
                source,
            },
        )?;
    } else if migration.version == 59 {
        crate::linear_issue_migration::apply_issue_assignee_column_in_span(&span).map_err(
            |source| StorageError::Migration {
                version: migration.version,
                name: migration.name,
                source,
            },
        )?;
    } else if migration.version == 60 {
        crate::linear_issue_migration::apply_linear_issue_fidelity_in_span(&span).map_err(
            |source| StorageError::Migration {
                version: migration.version,
                name: migration.name,
                source,
            },
        )?;
    } else if migration.version == 61 {
        crate::linear_issue_migration::apply_loose_issue_date_normalisation(&span).map_err(
            |source| StorageError::Migration {
                version: migration.version,
                name: migration.name,
                source,
            },
        )?;
    } else if migration.version == 62 {
        crate::linear_issue_migration::apply_canonical_comment_addresses_in_span(&span).map_err(
            |source| StorageError::Migration {
                version: migration.version,
                name: migration.name,
                source,
            },
        )?;
    } else if migration.version == 64 {
        crate::linear_issue_migration::apply_task_checklist_repair_in_span(&span).map_err(
            |source| StorageError::Migration {
                version: migration.version,
                name: migration.name,
                source,
            },
        )?;
    } else if migration.version == 65 {
        crate::linear_issue_migration::apply_project_close_sub_issues_setting_in_span(&span)
            .map_err(|source| StorageError::Migration {
                version: migration.version,
                name: migration.name,
                source,
            })?;
    } else if migration.version == 67 {
        crate::linear_issue_migration::apply_issue_creator_column_in_span(&span).map_err(
            |source| StorageError::Migration {
                version: migration.version,
                name: migration.name,
                source,
            },
        )?;
    } else {
        span.execute_batch(migration.sql)
            .map_err(|source| StorageError::Migration {
                version: migration.version,
                name: migration.name,
                source,
            })?;
    }
    crate::audit::insert_event(
        &span,
        "migration.applied",
        &serde_json::json!({ "version": migration.version, "name": migration.name }),
    )?;
    span.execute(
        "INSERT INTO schema_migrations (version, name) VALUES (?1, ?2)",
        rusqlite::params![migration.version, migration.name],
    )?;
    record_minimum(&span, migration)?;
    let mut statement =
        span.prepare("PRAGMA foreign_key_check")
            .map_err(|source| StorageError::Migration {
                version: migration.version,
                name: migration.name,
                source,
            })?;
    let violations = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })
        .map_err(|source| StorageError::Migration {
            version: migration.version,
            name: migration.name,
            source,
        })?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|source| StorageError::Migration {
            version: migration.version,
            name: migration.name,
            source,
        })?;
    drop(statement);
    if let Some((table, rowid)) = violations.first() {
        return Err(StorageError::ForeignKeyCheck {
            version: migration.version,
            name: migration.name,
            table: table.clone(),
            rowid: *rowid,
        });
    }
    span.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use crate::db::Database;
    use crate::error::StorageError;
    use crate::migrations::{
        AllowAllMigrations, Classification, LATEST_SCHEMA_VERSION, MIGRATIONS, Migration,
        MigrationReport, PendingMigration, PreMigrationHook, apply_one, apply_through,
    };
    use crate::test_support::scratch_database;

    /// Records every call so tests can observe hook invocations.
    struct RecordingHook {
        calls: RefCell<Vec<Vec<PendingMigration>>>,
    }

    impl PreMigrationHook for RecordingHook {
        fn before_migrate(&self, pending: &[PendingMigration]) -> Result<(), StorageError> {
            self.calls.borrow_mut().push(pending.to_vec());
            Ok(())
        }
    }

    /// Refuses to proceed, standing in for the verified-backup gate.
    struct RefusingHook;

    impl PreMigrationHook for RefusingHook {
        fn before_migrate(&self, _pending: &[PendingMigration]) -> Result<(), StorageError> {
            Err(StorageError::HookRefused {
                reason: "no verified backup".to_string(),
            })
        }
    }

    #[test]
    fn known_migrations_are_strictly_increasing() {
        for pair in MIGRATIONS.windows(2) {
            assert!(pair[0].version < pair[1].version);
        }
    }

    /// Every landed migration whose header carries a
    /// four-digit identifier must name the version the registry embeds.
    #[test]
    fn embedded_migration_headers_name_their_landed_identifiers() {
        for migration in MIGRATIONS {
            let first_line = migration
                .sql
                .lines()
                .next()
                .expect("migration SQL is non-empty");
            let Some(rest) = first_line.strip_prefix("-- ") else {
                continue;
            };
            let Some((digits, _)) = rest.split_once(' ') else {
                continue;
            };
            if digits.len() != 4 || !digits.chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            assert_eq!(
                digits,
                format!("{:04}", migration.version),
                "migration {} header names the wrong identifier",
                migration.version
            );
        }
    }

    #[test]
    fn migrate_applies_every_known_migration_from_empty() {
        let (_dir, mut database) = scratch_database();

        let report = database
            .migrate(&AllowAllMigrations)
            .expect("the migrations apply");

        assert_eq!(
            report,
            MigrationReport {
                applied: (1..=crate::migrations::LATEST_SCHEMA_VERSION).collect::<Vec<_>>()
            }
        );
        assert_eq!(
            database
                .connection()
                .query_row("SELECT version, name FROM schema_migrations", [], |row| {
                    Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
                })
                .expect("the bookkeeping row is readable"),
            (1, "initial schema".to_string())
        );
        let versions: Vec<i64> = database
            .connection()
            .prepare("SELECT version FROM schema_migrations ORDER BY version")
            .expect("bookkeeping is readable")
            .query_map([], |row| row.get(0))
            .expect("the query runs")
            .collect::<Result<Vec<_>, _>>()
            .expect("versions decode");
        assert_eq!(
            versions,
            (1..=crate::migrations::LATEST_SCHEMA_VERSION).collect::<Vec<_>>()
        );
        for table in [
            "audit_events",
            "timeline_events",
            "initiatives",
            "comments",
            "comment_revisions",
            "rulings",
            "deferrals",
            "idempotency_outcomes",
            "evidence_items",
            "projects",
            "herdr_global_defaults",
            "herdr_project_settings",
            "plans",
            "plan_specs",
            "plan_edges",
            "plan_versions",
            "plan_version_specs",
            "plan_version_edges",
            "workspaces",
            "lanes",
            "specs",
            "spec_versions",
            "tickets",
            "ticket_dependencies",
            "ticket_blockers",
            "supersession_duplicate_quarantine",
            "execution_profiles",
            "dispatch_requests",
            "schedules",
            "capabilities",
            "saved_views",
        ] {
            let present: i64 = database
                .connection()
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
                    [table],
                    |row| row.get(0),
                )
                .expect("sqlite_master is readable");
            assert_eq!(present, 1, "{table} should exist");
        }
    }

    #[test]
    fn migrate_again_applies_nothing() {
        let (_dir, mut database) = scratch_database();
        database
            .migrate(&AllowAllMigrations)
            .expect("the first run applies");

        let report = database
            .migrate(&AllowAllMigrations)
            .expect("the second run succeeds");

        assert_eq!(
            report,
            MigrationReport {
                applied: Vec::new()
            }
        );
    }

    #[test]
    fn applied_migrations_are_recorded_as_audit_events() {
        let (_dir, mut database) = scratch_database();
        database
            .migrate(&AllowAllMigrations)
            .expect("the migrations apply");

        let conn = database.connection();
        let mut statement = conn
            .prepare("SELECT id, kind, detail FROM audit_events ORDER BY id")
            .expect("the audit trail is readable");
        let events: Vec<(i64, String, String)> = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .expect("the audit query runs")
            .collect::<Result<Vec<_>, _>>()
            .expect("the audit rows decode");
        assert_eq!(
            events.len(),
            MIGRATIONS.len(),
            "one event per applied migration"
        );
        assert_eq!(events[0].1, "migration.applied");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&events[0].2).expect("the detail is JSON"),
            serde_json::json!({ "version": 1, "name": "initial schema" })
        );
        assert_eq!(events[1].1, "migration.applied");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&events[1].2).expect("the detail is JSON"),
            serde_json::json!({ "version": 2, "name": "initiatives" })
        );
        assert_eq!(events[2].1, "migration.applied");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&events[2].2).expect("the detail is JSON"),
            serde_json::json!({ "version": 3, "name": "timeline envelope" })
        );
        assert_eq!(events[3].1, "migration.applied");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&events[3].2).expect("the detail is JSON"),
            serde_json::json!({ "version": 4, "name": "comments" })
        );
        assert_eq!(events[4].1, "migration.applied");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&events[4].2).expect("the detail is JSON"),
            serde_json::json!({ "version": 5, "name": "rulings and deferrals" })
        );
        assert_eq!(events[5].1, "migration.applied");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&events[5].2).expect("the detail is JSON"),
            serde_json::json!({ "version": 6, "name": "idempotency outcomes" })
        );
        assert_eq!(events[6].1, "migration.applied");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&events[6].2).expect("the detail is JSON"),
            serde_json::json!({ "version": 7, "name": "timeline scope" })
        );
        assert_eq!(events[7].1, "migration.applied");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&events[7].2).expect("the detail is JSON"),
            serde_json::json!({ "version": 8, "name": "evidence" })
        );
        assert_eq!(events[8].1, "migration.applied");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&events[8].2).expect("the detail is JSON"),
            serde_json::json!({ "version": 9, "name": "projects" })
        );
        assert_eq!(events[9].1, "migration.applied");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&events[9].2).expect("the detail is JSON"),
            serde_json::json!({ "version": 10, "name": "herdr_settings" })
        );
        assert_eq!(events[10].1, "migration.applied");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&events[10].2).expect("the detail is JSON"),
            serde_json::json!({ "version": 11, "name": "plans" })
        );
        assert_eq!(events[11].1, "migration.applied");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&events[11].2).expect("the detail is JSON"),
            serde_json::json!({ "version": 12, "name": "plan versions append-only" })
        );
        assert_eq!(events[12].1, "migration.applied");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&events[12].2).expect("the detail is JSON"),
            serde_json::json!({ "version": 13, "name": "workspaces" })
        );
        assert_eq!(events[13].1, "migration.applied");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&events[13].2).expect("the detail is JSON"),
            serde_json::json!({ "version": 14, "name": "specs" })
        );
        assert_eq!(events[14].1, "migration.applied");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&events[14].2).expect("the detail is JSON"),
            serde_json::json!({ "version": 15, "name": "project Herdr workspace binding" })
        );
        assert_eq!(events[15].1, "migration.applied");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&events[15].2).expect("the detail is JSON"),
            serde_json::json!({ "version": 16, "name": "workspace unlanded guard" })
        );
        assert_eq!(events[16].1, "migration.applied");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&events[16].2).expect("the detail is JSON"),
            serde_json::json!({ "version": 17, "name": "project timeline identity" })
        );
        assert_eq!(events[17].1, "migration.applied");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&events[17].2).expect("the detail is JSON"),
            serde_json::json!({ "version": 18, "name": "supersession unique" })
        );
        assert_eq!(events[18].1, "migration.applied");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&events[18].2).expect("the detail is JSON"),
            serde_json::json!({ "version": 19, "name": "workspace detached head" })
        );
        assert_eq!(events[19].1, "migration.applied");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&events[19].2).expect("the detail is JSON"),
            serde_json::json!({ "version": 20, "name": "tickets" })
        );
        assert_eq!(events[20].1, "migration.applied");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&events[20].2).expect("the detail is JSON"),
            serde_json::json!({ "version": 21, "name": "workspace unobserved health" })
        );
        assert_eq!(events[21].1, "migration.applied");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&events[21].2).expect("the detail is JSON"),
            serde_json::json!({ "version": 22, "name": "ticket dependencies" })
        );
        assert_eq!(events[22].1, "migration.applied");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&events[22].2).expect("the detail is JSON"),
            serde_json::json!({ "version": 23, "name": "tickets bug qualification" })
        );
        assert_eq!(events[23].1, "migration.applied");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&events[23].2).expect("the detail is JSON"),
            serde_json::json!({ "version": 24, "name": "task fields" })
        );
        assert_eq!(events[24].1, "migration.applied");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&events[24].2).expect("the detail is JSON"),
            serde_json::json!({ "version": 25, "name": "lanes" })
        );
        assert_eq!(events[25].1, "migration.applied");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&events[25].2).expect("the detail is JSON"),
            serde_json::json!({ "version": 26, "name": "execution profiles" })
        );
        assert_eq!(events[26].1, "migration.applied");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&events[26].2).expect("the detail is JSON"),
            serde_json::json!({ "version": 27, "name": "capacity" })
        );
        assert_eq!(events[27].1, "migration.applied");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&events[27].2).expect("the detail is JSON"),
            serde_json::json!({ "version": 28, "name": "tickets pinned version" })
        );
        assert_eq!(events[28].1, "migration.applied");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&events[28].2).expect("the detail is JSON"),
            serde_json::json!({ "version": 29, "name": "ticket graph proposals" })
        );
        assert_eq!(events[29].1, "migration.applied");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&events[29].2).expect("the detail is JSON"),
            serde_json::json!({ "version": 30, "name": "tickets predecessor" })
        );
        assert_eq!(events[30].1, "migration.applied");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&events[30].2).expect("the detail is JSON"),
            serde_json::json!({ "version": 31, "name": "dispatch requests" })
        );
        assert_eq!(events[31].1, "migration.applied");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&events[31].2).expect("the detail is JSON"),
            serde_json::json!({ "version": 32, "name": "schedules" })
        );
        assert_eq!(events[33].1, "migration.applied");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&events[33].2).expect("the detail is JSON"),
            serde_json::json!({ "version": 34, "name": "capabilities" })
        );
    }

    #[test]
    fn migration_0026_adds_the_profile_catalogue_and_the_ticket_reference() {
        let (_dir, mut database) = scratch_database();
        apply_through(&database.connection(), 25).expect("the pre-profile schema applies");
        let before: i64 = database
            .connection()
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'execution_profiles'",
                [],
                |row| row.get(0),
            )
            .expect("sqlite_master is readable");
        assert_eq!(before, 0, "version twenty-five holds no catalogue");

        let report = database
            .migrate(&AllowAllMigrations)
            .expect("migrations 0026 through 0030 apply");

        assert_eq!(
            report,
            MigrationReport {
                applied: (26..=crate::migrations::LATEST_SCHEMA_VERSION).collect::<Vec<_>>()
            }
        );
        let conn = database.connection();
        // Names are unique, values are never blank, and nothing is
        // deleted; the fallback and the Ticket assignment are stored
        // names guarded at the schema level.
        conn.execute(
            "INSERT INTO execution_profiles (name, harness, model, effort, usage_pool, version)
             VALUES ('standard', 'claude-code', 'opus', 'high', 'operator', 1)",
            [],
        )
        .expect("a complete entry lands");
        assert!(
            conn.execute(
                "INSERT INTO execution_profiles (name, harness, model, effort, usage_pool, version)
                 VALUES ('standard', 'claude-code', 'opus', 'high', 'operator', 1)",
                [],
            )
            .is_err(),
            "names are unique"
        );
        assert!(
            conn.execute(
                "INSERT INTO execution_profiles (name, harness, model, effort, usage_pool, version)
                 VALUES ('nightly', '  ', 'haiku', 'medium', 'operator', 1)",
                [],
            )
            .is_err(),
            "a blank decision is refused"
        );
        conn.execute(
            "INSERT INTO execution_profiles
                 (name, harness, model, effort, usage_pool, fallback, version)
             VALUES ('nightly', 'claude-code', 'haiku', 'medium', 'operator', 'standard', 1)",
            [],
        )
        .expect("a named fallback lands");
        assert!(
            conn.execute(
                "INSERT INTO execution_profiles
                     (name, harness, model, effort, usage_pool, fallback, version)
                 VALUES ('ghost', 'claude-code', 'haiku', 'medium', 'operator', 'missing', 1)",
                [],
            )
            .is_err(),
            "a fallback names a catalogue entry or nothing"
        );
        assert!(
            conn.execute("DELETE FROM execution_profiles WHERE name = 'standard'", [])
                .is_err(),
            "catalogue entries are retired, never deleted"
        );
        let ticket_profile: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('tickets') WHERE name = 'profile'",
                [],
                |row| row.get(0),
            )
            .expect("the tickets table is readable");
        assert_eq!(
            ticket_profile, 1,
            "Tickets gain the assignment reference as a stored name"
        );
    }

    #[test]
    fn migration_0027_creates_the_capacity_tables() {
        let (_dir, mut database) = scratch_database();
        apply_through(&database.connection(), 26).expect("the pre-capacity schema applies");
        let before: i64 = database
            .connection()
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'capacity_project_caps'",
                [],
                |row| row.get(0),
            )
            .expect("sqlite_master is readable");
        assert_eq!(before, 0, "version twenty-six holds no capacity tables");

        let report = database
            .migrate(&AllowAllMigrations)
            .expect("migrations 0027 through 0030 apply");

        assert_eq!(
            report,
            MigrationReport {
                applied: (27..=crate::migrations::LATEST_SCHEMA_VERSION).collect::<Vec<_>>()
            }
        );
        let conn = database.connection();
        let seeded: (i64, i64, i64, i64) = conn
            .query_row(
                "SELECT max_active_per_harness, max_active_per_model,
                        max_active_per_usage_pool, version
                 FROM capacity_global_defaults WHERE id = 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .expect("the global defaults are seeded");
        assert_eq!(seeded, (2, 2, 4, 1));

        // Existing Projects impose nothing by default: absence is the
        // record, and no row is backfilled.
        let projects_with_caps: i64 = conn
            .query_row("SELECT COUNT(*) FROM capacity_project_caps", [], |row| {
                row.get(0)
            })
            .expect("the caps table is readable");
        assert_eq!(projects_with_caps, 0, "no Project is backfilled caps");

        conn.execute(
            "INSERT INTO projects
                 (code, name, repository, seed_workspace, default_branch,
                  herdr_workspace, herdr_session, archived, version)
             VALUES ('CORE', 'Control plane', '/repositories/kanban',
                     '/workspaces/kanban.seed', 'main', 'kanban.seed',
                     'kanban-main', 0, 1)",
            [],
        )
        .expect("the Project lands");
        conn.execute(
            "INSERT INTO capacity_project_caps
                 (project_id, max_active_per_harness, max_active_lanes, version)
             VALUES (1, 2, 3, 1)",
            [],
        )
        .expect("stricter caps land");
        assert!(
            conn.execute(
                "INSERT INTO capacity_project_caps
                     (project_id, max_active_lanes, version)
                 VALUES (1, 0, 1)",
                [],
            )
            .is_err(),
            "a zero limit is refused at the schema level"
        );
        assert!(
            conn.execute(
                "INSERT INTO capacity_project_caps
                     (project_id, max_active_lanes, version)
                 VALUES (1, 2, 0)",
                [],
            )
            .is_err(),
            "a non-positive version is refused"
        );
    }

    #[test]
    fn migration_0031_creates_the_dispatch_request_table() {
        let (_dir, mut database) = scratch_database();
        apply_through(&database.connection(), 30).expect("the pre-dispatch schema applies");
        let before: i64 = database
            .connection()
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'dispatch_requests'",
                [],
                |row| row.get(0),
            )
            .expect("sqlite_master is readable");
        assert_eq!(before, 0, "version thirty holds no dispatch requests");

        let report = database
            .migrate(&AllowAllMigrations)
            .expect("migration 0031 applies");

        assert_eq!(
            report,
            MigrationReport {
                applied: (31..=crate::migrations::LATEST_SCHEMA_VERSION).collect::<Vec<_>>()
            }
        );
        let conn = database.connection();
        conn.execute(
            "INSERT INTO projects
                 (code, name, repository, seed_workspace, default_branch,
                  herdr_workspace, herdr_session, archived, version)
             VALUES ('CORE', 'Control plane', '/repositories/kanban',
                     '/workspaces/kanban.seed', 'main', 'kanban.seed',
                     'kanban-main', 0, 1)",
            [],
        )
        .expect("the Project lands");
        conn.execute(
            "INSERT INTO tickets
                 (project_id, number, kind, priority, state, title, criteria,
                  subtype, mode, completion, version)
             VALUES (1, 1, 'task', 'normal', 'draft', 'One slice', '[]',
                     'operational', 'human', '[\"done\"]', 1)",
            [],
        )
        .expect("the Ticket lands");
        conn.execute(
            "INSERT INTO dispatch_requests
                 (project_id, ticket_id, status, priority, ready,
                  harness, model, usage_pool, created_at, version)
             VALUES (1, 1, 'queued', 'normal', 1, 'claude-code', 'opus',
                     'operator', 10, 1)",
            [],
        )
        .expect("a queued request lands");
        assert!(
            conn.execute(
                "INSERT INTO dispatch_requests
                     (project_id, ticket_id, status, priority, ready,
                      harness, model, usage_pool, created_at, version)
                 VALUES (1, 1, 'queued', 'high', 1, 'claude-code', 'opus',
                         'operator', 11, 1)",
                [],
            )
            .is_err(),
            "one Ticket holds at most one open Dispatch Request"
        );
    }

    #[test]
    fn migration_0036_creates_the_ticket_review_configuration_table() {
        let (_dir, mut database) = scratch_database();
        apply_through(&database.connection(), 35).expect("the pre-review schema applies");
        let before: i64 = database
            .connection()
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master
                 WHERE type = 'table' AND name = 'ticket_review_configurations'",
                [],
                |row| row.get(0),
            )
            .expect("sqlite_master is readable");
        assert_eq!(
            before, 0,
            "version thirty-five holds no review configurations"
        );

        let report = database
            .migrate(&AllowAllMigrations)
            .expect("migration 0036 applies");

        assert_eq!(
            report,
            MigrationReport {
                applied: (36..=crate::migrations::LATEST_SCHEMA_VERSION).collect::<Vec<_>>()
            }
        );
        let conn = database.connection();
        conn.execute(
            "INSERT INTO projects
                 (code, name, repository, seed_workspace, default_branch,
                  herdr_workspace, herdr_session, archived, version)
             VALUES ('CORE', 'Control plane', '/repositories/kanban',
                     '/workspaces/kanban.seed', 'main', 'kanban.seed',
                     'kanban-main', 0, 1)",
            [],
        )
        .expect("the Project lands");
        conn.execute(
            "INSERT INTO tickets
                 (project_id, number, kind, priority, state, title, criteria,
                  subtype, mode, completion, version)
             VALUES (1, 1, 'task', 'normal', 'draft', 'One slice', '[]',
                     'operational', 'human', '[\"done\"]', 1)",
            [],
        )
        .expect("the Ticket lands");
        conn.execute(
            "INSERT INTO ticket_review_configurations (ticket_id, stages, version)
             VALUES (1, '[{\"slots\":[{\"occupant\":{\"kind\":\"human\"},\"requirement\":\"required\"}]}]', 1)",
            [],
        )
        .expect("a one-stage configuration lands");
        assert!(
            conn.execute(
                "INSERT INTO ticket_review_configurations (ticket_id, stages, version)
                 VALUES (1, '[]', 1)",
                [],
            )
            .is_err(),
            "a configuration with no stage reviews nothing"
        );
        assert!(
            conn.execute(
                "INSERT INTO ticket_review_configurations (ticket_id, stages, version)
                 VALUES (2, 'not json', 1)",
                [],
            )
            .is_err(),
            "the stages column holds JSON or nothing"
        );
        assert!(
            conn.execute(
                "INSERT INTO ticket_review_configurations (ticket_id, stages, version)
                 VALUES (2, '[]', 0)",
                [],
            )
            .is_err(),
            "a non-positive version is refused"
        );
    }

    #[test]
    fn migrate_from_version_twelve_adds_workspaces() {
        let (_dir, mut database) = scratch_database();
        crate::migrations::apply_through(&database.connection(), 12)
            .expect("the older schema applies");
        let before: i64 = database
            .connection()
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'workspaces'",
                [],
                |row| row.get(0),
            )
            .expect("sqlite_master is readable");
        assert_eq!(before, 0, "version twelve must not create workspaces");

        let report = database
            .migrate(&AllowAllMigrations)
            .expect("the upgrade applies");

        assert_eq!(
            report,
            MigrationReport {
                applied: (13..=crate::migrations::LATEST_SCHEMA_VERSION).collect::<Vec<_>>()
            }
        );
        let present: i64 = database
            .connection()
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'workspaces'",
                [],
                |row| row.get(0),
            )
            .expect("sqlite_master is readable");
        assert_eq!(present, 1, "version thirteen creates workspaces");
        let audited: String = database
            .connection()
            .query_row(
                "SELECT detail FROM audit_events
                 WHERE kind = 'migration.applied'
                   AND json_extract(detail, '$.version') = 13",
                [],
                |row| row.get(0),
            )
            .expect("the audit trail is readable");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&audited).expect("the detail is JSON"),
            serde_json::json!({ "version": 13, "name": "workspaces" })
        );
    }

    #[test]
    fn migrate_from_version_twenty_four_adds_lanes() {
        let (_dir, mut database) = scratch_database();
        crate::migrations::apply_through(&database.connection(), 24)
            .expect("the older schema applies");
        let before: i64 = database
            .connection()
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'lanes'",
                [],
                |row| row.get(0),
            )
            .expect("sqlite_master is readable");
        assert_eq!(before, 0, "version twenty-four must not create lanes");

        let report = database
            .migrate(&AllowAllMigrations)
            .expect("the upgrade applies");

        assert_eq!(
            report,
            MigrationReport {
                applied: (25..=crate::migrations::LATEST_SCHEMA_VERSION).collect::<Vec<_>>()
            }
        );
        let present: i64 = database
            .connection()
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'lanes'",
                [],
                |row| row.get(0),
            )
            .expect("sqlite_master is readable");
        assert_eq!(present, 1, "version twenty-five creates lanes");
        let audited: String = database
            .connection()
            .query_row(
                "SELECT detail FROM audit_events
                 WHERE kind = 'migration.applied'
                   AND json_extract(detail, '$.version') = 25",
                [],
                |row| row.get(0),
            )
            .expect("the audit trail is readable");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&audited).expect("the detail is JSON"),
            serde_json::json!({ "version": 25, "name": "lanes" })
        );
    }

    #[test]
    fn migration_0019_rewrites_workspace_detached_head_rows() {
        let (_dir, mut database) = scratch_database();
        apply_through(&database.connection(), 18).expect("the pre-0019 schema applies");
        database
            .connection()
            .execute(
                "INSERT INTO projects
                     (code, name, repository, seed_workspace, default_branch,
                      herdr_workspace, herdr_session, archived, version)
                 VALUES ('CORE', 'Control plane', '/repositories/kanban',
                         '/workspaces/kanban.seed', 'main', 'kanban.seed', 'kanban-main', 0, 1)",
                [],
            )
            .expect("the fixture Project lands");
        database
            .connection()
            .execute_batch(
                "INSERT INTO workspaces (project_id, path, health, branch, head,
                                         working_tree_clean, version)
                 VALUES (1, '/workspaces/clone.detached', 'available', 'HEAD',
                         'abc123', 1, 4);
                 INSERT INTO workspaces (project_id, path, health, branch, head,
                                         working_tree_clean, version)
                 VALUES (1, '/workspaces/clone.attached', 'available', 'main',
                         'abc123', 1, 4);",
            )
            .expect("the pre-upgrade Workspaces land");

        let report = database
            .migrate(&AllowAllMigrations)
            .expect("the upgrade applies");

        assert_eq!(
            report,
            MigrationReport {
                applied: (19..=crate::migrations::LATEST_SCHEMA_VERSION).collect::<Vec<_>>()
            }
        );
        let rewritten = database
            .connection()
            .query_row(
                "SELECT branch, detached FROM workspaces
                 WHERE path = '/workspaces/clone.detached'",
                [],
                |row| Ok((row.get::<_, Option<String>>(0)?, row.get::<_, i64>(1)?)),
            )
            .expect("the detached row is readable");
        assert_eq!(
            rewritten,
            (None, 1),
            "a recorded `HEAD` branch becomes the detached state"
        );
        let attached = database
            .connection()
            .query_row(
                "SELECT branch, detached FROM workspaces
                 WHERE path = '/workspaces/clone.attached'",
                [],
                |row| Ok((row.get::<_, Option<String>>(0)?, row.get::<_, i64>(1)?)),
            )
            .expect("the attached row is readable");
        assert_eq!(
            attached,
            (Some("main".to_owned()), 0),
            "an attached branch name is untouched"
        );
    }

    #[test]
    fn migration_0021_normalises_health_rows_without_a_verdict() {
        let (_dir, mut database) = scratch_database();
        apply_through(&database.connection(), 20).expect("the pre-0021 schema applies");
        database
            .connection()
            .execute(
                "INSERT INTO projects
                     (code, name, repository, seed_workspace, default_branch,
                      herdr_workspace, herdr_session, archived, version)
                 VALUES ('CORE', 'Control plane', '/repositories/kanban',
                         '/workspaces/kanban.seed', 'main', 'kanban.seed', 'kanban-main', 0, 1)",
                [],
            )
            .expect("the fixture Project lands");
        database
            .connection()
            .execute_batch(
                "INSERT INTO workspaces (project_id, path, health, working_tree_clean, version)
                 VALUES (1, '/workspaces/clone.stale', 'available', NULL, 4);
                 INSERT INTO workspaces (project_id, path, health, working_tree_clean, version)
                 VALUES (1, '/workspaces/clone.dirty', 'dirty', 0, 4);
                 INSERT INTO workspaces (project_id, path, health, working_tree_clean, version)
                 VALUES (1, '/workspaces/clone.fresh', 'available', 1, 4);",
            )
            .expect("the pre-upgrade Workspaces land");

        let report = database
            .migrate(&AllowAllMigrations)
            .expect("the upgrade applies");

        assert_eq!(
            report,
            MigrationReport {
                applied: (21..=crate::migrations::LATEST_SCHEMA_VERSION).collect::<Vec<_>>()
            }
        );
        let conn = database.connection();
        let stale: (String, Option<i64>) = conn
            .query_row(
                "SELECT health, working_tree_clean FROM workspaces
                 WHERE path = '/workspaces/clone.stale'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("the stale row is readable");
        assert_eq!(
            stale,
            ("unobserved".to_owned(), None),
            "a health asserting a verdict the record lacks becomes unobserved, never clean"
        );
        let dirty: (String, Option<i64>) = conn
            .query_row(
                "SELECT health, working_tree_clean FROM workspaces
                 WHERE path = '/workspaces/clone.dirty'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("the dirty row is readable");
        assert_eq!(
            dirty,
            ("dirty".to_owned(), Some(0)),
            "a recorded dirty verdict is untouched"
        );
        let fresh: (String, Option<i64>) = conn
            .query_row(
                "SELECT health, working_tree_clean FROM workspaces
                 WHERE path = '/workspaces/clone.fresh'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("the fresh row is readable");
        assert_eq!(
            fresh,
            ("available".to_owned(), Some(1)),
            "a recorded clean verdict is untouched"
        );

        // The rebuilt table accepts the new state, keeps identities
        // monotonic, and still refuses deletes.
        conn.execute(
            "INSERT INTO workspaces (project_id, path, health, version)
             VALUES (1, '/workspaces/clone.new', 'unobserved', 1)",
            [],
        )
        .expect("the rebuilt table accepts the unobserved health");
        assert_eq!(
            conn.last_insert_rowid(),
            4,
            "carried identities are never reused"
        );
        assert!(
            conn.execute(
                "DELETE FROM workspaces WHERE path = '/workspaces/clone.stale'",
                []
            )
            .is_err(),
            "the delete refusal returns with the rebuilt table"
        );
    }

    #[test]
    fn migrate_from_version_thirteen_adds_the_unlanded_guard() {
        let (_dir, mut database) = scratch_database();
        apply_through(&database.connection(), 13).expect("the older schema applies");
        let before: i64 = database
            .connection()
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('workspaces')
                 WHERE name = 'unique_unlanded_commits'",
                [],
                |row| row.get(0),
            )
            .expect("the table shape is readable");
        assert_eq!(
            before, 0,
            "version thirteen must not carry the unlanded guard"
        );

        let report = database
            .migrate(&AllowAllMigrations)
            .expect("the upgrade applies");

        assert_eq!(
            report,
            MigrationReport {
                applied: (14..=crate::migrations::LATEST_SCHEMA_VERSION).collect::<Vec<_>>()
            }
        );
        let after: i64 = database
            .connection()
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('workspaces')
                 WHERE name = 'unique_unlanded_commits'",
                [],
                |row| row.get(0),
            )
            .expect("the table shape is readable");
        assert_eq!(after, 1, "version sixteen adds the unlanded guard");
        let audited: String = database
            .connection()
            .query_row(
                "SELECT detail FROM audit_events WHERE kind = 'migration.applied' AND json_extract(detail, '$.version') = 16",
                [],
                |row| row.get(0),
            )
            .expect("the audit trail is readable");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&audited).expect("the detail is JSON"),
            serde_json::json!({
                "version": 16,
                "name": "workspace unlanded guard"
            })
        );
    }

    /// The rebinding migration carries every existing
    /// Project into the replacement binding without a fleet migration.
    #[test]
    fn migration_0015_rebinds_existing_projects() {
        let (_dir, mut database) = scratch_database();
        apply_through(&database.connection(), 14).expect("the pre-rebinding schema applies");
        {
            let conn = database.connection();
            for (code, seed, session) in [
                ("CORE", "/workspaces/kanban.seed", "kanban-main"),
                ("WAVE", "/workspaces/wave.seed", "wave-main"),
                ("BARE", "kanban.seed", "bare-main"),
            ] {
                conn.execute(
                    "INSERT INTO projects
                         (code, name, repository, seed_workspace, default_branch,
                          herdr_session, archived, version)
                     VALUES (?1, 'Held over', '/repositories/kanban', ?2, 'main', ?3, 0, 1)",
                    rusqlite::params![code, seed, session],
                )
                .expect("the pre-upgrade Project lands");
            }
            conn.execute(
                "UPDATE projects SET archived = 1, ticket_counter = 5 WHERE code = 'WAVE'",
                [],
            )
            .expect("the archived Project carries facts");
        }

        let report = database
            .migrate(&AllowAllMigrations)
            .expect("the rebinding migration applies");

        assert_eq!(
            report,
            MigrationReport {
                applied: (15..=crate::migrations::LATEST_SCHEMA_VERSION).collect::<Vec<_>>()
            }
        );
        let conn = database.connection();
        let rebound: Vec<(String, Option<String>, String, i64, i64)> = {
            let mut statement = conn
                .prepare(
                    "SELECT code, herdr_session, herdr_workspace, archived, ticket_counter
                     FROM projects ORDER BY id",
                )
                .expect("the rebound rows are readable");
            statement
                .query_map([], |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                    ))
                })
                .expect("the row query runs")
                .collect::<Result<Vec<_>, _>>()
                .expect("the rows decode")
        };
        assert_eq!(
            rebound,
            vec![
                (
                    "CORE".to_owned(),
                    Some("kanban-main".to_owned()),
                    "kanban.seed".to_owned(),
                    0,
                    0
                ),
                (
                    "WAVE".to_owned(),
                    Some("wave-main".to_owned()),
                    "wave.seed".to_owned(),
                    1,
                    5
                ),
                // A Seed Workspace without directories keeps its own
                // text as the workspace identity.
                (
                    "BARE".to_owned(),
                    Some("bare-main".to_owned()),
                    "kanban.seed".to_owned(),
                    0,
                    0
                ),
            ],
            "every recorded fact survives and the workspace binding lands"
        );

        // Identities continue past the carried rows, and Projects stay
        // archived, never deleted.
        let next_id = conn.query_row("SELECT MAX(id) FROM projects", [], |row| {
            row.get::<_, i64>(0)
        });
        conn.execute(
            "INSERT INTO projects
                 (code, name, repository, seed_workspace, default_branch,
                  herdr_session, herdr_workspace, archived, version)
             VALUES ('FRESH', 'New binding', '/repositories/kanban',
                     '/workspaces/new.seed', 'main', NULL, 'new.seed', 0, 1)",
            [],
        )
        .expect("a Project may register without a session");
        assert!(
            conn.last_insert_rowid() > next_id.expect("the carried rows hold an identity"),
            "carried identities are never reused"
        );
        conn.execute(
            "INSERT INTO projects
                 (code, name, repository, seed_workspace, default_branch,
                  herdr_session, herdr_workspace, archived, version)
             VALUES ('SHARE', 'Shared session', '/repositories/kanban',
                     '/workspaces/shared.seed', 'main', 'kanban-main', 'shared.seed', 0, 1)",
            [],
        )
        .expect("the rebuilt table no longer holds session names exclusive");
        let sessionless: Option<String> = conn
            .query_row(
                "SELECT herdr_session FROM projects WHERE code = 'FRESH'",
                [],
                |row| row.get(0),
            )
            .expect("the sessionless Project is readable");
        assert_eq!(sessionless, None, "absence stores NULL");
        assert!(
            conn.execute("DELETE FROM projects WHERE code = 'CORE'", [])
                .is_err(),
            "the delete refusal returns with the rebuilt table"
        );
    }

    /// The rebuild window suspends foreign key enforcement; the
    /// runner must hand the connection back enforcing, and the stored
    /// references must still refuse a dangling insert.
    #[test]
    fn migrate_restores_foreign_key_enforcement_after_a_rebuild() {
        let (_dir, mut database) = scratch_database();
        apply_through(&database.connection(), 14).expect("the pre-rebinding schema applies");
        database
            .connection()
            .execute(
                "INSERT INTO projects
                     (code, name, repository, seed_workspace, default_branch,
                      herdr_session, archived, version)
                 VALUES ('CORE', 'Control plane', '/repositories/kanban',
                         '/workspaces/kanban.seed', 'main', 'kanban-main', 0, 1)",
                [],
            )
            .expect("the pre-upgrade Project lands");

        database
            .migrate(&AllowAllMigrations)
            .expect("the rebinding migration applies");

        let conn = database.connection();
        let enforcing: i64 = conn
            .query_row("PRAGMA foreign_keys", [], |row| row.get(0))
            .expect("the pragma is readable");
        assert_eq!(enforcing, 1, "enforcement returns after the run");
        assert!(
            conn.execute(
                "INSERT INTO herdr_project_settings (project_id) VALUES (999)",
                [],
            )
            .is_err(),
            "a dangling reference must refuse after the rebuild"
        );
        assert_eq!(
            conn.query_row(
                "SELECT COUNT(*) FROM herdr_project_settings WHERE project_id = 1",
                [],
                |row| row.get::<_, i64>(0),
            )
            .expect("the carried settings row is readable"),
            0,
            "this fixture registered no settings; the reference proof stays schema-level"
        );
    }

    /// The versions of the migrations that rebuild, remove, or rename
    /// something an earlier build reads, each judged from its SQL. A
    /// reclassification is a deliberate edit to this list.
    const RAISING_VERSIONS: [i64; 14] = [7, 15, 18, 21, 23, 24, 39, 42, 46, 52, 54, 55, 62, 63];

    fn stored_minimum(database: &Database) -> i64 {
        database
            .connection()
            .query_row(
                "SELECT minimum_version FROM reader_minimum WHERE id = 1",
                [],
                |row| row.get(0),
            )
            .expect("the minimum reader is recorded")
    }

    fn reader_minimum_version() -> i64 {
        MIGRATIONS
            .iter()
            .find(|migration| migration.name == "reader minimum")
            .expect("the minimum reader migration is registered")
            .version
    }

    #[test]
    fn the_classification_marks_every_rebuild_removal_and_rename_as_raising() {
        let raising: Vec<i64> = MIGRATIONS
            .iter()
            .filter(|migration| migration.classification == Classification::RaisesMinimum)
            .map(|migration| migration.version)
            .collect();

        assert_eq!(raising, RAISING_VERSIONS);
    }

    #[test]
    fn a_fresh_database_records_the_newest_raising_migration_as_its_minimum() {
        let (_dir, mut database) = scratch_database();

        database
            .migrate(&AllowAllMigrations)
            .expect("the migrations apply");

        assert_eq!(stored_minimum(&database), 63);
    }

    #[test]
    fn a_populated_database_from_the_previous_schema_migrates_and_gets_the_seeded_minimum() {
        let (_dir, mut database) = scratch_database();
        apply_through(&database.connection(), reader_minimum_version() - 1)
            .expect("the previous schema applies");
        database
            .connection()
            .execute_batch(
                "INSERT INTO projects
                     (id, code, name, repository, seed_workspace, default_branch,
                      herdr_session, herdr_workspace, archived, version)
                 VALUES (1, 'CORE', 'Control plane', '/repositories/kanban',
                         '/workspaces/kanban.seed', 'main', 'kanban-main',
                         'kanban.seed', 0, 1);
                 INSERT INTO audit_events (kind, detail) VALUES ('fixture.kept', '{}');",
            )
            .expect("the populated rows land");
        let table_before: i64 = database
            .connection()
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE name = 'reader_minimum'",
                [],
                |row| row.get(0),
            )
            .expect("sqlite_master is readable");
        assert_eq!(table_before, 0, "the previous schema has no marker");

        let report = database
            .migrate(&AllowAllMigrations)
            .expect("the upgrade applies");

        assert_eq!(report.applied, vec![reader_minimum_version()]);
        assert_eq!(stored_minimum(&database), 63);
        let kept: (i64, i64) = database
            .connection()
            .query_row(
                "SELECT (SELECT COUNT(*) FROM projects WHERE code = 'CORE'),
                        (SELECT COUNT(*) FROM audit_events WHERE kind = 'fixture.kept')",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("the populated rows are readable");
        assert_eq!(kept, (1, 1));
    }

    #[test]
    fn applying_a_raising_migration_raises_the_minimum_and_an_additive_one_leaves_it() {
        let (_dir, database) = scratch_database();
        apply_through(&database.connection(), LATEST_SCHEMA_VERSION).expect("the schema applies");
        let before = stored_minimum(&database);

        let additive = Migration {
            version: LATEST_SCHEMA_VERSION + 1,
            name: "fabricated additive",
            sql: "CREATE TABLE fabricated_additive (id INTEGER PRIMARY KEY);",
            classification: Classification::Additive,
        };
        apply_one(&database.connection(), &additive).expect("the additive migration applies");
        assert_eq!(stored_minimum(&database), before);

        let raising = Migration {
            version: LATEST_SCHEMA_VERSION + 2,
            name: "fabricated removal",
            sql: "DROP TABLE fabricated_additive;",
            classification: Classification::RaisesMinimum,
        };
        apply_one(&database.connection(), &raising).expect("the raising migration applies");
        assert_eq!(stored_minimum(&database), LATEST_SCHEMA_VERSION + 2);
    }

    #[test]
    fn a_raising_migration_that_fails_its_commit_check_leaves_the_minimum_where_it_was() {
        let (_dir, database) = scratch_database();
        apply_through(&database.connection(), LATEST_SCHEMA_VERSION).expect("the schema applies");
        let before = stored_minimum(&database);
        let dangling = Migration {
            version: LATEST_SCHEMA_VERSION + 1,
            name: "fabricated dangling reference",
            sql: "CREATE TABLE fabricated_orphans (project_id INTEGER REFERENCES projects (id));
                  INSERT INTO fabricated_orphans (project_id) VALUES (404);",
            classification: Classification::RaisesMinimum,
        };

        let outcome = apply_one(&database.connection(), &dangling);

        assert!(matches!(outcome, Err(StorageError::ForeignKeyCheck { .. })));
        assert_eq!(stored_minimum(&database), before);
    }

    #[test]
    fn ordinary_writers_cannot_lower_remove_or_duplicate_the_minimum() {
        let (_dir, mut database) = scratch_database();
        database
            .migrate(&AllowAllMigrations)
            .expect("the migrations apply");
        let before = stored_minimum(&database);

        let lowered = database
            .connection()
            .execute("UPDATE reader_minimum SET minimum_version = 1", []);
        let removed = database
            .connection()
            .execute("DELETE FROM reader_minimum", []);
        let duplicated = database.connection().execute(
            "INSERT INTO reader_minimum (id, minimum_version) VALUES (2, 1)",
            [],
        );

        assert!(lowered.is_err(), "lowering is refused");
        assert!(removed.is_err(), "removing is refused");
        assert!(duplicated.is_err(), "a second row is refused");
        assert_eq!(stored_minimum(&database), before);
        database
            .connection()
            .execute(
                "UPDATE reader_minimum SET minimum_version = minimum_version + 1",
                [],
            )
            .expect("raising is allowed");
        assert_eq!(stored_minimum(&database), before + 1);
    }

    #[test]
    fn ordinary_writers_cannot_store_a_value_that_is_not_an_integer_as_the_minimum() {
        let (_dir, mut database) = scratch_database();
        database
            .migrate(&AllowAllMigrations)
            .expect("the migrations apply");
        let before = stored_minimum(&database);

        for literal in ["'abc'", "9999.5", "1e300", "x'00'", "NULL"] {
            let statements = [
                format!("UPDATE reader_minimum SET minimum_version = {literal}"),
                format!("INSERT INTO reader_minimum (id, minimum_version) VALUES (1, {literal})"),
                format!(
                    "INSERT OR REPLACE INTO reader_minimum (id, minimum_version) \
                     VALUES (1, {literal})"
                ),
            ];
            for statement in statements {
                let outcome = database.connection().execute(&statement, []);

                assert!(outcome.is_err(), "{statement} is refused");
            }
        }

        let stored_type: String = database
            .connection()
            .query_row(
                "SELECT typeof(minimum_version) FROM reader_minimum WHERE id = 1",
                [],
                |row| row.get(0),
            )
            .expect("the minimum is readable");
        assert_eq!(stored_type, "integer");
        assert_eq!(stored_minimum(&database), before);
        database
            .connection()
            .execute(
                "UPDATE reader_minimum SET minimum_version = ?1",
                [before + 1],
            )
            .expect("raising by an integer is allowed");
        assert_eq!(stored_minimum(&database), before + 1);
    }

    /// Fabricate what a newer build leaves behind: history rows for
    /// migrations this build has never heard of, and the minimum.
    fn fabricate_newer_history(database: &Database, additive: i64, minimum: i64) {
        let conn = database.connection();
        for offset in 1..=additive {
            conn.execute(
                "INSERT INTO schema_migrations (version, name) VALUES (?1, 'fabricated')",
                [LATEST_SCHEMA_VERSION + offset],
            )
            .expect("the fabricated history lands");
        }
        conn.execute("UPDATE reader_minimum SET minimum_version = ?1", [minimum])
            .expect("the fabricated minimum lands");
    }

    #[test]
    fn a_build_below_the_minimum_refuses_with_the_reason_and_the_backup_directory() {
        let (dir, mut database) = scratch_database();
        database
            .migrate(&AllowAllMigrations)
            .expect("the migrations apply");
        fabricate_newer_history(&database, 2, LATEST_SCHEMA_VERSION + 2);
        let hook = RecordingHook {
            calls: RefCell::new(Vec::new()),
        };

        let outcome = database.migrate(&hook);

        let Err(StorageError::BuildTooOld {
            minimum,
            build,
            backups,
        }) = outcome
        else {
            panic!("expected the build-too-old refusal, got {outcome:?}");
        };
        assert_eq!(minimum, LATEST_SCHEMA_VERSION + 2);
        assert_eq!(build, LATEST_SCHEMA_VERSION);
        assert_eq!(backups.file_name().expect("a directory name"), "backups");
        assert_eq!(
            backups.parent().expect("the data directory"),
            dir.path().canonicalize().expect("the scratch directory")
        );
        assert!(hook.calls.borrow().is_empty(), "a refusal takes no backup");
        let message = StorageError::BuildTooOld {
            minimum,
            build,
            backups: backups.clone(),
        }
        .to_string();
        assert_eq!(
            message,
            format!(
                "this build understands database schema versions up to {build}, but the \
                 database was migrated past what it can read and needs version {minimum} or \
                 newer; run a newer build, or restore the verified backup taken before that \
                 migration from {}",
                backups.display()
            )
        );
    }

    #[test]
    fn a_build_at_the_minimum_opens_a_database_holding_an_unknown_additive_migration() {
        let (dir, mut database) = scratch_database();
        database
            .migrate(&AllowAllMigrations)
            .expect("the migrations apply");
        let minimum = stored_minimum(&database);
        database
            .connection()
            .execute_batch(
                "CREATE TABLE fabricated_future (id INTEGER PRIMARY KEY, note TEXT);
                 INSERT INTO fabricated_future (note) VALUES ('written by a newer build');
                 ALTER TABLE audit_events ADD COLUMN fabricated_extra TEXT;",
            )
            .expect("the newer additive schema lands");
        fabricate_newer_history(&database, 1, minimum);
        drop(database);
        let mut reopened =
            Database::open(&dir.path().join("kanban.sqlite")).expect("the database file opens");
        let hook = RecordingHook {
            calls: RefCell::new(Vec::new()),
        };

        let report = reopened.migrate(&hook).expect("the database opens");

        assert_eq!(report, MigrationReport::default());
        assert!(hook.calls.borrow().is_empty(), "nothing is migrated");
        assert_eq!(stored_minimum(&reopened), minimum);
        reopened
            .append_audit_event(
                "fabricated.written",
                &serde_json::json!({ "by": "this build" }),
            )
            .expect("this build writes");
        let written: i64 = reopened
            .connection()
            .query_row(
                "SELECT COUNT(*) FROM audit_events WHERE kind = 'fabricated.written'",
                [],
                |row| row.get(0),
            )
            .expect("this build reads what it wrote");
        assert_eq!(written, 1);
        let note: String = reopened
            .connection()
            .query_row("SELECT note FROM fabricated_future", [], |row| row.get(0))
            .expect("this build reads the newer table");
        assert_eq!(note, "written by a newer build");
    }

    #[test]
    fn migrate_refuses_a_history_missing_a_known_version() {
        let (_dir, mut database) = scratch_database();
        database
            .migrate(&AllowAllMigrations)
            .expect("the initial run applies");
        fabricate_newer_history(&database, 1, stored_minimum(&database));
        database
            .connection()
            .execute("DELETE FROM schema_migrations WHERE version = 10", [])
            .expect("the gap lands");

        assert!(matches!(
            database.migrate(&AllowAllMigrations),
            Err(StorageError::HistoryMismatch { .. })
        ));
    }

    #[test]
    fn migrate_refuses_a_history_that_renames_a_known_version() {
        let (_dir, mut database) = scratch_database();
        database
            .migrate(&AllowAllMigrations)
            .expect("the initial run applies");
        database
            .connection()
            .execute(
                "UPDATE schema_migrations SET version = 1010 WHERE version = 10",
                [],
            )
            .expect("the rename lands");

        assert!(matches!(
            database.migrate(&AllowAllMigrations),
            Err(StorageError::HistoryMismatch { .. })
        ));
    }

    #[test]
    fn pre_migration_hook_observes_pending_migrations() {
        let (_dir, mut database) = scratch_database();
        let hook = RecordingHook {
            calls: RefCell::new(Vec::new()),
        };

        database.migrate(&hook).expect("the run applies");

        assert_eq!(
            hook.calls.into_inner(),
            vec![vec![
                PendingMigration {
                    version: 1,
                    name: "initial schema",
                },
                PendingMigration {
                    version: 2,
                    name: "initiatives",
                },
                PendingMigration {
                    version: 3,
                    name: "timeline envelope",
                },
                PendingMigration {
                    version: 4,
                    name: "comments",
                },
                PendingMigration {
                    version: 5,
                    name: "rulings and deferrals",
                },
                PendingMigration {
                    version: 6,
                    name: "idempotency outcomes",
                },
                PendingMigration {
                    version: 7,
                    name: "timeline scope",
                },
                PendingMigration {
                    version: 8,
                    name: "evidence",
                },
                PendingMigration {
                    version: 9,
                    name: "projects",
                },
                PendingMigration {
                    version: 10,
                    name: "herdr_settings",
                },
                PendingMigration {
                    version: 11,
                    name: "plans",
                },
                PendingMigration {
                    version: 12,
                    name: "plan versions append-only",
                },
                PendingMigration {
                    version: 13,
                    name: "workspaces",
                },
                PendingMigration {
                    version: 14,
                    name: "specs",
                },
                PendingMigration {
                    version: 15,
                    name: "project Herdr workspace binding",
                },
                PendingMigration {
                    version: 16,
                    name: "workspace unlanded guard",
                },
                PendingMigration {
                    version: 17,
                    name: "project timeline identity",
                },
                PendingMigration {
                    version: 18,
                    name: "supersession unique",
                },
                PendingMigration {
                    version: 19,
                    name: "workspace detached head",
                },
                PendingMigration {
                    version: 20,
                    name: "tickets",
                },
                PendingMigration {
                    version: 21,
                    name: "workspace unobserved health",
                },
                PendingMigration {
                    version: 22,
                    name: "ticket dependencies",
                },
                PendingMigration {
                    version: 23,
                    name: "tickets bug qualification",
                },
                PendingMigration {
                    version: 24,
                    name: "task fields",
                },
                PendingMigration {
                    version: 25,
                    name: "lanes",
                },
                PendingMigration {
                    version: 26,
                    name: "execution profiles",
                },
                PendingMigration {
                    version: 27,
                    name: "capacity",
                },
                PendingMigration {
                    version: 28,
                    name: "tickets pinned version",
                },
                PendingMigration {
                    version: 29,
                    name: "ticket graph proposals",
                },
                PendingMigration {
                    version: 30,
                    name: "tickets predecessor",
                },
                PendingMigration {
                    version: 31,
                    name: "dispatch requests",
                },
                PendingMigration {
                    version: 32,
                    name: "schedules",
                },
                PendingMigration {
                    version: 33,
                    name: "runs",
                },
                PendingMigration {
                    version: 34,
                    name: "capabilities",
                },
                PendingMigration {
                    version: 35,
                    name: "saved views",
                },
                PendingMigration {
                    version: 36,
                    name: "ticket review configurations",
                },
                PendingMigration {
                    version: 37,
                    name: "submissions",
                },
                PendingMigration {
                    version: 38,
                    name: "clone creation intents",
                },
                PendingMigration {
                    version: 39,
                    name: "review execution"
                },
                PendingMigration {
                    version: 40,
                    name: "finding promotions"
                },
                PendingMigration {
                    version: 41,
                    name: "criterion bindings"
                },
                PendingMigration {
                    version: 42,
                    name: "gate revalidation"
                },
                PendingMigration {
                    version: 43,
                    name: "landings"
                },
                PendingMigration {
                    version: 44,
                    name: "recurrence"
                },
                PendingMigration {
                    version: 45,
                    name: "attention inbox"
                },
                PendingMigration {
                    version: 46,
                    name: "run recovery"
                },
                PendingMigration {
                    version: 47,
                    name: "submitted run settlement"
                },
                PendingMigration {
                    version: 48,
                    name: "resume delivery"
                },
                PendingMigration {
                    version: 49,
                    name: "shell preferences"
                },
                PendingMigration {
                    version: 50,
                    name: "voided approvals"
                },
                PendingMigration {
                    version: 51,
                    name: "landing command fingerprint"
                },
                PendingMigration {
                    version: 52,
                    name: "walkthrough bindings"
                },
                PendingMigration {
                    version: 53,
                    name: "linear issue model",
                },
                PendingMigration {
                    version: 54,
                    name: "linear issue relaxation",
                },
                PendingMigration {
                    version: 55,
                    name: "duplicate ticket state",
                },
                PendingMigration {
                    version: 56,
                    name: "comment author",
                },
                PendingMigration {
                    version: 57,
                    name: "project auto close setting",
                },
                PendingMigration {
                    version: 58,
                    name: "comment thread",
                },
                PendingMigration {
                    version: 59,
                    name: "issue assignee",
                },
                PendingMigration {
                    version: 60,
                    name: "linear issue fidelity",
                },
                PendingMigration {
                    version: 61,
                    name: "loose issue dates",
                },
                PendingMigration {
                    version: 62,
                    name: "canonical comment addresses",
                },
                PendingMigration {
                    version: 63,
                    name: "block edges share dependencies",
                },
                PendingMigration {
                    version: 64,
                    name: "task checklist repair",
                },
                PendingMigration {
                    version: 65,
                    name: "project close sub-issues setting",
                },
                PendingMigration {
                    version: 66,
                    name: "label milestone name case",
                },
                PendingMigration {
                    version: 67,
                    name: "issue creator",
                },
                PendingMigration {
                    version: 68,
                    name: "append-only replace guards",
                },
                PendingMigration {
                    version: 69,
                    name: "reader minimum",
                },
            ]]
        );
    }

    #[test]
    fn pre_migration_hook_refusal_leaves_the_schema_untouched() {
        let (_dir, mut database) = scratch_database();

        let outcome = database.migrate(&RefusingHook);

        assert!(matches!(outcome, Err(StorageError::HookRefused { .. })));
        let table_present: i64 = database
            .connection()
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'timeline_events'",
                [],
                |row| row.get(0),
            )
            .expect("sqlite_master is readable");
        assert_eq!(table_present, 0, "no migration SQL may have run");
    }

    #[test]
    fn migration_0010_backfills_herdr_settings_for_existing_projects() {
        let (_dir, mut database) = scratch_database();
        apply_through(&database.connection(), 9).expect("the pre-herdr schema applies");
        database
            .connection()
            .execute(
                "INSERT INTO projects
                     (code, name, repository, seed_workspace, default_branch,
                      herdr_session, archived, version)
                 VALUES ('CORE', 'Control plane', '/repositories/kanban',
                         '/workspaces/kanban.seed', 'main', 'kanban-main', 0, 1)",
                [],
            )
            .expect("the pre-upgrade Project lands");

        let report = database
            .migrate(&AllowAllMigrations)
            .expect("migrations 0010 through 0030 apply");

        assert_eq!(
            report.applied,
            (10..=crate::migrations::LATEST_SCHEMA_VERSION).collect::<Vec<_>>()
        );
        let settings: (i64, i64, i64, i64, i64) = database
            .connection()
            .query_row(
                "SELECT reconciliation_interval_secs, polling_fallback_enabled,
                        polling_fallback_interval_secs, stall_deadline_secs,
                        missing_result_deadline_secs
                 FROM herdr_project_settings WHERE project_id = 1",
                [],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                    ))
                },
            )
            .expect("the upgraded Project inherits settings");
        assert_eq!(
            settings,
            (300, 0, 10, 3600, 7200),
            "every pre-existing Project copies the global defaults"
        );
    }

    #[test]
    fn migration_0010_leaves_fresh_databases_without_project_settings_rows() {
        let (_dir, mut database) = scratch_database();

        database
            .migrate(&AllowAllMigrations)
            .expect("the migrations apply");

        let count: i64 = database
            .connection()
            .query_row("SELECT COUNT(*) FROM herdr_project_settings", [], |row| {
                row.get(0)
            })
            .expect("project settings are readable");
        assert_eq!(
            count, 0,
            "a fresh database creates tables but seeds settings only at registration"
        );
    }

    #[test]
    fn migration_0018_enforces_one_successor_per_ruling_on_upgraded_stores() {
        let (_dir, mut database) = scratch_database();
        apply_through(&database.connection(), 10).expect("the pre-supersession schema applies");
        {
            let conn = database.connection();
            conn.execute(
                "INSERT INTO rulings (project_id, summary) VALUES ('kan', 'Hold')",
                [],
            )
            .expect("the original ruling lands");
            conn.execute(
                "INSERT INTO rulings (project_id, summary, supersedes_id)
                 VALUES ('kan', 'Proceed', 1)",
                [],
            )
            .expect("the first successor lands");
        }

        let report = database
            .migrate(&AllowAllMigrations)
            .expect("migration 0018 applies");

        assert_eq!(
            report.applied,
            (11..=crate::migrations::LATEST_SCHEMA_VERSION).collect::<Vec<_>>()
        );
        let outcome = database.connection().execute(
            "INSERT INTO rulings (project_id, summary, supersedes_id)
             VALUES ('kan', 'Reconsider', 1)",
            [],
        );
        let error = outcome.expect_err("a second successor is refused after upgrade");
        assert!(
            matches!(&error, rusqlite::Error::SqliteFailure(failure, _) if failure.code == rusqlite::ErrorCode::ConstraintViolation),
            "the schema should enforce one successor: {error}"
        );
    }

    #[test]
    fn migration_0018_enforces_one_successor_per_deferral_on_upgraded_stores() {
        let (_dir, mut database) = scratch_database();
        apply_through(&database.connection(), 10).expect("the pre-supersession schema applies");
        {
            let conn = database.connection();
            conn.execute(
                "INSERT INTO deferrals (project_id, finding_id, reason)
                 VALUES ('kan', 'finding-1', 'Cosmetic only')",
                [],
            )
            .expect("the original deferral lands");
            conn.execute(
                "INSERT INTO deferrals (project_id, finding_id, reason, supersedes_id)
                 VALUES ('kan', 'finding-1', 'Accepted risk', 1)",
                [],
            )
            .expect("the first successor lands");
        }

        database
            .migrate(&AllowAllMigrations)
            .expect("migration 0018 applies");

        let outcome = database.connection().execute(
            "INSERT INTO deferrals (project_id, finding_id, reason, supersedes_id)
             VALUES ('kan', 'finding-1', 'Reopened', 1)",
            [],
        );
        let error = outcome.expect_err("a second successor is refused after upgrade");
        assert!(
            matches!(&error, rusqlite::Error::SqliteFailure(failure, _) if failure.code == rusqlite::ErrorCode::ConstraintViolation),
            "the schema should enforce one successor: {error}"
        );
    }

    #[test]
    fn fresh_stores_enforce_one_successor_per_ruling_and_deferral() {
        let (_dir, mut database) = scratch_database();
        database
            .migrate(&AllowAllMigrations)
            .expect("the migrations apply");
        let conn = database.connection();
        conn.execute(
            "INSERT INTO rulings (project_id, summary) VALUES ('kan', 'Hold')",
            [],
        )
        .expect("the original ruling lands");
        conn.execute(
            "INSERT INTO rulings (project_id, summary, supersedes_id)
             VALUES ('kan', 'Proceed', 1)",
            [],
        )
        .expect("the first successor lands");
        let ruling_outcome = conn.execute(
            "INSERT INTO rulings (project_id, summary, supersedes_id)
             VALUES ('kan', 'Reconsider', 1)",
            [],
        );
        let ruling_error = ruling_outcome.expect_err("a second ruling successor is refused");
        assert!(
            matches!(&ruling_error, rusqlite::Error::SqliteFailure(failure, _) if failure.code == rusqlite::ErrorCode::ConstraintViolation),
            "fresh stores should enforce one ruling successor: {ruling_error}"
        );

        conn.execute(
            "INSERT INTO deferrals (project_id, finding_id, reason)
             VALUES ('kan', 'finding-1', 'Cosmetic only')",
            [],
        )
        .expect("the original deferral lands");
        conn.execute(
            "INSERT INTO deferrals (project_id, finding_id, reason, supersedes_id)
             VALUES ('kan', 'finding-1', 'Accepted risk', 1)",
            [],
        )
        .expect("the first deferral successor lands");
        let deferral_outcome = conn.execute(
            "INSERT INTO deferrals (project_id, finding_id, reason, supersedes_id)
             VALUES ('kan', 'finding-1', 'Reopened', 1)",
            [],
        );
        let deferral_error = deferral_outcome.expect_err("a second deferral successor is refused");
        assert!(
            matches!(&deferral_error, rusqlite::Error::SqliteFailure(failure, _) if failure.code == rusqlite::ErrorCode::ConstraintViolation),
            "fresh stores should enforce one deferral successor: {deferral_error}"
        );
    }

    #[test]
    fn migration_0018_recovers_duplicate_ruling_successors_on_dirty_upgraded_stores() {
        let (_dir, mut database) = scratch_database();
        apply_through(&database.connection(), 10).expect("the pre-supersession schema applies");
        {
            let conn = database.connection();
            conn.execute(
                "INSERT INTO rulings (project_id, summary) VALUES ('kan', 'Hold')",
                [],
            )
            .expect("the original ruling lands");
            conn.execute(
                "INSERT INTO rulings (project_id, summary, supersedes_id)
                 VALUES ('kan', 'Proceed', 1)",
                [],
            )
            .expect("the first successor lands");
            conn.execute(
                "INSERT INTO rulings (project_id, summary, supersedes_id)
                 VALUES ('kan', 'Reconsider', 1)",
                [],
            )
            .expect("the duplicate successor lands");
        }

        database
            .migrate(&AllowAllMigrations)
            .expect("migration 0018 recovers duplicate ruling successors");

        let conn = database.connection();
        let quarantined: (String, i64, i64, String) = conn
            .query_row(
                "SELECT record_kind, successor_id, supersedes_id, detail
                 FROM supersession_duplicate_quarantine",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .expect("the duplicate successor is quarantined");
        assert_eq!(quarantined.0, "ruling");
        assert_eq!(quarantined.1, 3, "the later successor is quarantined");
        assert_eq!(quarantined.2, 1, "the original ruling is named");
        assert!(
            quarantined.3.contains("Reconsider"),
            "the quarantine preserves the successor evidence"
        );

        let audit_detail: String = conn
            .query_row(
                "SELECT detail FROM audit_events
                 WHERE kind = 'migration.supersession_recovery'",
                [],
                |row| row.get(0),
            )
            .expect("recovery names the offending identifiers");
        let audit = serde_json::from_str::<serde_json::Value>(&audit_detail)
            .expect("the recovery detail is JSON");
        assert_eq!(audit["record_kind"], "ruling");
        assert_eq!(audit["successor_id"], 3);
        assert_eq!(audit["supersedes_id"], 1);

        let canonical_supersedes: Option<i64> = conn
            .query_row(
                "SELECT supersedes_id FROM rulings WHERE id = 2",
                [],
                |row| row.get(0),
            )
            .expect("the canonical successor remains linked");
        assert_eq!(canonical_supersedes, Some(1));
        let detached_supersedes: Option<i64> = conn
            .query_row(
                "SELECT supersedes_id FROM rulings WHERE id = 3",
                [],
                |row| row.get(0),
            )
            .expect("the quarantined row stays readable");
        assert_eq!(detached_supersedes, None);

        let outcome = conn.execute(
            "INSERT INTO rulings (project_id, summary, supersedes_id)
             VALUES ('kan', 'Blocked', 1)",
            [],
        );
        let error = outcome.expect_err("a second successor stays refused after recovery");
        assert!(
            matches!(&error, rusqlite::Error::SqliteFailure(failure, _) if failure.code == rusqlite::ErrorCode::ConstraintViolation),
            "the schema should enforce one successor: {error}"
        );
    }

    #[test]
    fn migration_0018_recovers_duplicate_deferral_successors_on_dirty_upgraded_stores() {
        let (_dir, mut database) = scratch_database();
        apply_through(&database.connection(), 10).expect("the pre-supersession schema applies");
        {
            let conn = database.connection();
            conn.execute(
                "INSERT INTO deferrals (project_id, finding_id, reason)
                 VALUES ('kan', 'finding-1', 'Cosmetic only')",
                [],
            )
            .expect("the original deferral lands");
            conn.execute(
                "INSERT INTO deferrals (project_id, finding_id, reason, supersedes_id)
                 VALUES ('kan', 'finding-1', 'Accepted risk', 1)",
                [],
            )
            .expect("the first successor lands");
            conn.execute(
                "INSERT INTO deferrals (project_id, finding_id, reason, supersedes_id)
                 VALUES ('kan', 'finding-1', 'Reopened', 1)",
                [],
            )
            .expect("the duplicate successor lands");
        }

        database
            .migrate(&AllowAllMigrations)
            .expect("migration 0018 recovers duplicate deferral successors");

        let conn = database.connection();
        let quarantined: (String, i64, i64, String) = conn
            .query_row(
                "SELECT record_kind, successor_id, supersedes_id, detail
                 FROM supersession_duplicate_quarantine",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .expect("the duplicate successor is quarantined");
        assert_eq!(quarantined.0, "deferral");
        assert_eq!(quarantined.1, 3, "the later successor is quarantined");
        assert_eq!(quarantined.2, 1, "the original deferral is named");
        assert!(
            quarantined.3.contains("Reopened"),
            "the quarantine preserves the successor evidence"
        );

        let audit_detail: String = conn
            .query_row(
                "SELECT detail FROM audit_events
                 WHERE kind = 'migration.supersession_recovery'",
                [],
                |row| row.get(0),
            )
            .expect("recovery names the offending identifiers");
        let audit = serde_json::from_str::<serde_json::Value>(&audit_detail)
            .expect("the recovery detail is JSON");
        assert_eq!(audit["record_kind"], "deferral");
        assert_eq!(audit["successor_id"], 3);
        assert_eq!(audit["supersedes_id"], 1);

        let canonical_supersedes: Option<i64> = conn
            .query_row(
                "SELECT supersedes_id FROM deferrals WHERE id = 2",
                [],
                |row| row.get(0),
            )
            .expect("the canonical successor remains linked");
        assert_eq!(canonical_supersedes, Some(1));

        let outcome = conn.execute(
            "INSERT INTO deferrals (project_id, finding_id, reason, supersedes_id)
             VALUES ('kan', 'finding-1', 'Blocked', 1)",
            [],
        );
        let error = outcome.expect_err("a second successor stays refused after recovery");
        assert!(
            matches!(&error, rusqlite::Error::SqliteFailure(failure, _) if failure.code == rusqlite::ErrorCode::ConstraintViolation),
            "the schema should enforce one successor: {error}"
        );
    }

    /// The bounded-Task rebuild carries every existing row
    /// across, backfilling the Task facts a legacy row never named
    /// and leaving every other kind's rows free of Task fields.
    #[test]
    fn migration_0024_backfills_and_bounds_task_rows() {
        let (_dir, mut database) = scratch_database();
        apply_through(&database.connection(), 20).expect("the pre-0024 schema applies");
        database
            .connection()
            .execute(
                "INSERT INTO projects
                     (code, name, repository, seed_workspace, default_branch,
                      herdr_session, herdr_workspace, archived, version)
                 VALUES ('CORE', 'Control plane', '/repositories/kanban',
                         '/workspaces/kanban.seed', 'main', 'kanban-main', 'kanban.seed', 0, 1)",
                [],
            )
            .expect("the fixture Project lands");
        database
            .connection()
            .execute_batch(
                "INSERT INTO tickets (project_id, number, kind, priority, state, title, version)
                 VALUES (1, 1, 'task', 'normal', 'draft', 'Archive the old register', 1);
                 INSERT INTO tickets (project_id, number, kind, priority, state, title, version)
                 VALUES (1, 2, 'bug', 'urgent', 'draft', 'Landing drops the branch', 1);",
            )
            .expect("the pre-upgrade Tickets land");

        let report = database
            .migrate(&AllowAllMigrations)
            .expect("the bounded rebuild applies");

        assert_eq!(
            report.applied,
            (21..=crate::migrations::LATEST_SCHEMA_VERSION).collect::<Vec<_>>()
        );
        let conn = database.connection();
        let legacy_task: (Option<String>, Option<String>, String) = conn
            .query_row(
                "SELECT subtype, mode, completion FROM tickets WHERE number = 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .expect("the legacy Task row is readable");
        assert_eq!(
            legacy_task,
            (
                Some("operational".to_owned()),
                Some("human".to_owned()),
                "[\"Completion criteria recorded by migration 0024; this Task predates bounded creation\"]"
                    .to_owned(),
            ),
            "a Task recorded before bounded creation lands bounded, with its backfill recorded"
        );
        let bug: (Option<String>, Option<String>, String) = conn
            .query_row(
                "SELECT subtype, mode, completion FROM tickets WHERE number = 2",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .expect("the Bug row is readable");
        assert_eq!(
            bug,
            (None, None, "[]".to_owned()),
            "no other kind gains Task fields"
        );

        // The backfilled row rehydrates through the store, and the
        // rebuilt schema still refuses deletes and Task rows outside
        // the closed vocabularies.
        use kanban_app::TicketStore as _;
        let store = crate::tickets::SqliteTicketStore::new(&database);
        let task = store
            .find(kanban_domain::TicketId::new(1))
            .expect("the find serves")
            .expect("the legacy Task exists");
        assert_eq!(
            task.subtype(),
            Some(kanban_domain::TaskSubtype::Operational)
        );
        assert_eq!(task.task_mode(), Some(kanban_domain::TaskMode::Human));
        assert_eq!(task.completion().len(), 1);
        assert!(
            conn.execute("DELETE FROM tickets WHERE number = 1", [])
                .is_err(),
            "the delete refusal returns with the rebuilt table"
        );
        assert!(
            conn.execute(
                "INSERT INTO tickets
                     (project_id, number, kind, priority, state, title, subtype, mode, completion)
                 VALUES (1, 3, 'task', 'normal', 'draft', 'A title', 'ghost', 'human',
                         '[\"Done.\"]')",
                [],
            )
            .is_err(),
            "the closed subtype vocabulary is enforced after the rebuild"
        );
        assert!(
            conn.execute(
                "INSERT INTO tickets
                     (project_id, number, kind, priority, state, title, subtype, mode, completion)
                 VALUES (1, 3, 'task', 'normal', 'draft', 'A title', 'research', 'ghost',
                         '[\"Done.\"]')",
                [],
            )
            .is_err(),
            "the closed mode vocabulary is enforced after the rebuild"
        );
    }

    #[test]
    fn pre_migration_hook_is_skipped_when_nothing_is_pending() {
        let (_dir, mut database) = scratch_database();
        database
            .migrate(&AllowAllMigrations)
            .expect("the first run applies");
        let hook = RecordingHook {
            calls: RefCell::new(Vec::new()),
        };

        database.migrate(&hook).expect("the second run succeeds");

        assert!(hook.calls.into_inner().is_empty());
    }

    /// Whether a refused write came from a schema trigger rather than a
    /// built-in constraint.
    fn refused_by_trigger(error: &rusqlite::Error) -> bool {
        matches!(
            error,
            rusqlite::Error::SqliteFailure(code, _)
                if code.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_TRIGGER
        )
    }

    fn refused_as_duplicate(error: &rusqlite::Error) -> bool {
        matches!(
            error,
            rusqlite::Error::SqliteFailure(code, _)
                if code.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE
        )
    }

    /// A database may already hold label and milestone names that differ
    /// only in letter case when the name-case migration arrives. The
    /// migration keeps every such row and judges only later writes.
    #[test]
    fn name_case_migration_keeps_case_variant_pairs_and_refuses_new_ones() {
        // Found by name, so the test holds if the migration is renumbered.
        let version = MIGRATIONS
            .iter()
            .find(|migration| migration.name == "label milestone name case")
            .expect("the name case migration is registered")
            .version;
        let (_dir, mut database) = scratch_database();
        apply_through(&database.connection(), version - 1).expect("the earlier schema applies");
        database
            .connection()
            .execute_batch(
                "INSERT INTO projects
                     (id, code, name, repository, seed_workspace, default_branch,
                      herdr_session, herdr_workspace, archived, version)
                 VALUES (1, 'CORE', 'Control plane', '/repositories/kanban',
                         '/workspaces/kanban.seed', 'main', 'kanban-main',
                         'kanban.seed', 0, 1),
                        (2, 'EDGE', 'Edge tooling', '/repositories/edge',
                         '/workspaces/edge.seed', 'main', 'edge-main',
                         'edge.seed', 0, 1);
                 INSERT INTO issue_labels (id, project_id, name)
                 VALUES (1, 1, 'web'), (2, 1, 'WEB'), (3, 1, 'db');
                 INSERT INTO issue_milestones (id, project_id, name)
                 VALUES (1, 1, 'M1 Foundations'), (2, 1, 'm1 foundations'),
                        (3, 1, 'Hardening');",
            )
            .expect("the case-variant pairs land before the rule");

        let report = database
            .migrate(&AllowAllMigrations)
            .expect("the rule applies over existing case-variant pairs");
        assert!(report.applied.contains(&version), "{:?}", report.applied);

        let conn = database.connection();
        let names = |table: &str| -> Vec<String> {
            conn.prepare(&format!("SELECT name FROM {table} ORDER BY id"))
                .unwrap()
                .query_map([], |row| row.get(0))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap()
        };
        assert_eq!(names("issue_labels"), ["web", "WEB", "db"]);
        assert_eq!(
            names("issue_milestones"),
            ["M1 Foundations", "m1 foundations", "Hardening"]
        );

        for (table, variant, exact, renamed, own_case) in [
            ("issue_labels", "Web", "web", 3, "DB"),
            (
                "issue_milestones",
                "M1 FOUNDATIONS",
                "M1 Foundations",
                3,
                "HARDENING",
            ),
        ] {
            let insert = format!("INSERT INTO {table} (project_id, name) VALUES (?1, ?2)");
            let error = conn
                .execute(&insert, rusqlite::params![1, variant])
                .expect_err("a new case variant is refused");
            assert!(refused_by_trigger(&error), "{table}: {error}");

            let repeat = conn
                .execute(&insert, rusqlite::params![1, exact])
                .expect_err("an exact repeat is refused");
            assert!(
                refused_as_duplicate(&repeat),
                "{table}: an exact repeat still meets the unique constraint: {repeat}"
            );
            assert_eq!(
                conn.execute(
                    &format!("INSERT OR IGNORE INTO {table} (project_id, name) VALUES (?1, ?2)"),
                    rusqlite::params![1, exact],
                )
                .expect("seeding an existing name stays a quiet no-op"),
                0
            );

            conn.execute(&insert, rusqlite::params![2, variant])
                .expect("another project is another scope");

            let rename = format!("UPDATE {table} SET name = ?2 WHERE id = ?1");
            let error = conn
                .execute(&rename, rusqlite::params![renamed, variant])
                .expect_err("a rename into a case variant is refused");
            assert!(refused_by_trigger(&error), "{table}: {error}");
            conn.execute(&rename, rusqlite::params![renamed, own_case])
                .expect("a rename that changes only its own case is free");
            conn.execute(
                &format!("UPDATE {table} SET name = name WHERE id IN (1, 2)"),
                [],
            )
            .expect("a stored pair stays writable while its names stand still");
        }
        assert_eq!(names("issue_labels")[..3], ["web", "WEB", "DB"]);
    }

    /// A schema-52 database upgrades through the current schema without
    /// rewriting the rows it already held, and without writing the file
    /// named by `KANBAN_OLD_FIXTURE`.
    ///
    /// The test copies that sqlite file, migrates only the copy, and
    /// checks the source bytes, mode, and directory listing are unchanged.
    /// Ignored unless requested with `--ignored`.
    #[test]
    #[ignore = "set KANBAN_OLD_FIXTURE to the schema 52 sqlite; migrates a copy only"]
    fn copied_schema_52_fixture_upgrades_without_rewriting_rows() {
        let source = std::path::PathBuf::from(
            std::env::var("KANBAN_OLD_FIXTURE")
                .expect("KANBAN_OLD_FIXTURE names the schema 52 sqlite"),
        );
        let source_bytes = std::fs::read(&source).expect("the fixture file is readable");
        let source_meta = std::fs::metadata(&source).expect("the fixture metadata is readable");
        let source_modified = source_meta
            .modified()
            .expect("the fixture modification time is readable");
        let source_mode = {
            use std::os::unix::fs::PermissionsExt;
            source_meta.permissions().mode()
        };
        let source_dir = source
            .parent()
            .expect("the fixture path names a file in a directory");
        let listing_before = directory_listing(source_dir);
        eprintln!("FIXTURE_SOURCE={}", source.display());

        let copy_dir = kanban_scratch::tempdir().expect("a writable copy directory");
        let copy_path = copy_dir.path().join("kanban.sqlite");
        std::fs::write(&copy_path, &source_bytes).expect("the copy is written");

        let database = crate::db::Database::open(&copy_path).expect("the copy opens");
        let conn = database.connection();
        let version_before: i64 = conn
            .query_row("SELECT MAX(version) FROM schema_migrations", [], |row| {
                row.get(0)
            })
            .expect("the source schema version is readable");
        assert_eq!(version_before, 52, "the fixture must still be schema 52");
        let tickets_before: i64 = conn
            .query_row("SELECT COUNT(*) FROM tickets", [], |row| row.get(0))
            .unwrap();
        let comments_before: i64 = conn
            .query_row("SELECT COUNT(*) FROM comments", [], |row| row.get(0))
            .unwrap();
        let dependencies_before: i64 = conn
            .query_row("SELECT COUNT(*) FROM ticket_dependencies", [], |row| {
                row.get(0)
            })
            .unwrap();
        let titles_before = text_pairs(
            &conn,
            "SELECT COALESCE(title, ''), COALESCE(slice, '') FROM tickets ORDER BY number",
        );
        let revisions_before = text_pairs(
            &conn,
            "SELECT printf('%d.%d', comment_id, revision), text
             FROM comment_revisions ORDER BY comment_id, revision",
        );
        let timeline_before = text_pairs(
            &conn,
            "SELECT printf('%d', id), detail FROM timeline_events
             WHERE kind = 'comment' ORDER BY id",
        );
        let edges_before = text_pairs(
            &conn,
            "SELECT printf('%d', from_ticket), printf('%d', to_ticket)
             FROM ticket_dependencies ORDER BY id",
        );
        drop(conn);

        // The same apply step `Database::migrate` runs, paused before the
        // name-case triggers so that file can be shown not to rewrite rows.
        let mut names_before_triggers = None;
        let mut applied = Vec::new();
        {
            let conn = database.connection();
            for migration in MIGRATIONS
                .iter()
                .filter(|migration| migration.version > version_before)
            {
                if migration.version == 66 {
                    names_before_triggers = Some((
                        text_pairs(
                            &conn,
                            "SELECT printf('%d', id), name FROM issue_labels ORDER BY id",
                        ),
                        text_pairs(
                            &conn,
                            "SELECT printf('%d', id), name FROM issue_milestones ORDER BY id",
                        ),
                    ));
                }
                super::apply_one(&conn, migration)
                    .expect("schema 52 upgrades through the current schema");
                applied.push(migration.version);
            }
        }
        let names_before_triggers =
            names_before_triggers.expect("the name-case migration is in the pending list");
        assert_eq!(applied.first().copied(), Some(53));
        assert_eq!(
            applied.last().copied(),
            Some(crate::migrations::LATEST_SCHEMA_VERSION)
        );
        assert!(
            applied.contains(&65) && applied.contains(&66),
            "close-children and name-case migrations both apply: {applied:?}"
        );
        let public_path = copy_dir.path().join("kanban-runner.sqlite");
        std::fs::write(&public_path, &source_bytes).expect("the runner copy is written");
        let mut via_runner =
            crate::db::Database::open(&public_path).expect("the runner copy opens");
        let report = via_runner
            .migrate(&AllowAllMigrations)
            .expect("Database::migrate upgrades a schema 52 copy");
        assert_eq!(
            report.applied, applied,
            "the public runner applies the same migrations as the paused apply"
        );
        drop(via_runner);

        let conn = database.connection();
        let version: i64 = conn
            .query_row("SELECT MAX(version) FROM schema_migrations", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(version, crate::migrations::LATEST_SCHEMA_VERSION);
        let tickets: i64 = conn
            .query_row("SELECT COUNT(*) FROM tickets", [], |row| row.get(0))
            .unwrap();
        let comments: i64 = conn
            .query_row("SELECT COUNT(*) FROM comments", [], |row| row.get(0))
            .unwrap();
        let dependencies: i64 = conn
            .query_row("SELECT COUNT(*) FROM ticket_dependencies", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(
            (tickets, comments, dependencies),
            (tickets_before, comments_before, dependencies_before)
        );
        assert_eq!((tickets, comments, dependencies), (11, 5, 4));
        assert_eq!(
            text_pairs(
                &conn,
                "SELECT COALESCE(title, ''), COALESCE(slice, '') FROM tickets ORDER BY number",
            ),
            titles_before
        );
        assert_eq!(
            text_pairs(
                &conn,
                "SELECT printf('%d.%d', comment_id, revision), text
                 FROM comment_revisions ORDER BY comment_id, revision",
            ),
            revisions_before
        );
        assert_eq!(
            text_pairs(
                &conn,
                "SELECT printf('%d', id), detail FROM timeline_events
                 WHERE kind = 'comment' ORDER BY id",
            ),
            timeline_before,
            "timeline authors stay in the events that recorded them"
        );
        assert_eq!(
            text_pairs(
                &conn,
                "SELECT printf('%d', from_ticket), printf('%d', to_ticket)
                 FROM ticket_dependencies ORDER BY id",
            ),
            edges_before
        );
        let keys: Vec<String> = conn
            .prepare(
                "SELECT p.code || '-' || t.number
                 FROM tickets AS t
                 JOIN projects AS p ON p.id = t.project_id
                 ORDER BY t.number",
            )
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(
            keys,
            (1..=11)
                .map(|number| format!("OLD-{number}"))
                .collect::<Vec<_>>()
        );
        let setting: (i64, i64) = conn
            .query_row(
                "SELECT auto_close_sub_issues, close_sub_issues_with_parent
                 FROM projects WHERE code = 'OLD'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(setting, (0, 0));
        let triggers: Vec<String> = conn
            .prepare(
                "SELECT name FROM sqlite_master
                 WHERE type = 'trigger' AND name LIKE '%name_case%'
                 ORDER BY name",
            )
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(
            triggers,
            [
                "issue_labels_name_case_insert",
                "issue_labels_name_case_update",
                "issue_milestones_name_case_insert",
                "issue_milestones_name_case_update",
            ]
        );
        let labels_after = text_pairs(
            &conn,
            "SELECT printf('%d', id), name FROM issue_labels ORDER BY id",
        );
        let milestones_after = text_pairs(
            &conn,
            "SELECT printf('%d', id), name FROM issue_milestones ORDER BY id",
        );
        assert_eq!(
            (labels_after, milestones_after),
            names_before_triggers,
            "name-case triggers must not rewrite or invent rows"
        );
        let authors: Vec<(i64, String)> = conn
            .prepare("SELECT id, author FROM comments ORDER BY id")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        let expected_authors: Vec<(i64, String)> = conn
            .prepare(
                "SELECT id, COALESCE(
                     (SELECT json_extract(detail, '$.author')
                      FROM timeline_events
                      WHERE kind = 'comment'
                        AND json_extract(detail, '$.comment_id') = comments.id
                      ORDER BY recorded_at DESC
                      LIMIT 1),
                     ''
                 )
                 FROM comments
                 ORDER BY id",
            )
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(
            authors, expected_authors,
            "a timeline author is kept; a missing one stays empty in storage"
        );
        assert!(
            authors.iter().all(|(_, author)| author != "Unknown author"),
            "the placeholder is a read, not a stored author: {authors:?}"
        );
        eprintln!("FIXTURE_AUTHORS={authors:?}");
        drop(conn);
        drop(database);

        let source_after = std::fs::read(&source).expect("the fixture file is still readable");
        let meta_after =
            std::fs::metadata(&source).expect("the fixture metadata is still readable");
        let mode_after = {
            use std::os::unix::fs::PermissionsExt;
            meta_after.permissions().mode()
        };
        assert_eq!(source_after, source_bytes, "the fixture file bytes changed");
        assert_eq!(
            meta_after.modified().expect("mtime"),
            source_modified,
            "the fixture modification time changed"
        );
        assert_eq!(mode_after, source_mode, "the fixture mode changed");
        assert_eq!(
            directory_listing(source_dir),
            listing_before,
            "the fixture directory gained, lost, or rewrote a file"
        );
    }

    fn text_pairs(conn: &rusqlite::Connection, sql: &str) -> Vec<(String, String)> {
        conn.prepare(sql)
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
    }

    fn directory_listing(root: &std::path::Path) -> Vec<(String, u32, u64, std::time::SystemTime)> {
        use std::os::unix::fs::PermissionsExt;

        let mut rows = Vec::new();
        let mut pending = vec![root.to_path_buf()];
        while let Some(dir) = pending.pop() {
            let mut entries = std::fs::read_dir(&dir)
                .expect("the fixture directory is readable")
                .collect::<Result<Vec<_>, _>>()
                .expect("the fixture directory lists");
            entries.sort_by_key(|entry| entry.file_name());
            for entry in entries {
                let meta = entry.metadata().expect("fixture entry metadata");
                let relative = entry
                    .path()
                    .strip_prefix(root)
                    .expect("an entry stays under the fixture directory")
                    .to_string_lossy()
                    .into_owned();
                rows.push((
                    relative,
                    meta.permissions().mode(),
                    meta.len(),
                    meta.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH),
                ));
                if meta.is_dir() {
                    pending.push(entry.path());
                }
            }
        }
        rows.sort();
        rows
    }
}
