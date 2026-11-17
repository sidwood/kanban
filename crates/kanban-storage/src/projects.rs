//! The SQLite implementation of the Project storage port: rows in
//! `projects`, the global uniqueness of codes, and the application's
//! timeline envelope landing unchanged in the same transaction as
//! every change.

use kanban_app::{ProjectStore, TimelineEnvelope, duplicate_code_error};
use kanban_domain::{
    InitiativeId, NumberKind, Project, ProjectCounters, ProjectId, ProjectRegistration,
    ProjectState,
};
use kanban_dto::ApiError;
use rusqlite::params;

use crate::db::{ConnectionHandle, Database, WriteSpan};
use crate::timeline::insert_event;

/// Every stored column of one Project row, in select order.
pub(crate) const PROJECT_COLUMNS: &str = "id, code, name, repository, seed_workspace, default_branch, herdr_session, herdr_workspace, initiative_id, archived, plan_counter, spec_counter, ticket_counter, version";

/// The Project port over the authoritative database.
pub struct SqliteProjectStore {
    conn: ConnectionHandle,
}

impl SqliteProjectStore {
    /// Share the connection the `database` owns.
    pub fn new(database: &Database) -> Self {
        Self {
            conn: database.connection_handle(),
        }
    }

    /// Lock the shared connection.
    fn lock(&self) -> parking_lot::ReentrantMutexGuard<'_, rusqlite::Connection> {
        self.conn.lock()
    }
}

impl ProjectStore for SqliteProjectStore {
    fn create(
        &self,
        registration: &ProjectRegistration,
        envelope: &dyn Fn(ProjectId) -> TimelineEnvelope,
    ) -> Result<Project, ApiError> {
        let conn = self.lock();
        let span = WriteSpan::begin(&conn).map_err(internal)?;
        // The friendly refusal; the UNIQUE constraint below remains
        // the schema-level guarantee.
        let code = registration.code().as_str();
        if holder_of(&span, "SELECT id FROM projects WHERE code = ?1", code)?.is_some() {
            return Err(duplicate_code_error(code));
        }
        span.execute(
            "INSERT INTO projects
                 (code, name, repository, seed_workspace, default_branch,
                  herdr_session, herdr_workspace, initiative_id, archived, version)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0, 1)",
            params![
                code,
                registration.name(),
                registration.repository(),
                registration.seed_workspace(),
                registration.default_branch(),
                registration.herdr_session(),
                registration.herdr_workspace(),
                registration.initiative().map(|id| id.value() as i64),
            ],
        )
        .map_err(internal)?;
        let id = ProjectId::new(
            span.last_insert_rowid()
                .try_into()
                .map_err(|_| ApiError::internal("the Project identity overflowed"))?,
        );
        append_timeline(&span, &envelope(id))?;
        if crate::linear_issue::issue_schema_ready(&span) {
            crate::linear_issue::seed_project_defaults(&span, id.value() as i64)
                .map_err(|_| ApiError::internal("issue defaults could not be seeded"))?;
        }
        span.commit().map_err(internal)?;
        Ok(Project::new(id, registration.clone()))
    }

    fn find(&self, id: ProjectId) -> Result<Option<Project>, ApiError> {
        let conn = self.lock();
        let row = conn.query_row(
            &format!("SELECT {PROJECT_COLUMNS} FROM projects WHERE id = ?1"),
            params![id.value() as i64],
            decode_row,
        );
        match row {
            Ok(project) => Ok(Some(project)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(error) => Err(internal(error)),
        }
    }

    fn save(&self, project: &Project, envelope: TimelineEnvelope) -> Result<(), ApiError> {
        let conn = self.lock();
        let span = WriteSpan::begin(&conn).map_err(internal)?;
        let archived = project.is_archived();
        let counters = project.counters();
        let registration = project.registration();
        let preceding_version = project.version() - 1;
        // The code, the target repository, and the Seed Workspace are
        // absent from this statement on purpose: they are the anchors
        // every recorded Plan, Spec, Ticket, Workspace, and landing
        // hangs from, so no write path can move them.
        let changed = span
            .execute(
                "UPDATE projects
                 SET archived = ?2,
                     version = ?3,
                     plan_counter = ?4,
                     spec_counter = ?5,
                     ticket_counter = ?6,
                     name = ?8,
                     default_branch = ?9,
                     herdr_session = ?10,
                     herdr_workspace = ?11,
                     initiative_id = ?12,
                     archived_at = CASE
                         WHEN ?2 = 1 THEN strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
                         ELSE archived_at
                     END
                 WHERE id = ?1 AND version = ?7",
                params![
                    project.id().value() as i64,
                    archived,
                    project.version() as i64,
                    counters.last(NumberKind::Plan) as i64,
                    counters.last(NumberKind::Spec) as i64,
                    counters.last(NumberKind::Ticket) as i64,
                    preceding_version as i64,
                    registration.name(),
                    registration.default_branch(),
                    registration.herdr_session(),
                    registration.herdr_workspace(),
                    registration.initiative().map(|id| id.value() as i64),
                ],
            )
            .map_err(internal)?;
        if changed != 1 {
            let current = span.query_row(
                "SELECT version FROM projects WHERE id = ?1",
                params![project.id().value() as i64],
                |row| row.get::<_, i64>(0),
            );
            return match current {
                Ok(current) => Err(ApiError::stale_version(
                    preceding_version,
                    current.unsigned_abs(),
                )),
                Err(rusqlite::Error::QueryReturnedNoRows) => {
                    Err(ApiError::not_found(&format!("project {}", project.id())))
                }
                Err(error) => Err(internal(error)),
            };
        }
        append_timeline(&span, &envelope)?;
        span.commit().map_err(internal)?;
        Ok(())
    }

    fn list(&self) -> Result<Vec<Project>, ApiError> {
        let conn = self.lock();
        let mut statement = conn
            .prepare(&format!(
                "SELECT {PROJECT_COLUMNS} FROM projects ORDER BY id"
            ))
            .map_err(internal)?;
        let rows = statement.query_map([], decode_row).map_err(internal)?;
        let mut projects = Vec::new();
        for row in rows {
            projects.push(row.map_err(internal)?);
        }
        Ok(projects)
    }
}

/// The stored identity whose column holds `value`, if any. The SQL
/// text is fixed per call site; only the bound value varies.
fn holder_of(conn: &rusqlite::Connection, sql: &str, value: &str) -> Result<Option<i64>, ApiError> {
    match conn.query_row(sql, params![value], |row| row.get(0)) {
        Ok(id) => Ok(Some(id)),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
        Err(error) => Err(internal(error)),
    }
}

/// Decode one stored row into the domain aggregate. Every stored
/// value passed validation on the way in, so a failure here is
/// corruption the caller must hear about, not silently accept.
fn decode_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Project> {
    decode_row_at(row, 0)
}

/// Decode one Project row whose columns begin at `offset`, for the
/// joined reads that carry a Project beside other rows.
pub(crate) fn decode_row_at(row: &rusqlite::Row<'_>, offset: usize) -> rusqlite::Result<Project> {
    let id = row.get::<_, i64>(offset)?.unsigned_abs();
    let code: String = row.get(offset + 1)?;
    let name: String = row.get(offset + 2)?;
    let repository: String = row.get(offset + 3)?;
    let seed_workspace: String = row.get(offset + 4)?;
    let default_branch: String = row.get(offset + 5)?;
    let herdr_session: Option<String> = row.get(offset + 6)?;
    let herdr_workspace: String = row.get(offset + 7)?;
    let initiative_id = row
        .get::<_, Option<i64>>(offset + 8)?
        .map(|value| value.unsigned_abs());
    let archived: i64 = row.get(offset + 9)?;
    let counters = ProjectCounters::restore(
        row.get::<_, i64>(offset + 10)?.unsigned_abs(),
        row.get::<_, i64>(offset + 11)?.unsigned_abs(),
        row.get::<_, i64>(offset + 12)?.unsigned_abs(),
    );
    let version = row.get::<_, i64>(offset + 13)?.unsigned_abs();
    let registration = ProjectRegistration::new(
        &code,
        &name,
        &repository,
        &seed_workspace,
        &default_branch,
        &herdr_workspace,
        herdr_session.as_deref(),
        initiative_id.map(InitiativeId::new),
    )
    .map_err(|_| rusqlite::Error::ToSqlConversionFailure(Box::new(CorruptRow)))?;
    let state = if archived == 1 {
        ProjectState::Archived
    } else {
        ProjectState::Active
    };
    Ok(Project::restore(
        ProjectId::new(id),
        registration,
        state,
        counters,
        version,
    ))
}

/// Report a SQLite failure the caller cannot act on.
fn internal(error: rusqlite::Error) -> ApiError {
    ApiError::internal(&error.to_string())
}

/// A stored Project row failed domain validation.
#[derive(Debug)]
struct CorruptRow;

impl std::fmt::Display for CorruptRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "a stored Project row failed validation")
    }
}

impl std::error::Error for CorruptRow {}

/// Insert the application's envelope, unchanged, on the same
/// transaction as the row it records.
fn append_timeline(
    conn: &rusqlite::Connection,
    envelope: &TimelineEnvelope,
) -> Result<(), ApiError> {
    insert_event(conn, envelope).map_err(|error| ApiError::internal(&error.to_string()))
}

#[cfg(test)]
mod project_repository {
    use kanban_app::{InitiativeStore, ProjectStore, TimelineEnvelope};
    use kanban_domain::{
        InitiativeId, InitiativeName, NumberKind, Project, ProjectId, ProjectRegistration,
        ProjectSettings,
    };
    use kanban_dto::{
        ErrorCode, TimelineEntityKind, TimelineEntityRef, TimelineEventKind, TimelineScope,
    };
    use serde_json::json;

    use super::SqliteProjectStore;
    use crate::db::Database;
    use crate::initiatives::SqliteInitiativeStore;
    use crate::migrations::AllowAllMigrations;
    use crate::test_support::scratch_database;
    use crate::timeline::TimelineFilter;

    fn store() -> (kanban_scratch::TempDir, Database, SqliteProjectStore) {
        let (dir, mut database) = scratch_database();
        database
            .migrate(&AllowAllMigrations)
            .expect("the migrations apply");
        let store = SqliteProjectStore::new(&database);
        (dir, database, store)
    }

    /// A registration bound to the standard workspace, with the
    /// session tests vary: `None` selects Herdr's default session.
    fn registration(code: &str, session: Option<&str>) -> ProjectRegistration {
        ProjectRegistration::new(
            code,
            "Control plane",
            "/repositories/kanban",
            "/workspaces/kanban.seed",
            "main",
            "kanban.seed",
            session,
            None,
        )
        .expect("the fixture registration validates")
    }

    fn named(code: &str, session: &str) -> ProjectRegistration {
        registration(code, Some(session))
    }

    /// The envelope the application layer builds for one Project
    /// transition, as the store receives it: on the Project's own
    /// timeline, inside the closed `transition` kind.
    fn transition(id: ProjectId, action: &str, facts: serde_json::Value) -> TimelineEnvelope {
        let mut detail = facts;
        let object = detail.as_object_mut().expect("the facts are an object");
        object.insert("action".to_owned(), serde_json::Value::from(action));
        object.insert("id".to_owned(), serde_json::Value::from(id.value()));
        TimelineEnvelope::project(
            id.value(),
            TimelineEventKind::Transition,
            Some(TimelineEntityRef {
                kind: TimelineEntityKind::Project,
                id: id.value().to_string(),
            }),
            detail,
        )
    }

    /// The envelope builder a registration hands the store.
    fn registered(code: &'static str) -> impl Fn(ProjectId) -> TimelineEnvelope {
        move |id| transition(id, "registered", json!({ "code": code }))
    }

    /// The archive envelope for one Project.
    fn archived(id: ProjectId) -> TimelineEnvelope {
        transition(id, "archived", json!({}))
    }

    /// The settings envelope for one Project.
    fn updated(id: ProjectId) -> TimelineEnvelope {
        transition(id, "updated", json!({ "changed": {} }))
    }

    /// The envelope for persisting minted counters.
    fn counters_saved(id: ProjectId) -> TimelineEnvelope {
        transition(id, "counters_saved", json!({}))
    }

    /// Mint counters through the aggregate, saving after every mint so
    /// optimistic versions stay aligned with storage.
    fn mint_counters(
        store: &SqliteProjectStore,
        project: &mut Project,
        plan: u64,
        spec: u64,
        ticket: u64,
    ) {
        for _ in 0..plan {
            project
                .mint(NumberKind::Plan)
                .expect("active mints a Plan number");
            store
                .save(project, counters_saved(project.id()))
                .expect("the counters persist");
        }
        for _ in 0..spec {
            project
                .mint(NumberKind::Spec)
                .expect("active mints a Spec number");
            store
                .save(project, counters_saved(project.id()))
                .expect("the counters persist");
        }
        for _ in 0..ticket {
            project
                .mint(NumberKind::Ticket)
                .expect("active mints a Ticket number");
            store
                .save(project, counters_saved(project.id()))
                .expect("the counters persist");
        }
    }

    /// Mint one number, persist it, and reload the aggregate from storage.
    fn mint_save_reload(
        store: &SqliteProjectStore,
        project: &mut Project,
        kind: NumberKind,
    ) -> u64 {
        let number = project.mint(kind).expect("active mints");
        store
            .save(project, counters_saved(project.id()))
            .expect("the counters persist");
        *project = store
            .find(project.id())
            .expect("the find serves")
            .expect("the Project exists");
        number
    }

    /// One stored row's binding facts: the session name, the target
    /// workspace, and whether the row is archived.
    type StoredRow = (i64, String, Option<String>, String, i64);

    fn stored_rows(database: &Database) -> Vec<StoredRow> {
        let conn = database.connection();
        let mut statement = conn
            .prepare(
                "SELECT id, code, herdr_session, herdr_workspace, archived \
                 FROM projects ORDER BY id",
            )
            .expect("the projects table is readable");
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
    }

    /// Every timeline row as stored: scope, Project identity, kind,
    /// entity reference, and detail.
    type StoredTimelineRow = (
        String,
        String,
        String,
        Option<String>,
        Option<String>,
        serde_json::Value,
    );

    fn timeline_rows(database: &Database) -> Vec<StoredTimelineRow> {
        let conn = database.connection();
        let mut statement = conn
            .prepare(
                "SELECT scope, project_id, kind, entity_kind, entity_id, detail
                 FROM timeline_events ORDER BY id",
            )
            .expect("the timeline is readable");
        statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    serde_json::from_str(&row.get::<_, String>(5)?)
                        .expect("the stored detail is JSON"),
                ))
            })
            .expect("the timeline query runs")
            .collect::<Result<Vec<_>, _>>()
            .expect("the timeline rows decode")
    }

    #[test]
    fn creating_lands_the_row_and_its_timeline_append() {
        let (_dir, database, store) = store();

        let project = store
            .create(&named("CORE", "kanban-main"), &registered("CORE"))
            .expect("the registration lands");

        assert_eq!(project.id().value(), 1);
        assert_eq!(
            stored_rows(&database),
            vec![(
                1,
                "CORE".to_owned(),
                Some("kanban-main".to_owned()),
                "kanban.seed".to_owned(),
                0,
            )]
        );
        assert_eq!(
            timeline_rows(&database),
            vec![(
                "project".to_owned(),
                "1".to_owned(),
                "transition".to_owned(),
                Some("project".to_owned()),
                Some("1".to_owned()),
                json!({ "code": "CORE", "action": "registered", "id": 1 }),
            )],
            "the envelope reaches the Project's own timeline unchanged"
        );
    }

    #[test]
    fn creating_without_a_session_stores_absence() {
        let (_dir, database, store) = store();

        let project = store
            .create(&registration("CORE", None), &registered("CORE"))
            .expect("the sessionless registration lands");

        assert_eq!(project.registration().herdr_session(), None);
        assert_eq!(
            stored_rows(&database),
            vec![(1, "CORE".to_owned(), None, "kanban.seed".to_owned(), 0,)],
            "absence stores NULL beside the required workspace"
        );
        let found = store
            .find(ProjectId::new(1))
            .expect("the find serves")
            .expect("the Project exists");
        assert_eq!(found.registration().herdr_session(), None);
        assert_eq!(found.registration().herdr_workspace(), "kanban.seed");
    }

    #[test]
    fn creating_refuses_a_duplicate_code() {
        let (_dir, database, store) = store();
        store
            .create(&named("CORE", "kanban-main"), &registered("CORE"))
            .expect("the first registration lands");

        let error = store
            .create(&named("CORE", "wave-main"), &registered("CORE"))
            .expect_err("the duplicate code is refused");

        assert_eq!(error.code, ErrorCode::InvalidRequest);
        assert_eq!(
            error.message,
            "the project code `CORE` is already registered"
        );
        assert_eq!(stored_rows(&database).len(), 1);
        assert_eq!(
            timeline_rows(&database).len(),
            1,
            "the refusal appended nothing"
        );
    }

    #[test]
    fn creating_allows_two_projects_to_share_a_session_name() {
        let (_dir, database, store) = store();
        store
            .create(&named("CORE", "kanban-main"), &registered("CORE"))
            .expect("the first registration lands");

        store
            .create(&named("WAVE", "kanban-main"), &registered("WAVE"))
            .expect("the shared session name is no longer exclusive");

        assert_eq!(stored_rows(&database).len(), 2);
        let found = store
            .find(ProjectId::new(2))
            .expect("the find serves")
            .expect("the Project exists");
        assert_eq!(found.registration().herdr_session(), Some("kanban-main"));
    }

    #[test]
    fn creating_refuses_an_unknown_initiative() {
        let (_dir, database, store) = store();
        let registration = ProjectRegistration::new(
            "CORE",
            "Control plane",
            "/repositories/kanban",
            "/workspaces/kanban.seed",
            "main",
            "kanban.seed",
            Some("kanban-main"),
            Some(InitiativeId::new(9)),
        )
        .expect("the fixture registration validates");

        let error = store
            .create(&registration, &registered("CORE"))
            .expect_err("the foreign key refuses the unknown Initiative");

        assert_eq!(error.code, ErrorCode::Internal, "the app checks first");
        assert!(stored_rows(&database).is_empty());
        assert!(timeline_rows(&database).is_empty());
    }

    #[test]
    fn creating_links_a_stored_initiative() {
        let (_dir, database, _store) = store();
        let initiatives = SqliteInitiativeStore::new(&database);
        let initiative = initiatives
            .create(
                &InitiativeName::new("Reliability").expect("the name validates"),
                &|id| {
                    TimelineEnvelope::global(
                        TimelineEventKind::Transition,
                        Some(TimelineEntityRef {
                            kind: TimelineEntityKind::Initiative,
                            id: id.value().to_string(),
                        }),
                        json!({ "name": "Reliability", "action": "created", "id": id.value() }),
                    )
                },
            )
            .expect("the Initiative lands");
        let store = SqliteProjectStore::new(&database);
        let registration = ProjectRegistration::new(
            "CORE",
            "Control plane",
            "/repositories/kanban",
            "/workspaces/kanban.seed",
            "main",
            "kanban.seed",
            Some("kanban-main"),
            Some(initiative.id()),
        )
        .expect("the fixture registration validates");
        store
            .create(&registration, &registered("CORE"))
            .expect("the registration lands");

        let found = store
            .find(ProjectId::new(1))
            .expect("the find serves")
            .expect("the Project exists");
        assert_eq!(
            found.registration().initiative(),
            Some(initiative.id()),
            "the Initiative link round-trips"
        );
    }

    #[test]
    fn finding_returns_the_stored_project_or_none() {
        let (_dir, _database, store) = store();
        store
            .create(&named("CORE", "kanban-main"), &registered("CORE"))
            .expect("the registration lands");

        let found = store
            .find(ProjectId::new(1))
            .expect("the find serves")
            .expect("the Project exists");
        assert_eq!(found.code().as_str(), "CORE");
        assert_eq!(found.version(), 1);
        assert!(
            store
                .find(ProjectId::new(9))
                .expect("the find serves")
                .is_none()
        );
    }

    #[test]
    fn saving_persists_the_archive_and_its_append() {
        let (_dir, database, store) = store();
        let mut project = store
            .create(&named("CORE", "kanban-main"), &registered("CORE"))
            .expect("the registration lands");
        project.archive().expect("active archives");

        store
            .save(&project, archived(project.id()))
            .expect("the save lands");

        assert_eq!(
            stored_rows(&database),
            vec![(
                1,
                "CORE".to_owned(),
                Some("kanban-main".to_owned()),
                "kanban.seed".to_owned(),
                1,
            )]
        );
        let archived_at: Option<String> = {
            let conn = database.connection();
            conn.query_row("SELECT archived_at FROM projects WHERE id = 1", [], |row| {
                row.get(0)
            })
            .expect("the archived timestamp is readable")
        };
        assert!(
            archived_at.is_some_and(|stamp| !stamp.is_empty()),
            "archiving records when it happened"
        );
        assert_eq!(
            timeline_rows(&database)
                .last()
                .cloned()
                .expect("the archive appended"),
            (
                "project".to_owned(),
                "1".to_owned(),
                "transition".to_owned(),
                Some("project".to_owned()),
                Some("1".to_owned()),
                json!({ "action": "archived", "id": 1 }),
            )
        );
    }

    #[test]
    fn durable_counters_stay_monotonic_across_reload() {
        let (_dir, database, store) = store();
        let mut project = store
            .create(&named("CORE", "kanban-main"), &registered("CORE"))
            .expect("the registration lands");

        assert_eq!(mint_save_reload(&store, &mut project, NumberKind::Plan), 1);
        assert_eq!(mint_save_reload(&store, &mut project, NumberKind::Spec), 1);
        assert_eq!(
            mint_save_reload(&store, &mut project, NumberKind::Ticket),
            1
        );

        let mut reloaded = store
            .find(project.id())
            .expect("the find serves")
            .expect("the Project exists");
        assert_eq!(reloaded.counters().last(NumberKind::Plan), 1);
        assert_eq!(reloaded.counters().last(NumberKind::Spec), 1);
        assert_eq!(reloaded.counters().last(NumberKind::Ticket), 1);

        assert_eq!(
            reloaded.mint(NumberKind::Plan).expect("active mints"),
            2,
            "the Plan counter resumes past the last stored number"
        );
        assert_eq!(
            reloaded.mint(NumberKind::Spec).expect("active mints"),
            2,
            "the Spec counter resumes past the last stored number"
        );
        assert_eq!(
            reloaded.mint(NumberKind::Ticket).expect("active mints"),
            2,
            "the Ticket counter resumes past the last stored number"
        );
        assert_eq!(
            database
                .connection()
                .query_row(
                    "SELECT plan_counter, spec_counter, ticket_counter FROM projects WHERE id = 1",
                    [],
                    |row| Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, i64>(2)?
                    )),
                )
                .expect("the stored counters are readable"),
            (1, 1, 1)
        );
    }

    #[test]
    fn archiving_preserves_the_minted_counters() {
        let (_dir, _database, store) = store();
        let mut project = store
            .create(&named("CORE", "kanban-main"), &registered("CORE"))
            .expect("the registration lands");
        mint_counters(&store, &mut project, 3, 1, 7);
        project = store
            .find(project.id())
            .expect("the find serves")
            .expect("the Project exists");
        project.archive().expect("active archives");

        store
            .save(&project, archived(project.id()))
            .expect("the save lands");

        let found = store
            .find(ProjectId::new(1))
            .expect("the find serves")
            .expect("the Project exists");
        assert!(found.is_archived());
        assert_eq!(found.counters().last(NumberKind::Plan), 3);
        assert_eq!(found.counters().last(NumberKind::Spec), 1);
        assert_eq!(found.counters().last(NumberKind::Ticket), 7);
    }

    #[test]
    fn saving_persists_the_counters_the_aggregate_holds() {
        let (_dir, _database, store) = store();
        let mut project = store
            .create(&named("CORE", "kanban-main"), &registered("CORE"))
            .expect("the registration lands");
        mint_counters(&store, &mut project, 4, 2, 6);
        project.archive().expect("active archives");

        store
            .save(&project, archived(project.id()))
            .expect("the save lands");

        let found = store
            .find(ProjectId::new(1))
            .expect("the find serves")
            .expect("the Project exists");
        assert_eq!(found.counters().last(NumberKind::Plan), 4);
        assert_eq!(found.counters().last(NumberKind::Spec), 2);
        assert_eq!(found.counters().last(NumberKind::Ticket), 6);
    }

    #[test]
    fn saving_changed_settings_persists_them_and_leaves_the_anchors_alone() {
        let (_dir, _database, store) = store();
        let initiatives = SqliteInitiativeStore::new(&_database);
        let initiative = initiatives
            .create(
                &InitiativeName::new("Recovery").expect("the fixture name validates"),
                &|id| {
                    TimelineEnvelope::global(
                        TimelineEventKind::Transition,
                        None,
                        json!({ "action": "created", "id": id.value() }),
                    )
                },
            )
            .expect("the Initiative lands")
            .id();
        let mut project = store
            .create(&named("CORE", "kanban-main"), &registered("CORE"))
            .expect("the registration lands");

        project
            .update_settings(
                ProjectSettings::new(
                    "Recovery control plane",
                    "trunk",
                    "kanban.control",
                    Some("kanban-control"),
                    Some(initiative),
                )
                .expect("well-formed settings are accepted"),
            )
            .expect("an active Project takes its settings");
        store
            .save(&project, updated(project.id()))
            .expect("the settings persist");

        let reloaded = store
            .find(project.id())
            .expect("the store serves")
            .expect("the Project is stored");
        let registration = reloaded.registration();
        assert_eq!(registration.name(), "Recovery control plane");
        assert_eq!(registration.default_branch(), "trunk");
        assert_eq!(registration.herdr_workspace(), "kanban.control");
        assert_eq!(registration.herdr_session(), Some("kanban-control"));
        assert_eq!(registration.initiative(), Some(initiative));
        assert_eq!(registration.code().as_str(), "CORE");
        assert_eq!(registration.repository(), "/repositories/kanban");
        assert_eq!(registration.seed_workspace(), "/workspaces/kanban.seed");
        assert_eq!(reloaded.version(), 2);
    }

    #[test]
    fn clearing_the_session_and_the_initiative_persists_their_absence() {
        let (_dir, _database, store) = store();
        let mut project = store
            .create(&named("CORE", "kanban-main"), &registered("CORE"))
            .expect("the registration lands");

        project
            .update_settings(
                ProjectSettings::new("Control plane", "main", "kanban.seed", None, None)
                    .expect("well-formed settings are accepted"),
            )
            .expect("an active Project takes its settings");
        store
            .save(&project, updated(project.id()))
            .expect("the settings persist");

        let reloaded = store
            .find(project.id())
            .expect("the store serves")
            .expect("the Project is stored");
        assert_eq!(reloaded.registration().herdr_session(), None);
        assert_eq!(reloaded.registration().initiative(), None);
    }

    #[test]
    fn a_stale_settings_write_changes_nothing() {
        let (_dir, database, store) = store();
        let project = store
            .create(&named("CORE", "kanban-main"), &registered("CORE"))
            .expect("the registration lands");
        let settings = |name: &str| {
            ProjectSettings::new(name, "main", "kanban.seed", Some("kanban-main"), None)
                .expect("well-formed settings are accepted")
        };
        let mut winner = project.clone();
        winner
            .update_settings(settings("Winner"))
            .expect("an active Project takes its settings");
        store
            .save(&winner, updated(winner.id()))
            .expect("the first save lands");
        let mut stale = project;
        stale
            .update_settings(settings("Loser"))
            .expect("an active Project takes its settings");
        let timeline_before = timeline_rows(&database).len();

        let error = store
            .save(&stale, updated(stale.id()))
            .expect_err("the stale save is refused");

        assert_eq!(error.code, ErrorCode::StaleVersion);
        assert_eq!(
            timeline_rows(&database).len(),
            timeline_before,
            "a stale save must not append a timeline row"
        );
        let reloaded = store
            .find(winner.id())
            .expect("the store serves")
            .expect("the Project is stored");
        assert_eq!(reloaded.registration().name(), "Winner");
    }

    #[test]
    fn saving_an_unknown_project_is_not_found() {
        let (_dir, _database, store) = store();
        let ghost = Project::new(ProjectId::new(9), named("CORE", "kanban-main"));

        let error = store
            .save(&ghost, archived(ghost.id()))
            .expect_err("the unknown Project is refused");

        assert_eq!(error.code, ErrorCode::NotFound);
    }

    #[test]
    fn a_stale_storage_write_returns_stale_version_without_a_timeline_row() {
        let (_dir, database, store) = store();
        let project = store
            .create(&named("CORE", "kanban-main"), &registered("CORE"))
            .expect("the registration lands");
        let mut stale = project.clone();
        stale.archive().expect("active archives");
        let mut current = project;
        current.archive().expect("active archives");
        store
            .save(&current, archived(current.id()))
            .expect("the first save lands");
        let timeline_before = timeline_rows(&database).len();

        let error = store
            .save(&stale, archived(stale.id()))
            .expect_err("the stale save is refused");

        assert_eq!(error.code, ErrorCode::StaleVersion);
        assert_eq!(error.current_version, Some(2));
        assert_eq!(
            timeline_rows(&database).len(),
            timeline_before,
            "a stale save must not append a timeline row"
        );
        assert_eq!(
            stored_rows(&database),
            vec![(
                1,
                "CORE".to_owned(),
                Some("kanban-main".to_owned()),
                "kanban.seed".to_owned(),
                1,
            )],
            "the winning write must remain authoritative"
        );
    }

    /// A Project's own history is read back through the timeline query
    /// surface, so every row it lands must sit inside the closed
    /// vocabulary the query decodes. Rows outside it would make the
    /// whole Project query fail and need a migration to repair.
    #[test]
    fn project_history_decodes_from_the_projects_own_timeline() {
        let (_dir, database, store) = store();
        let mut project = store
            .create(&named("CORE", "kanban-main"), &registered("CORE"))
            .expect("the registration lands");
        project.archive().expect("active archives");
        store
            .save(&project, archived(project.id()))
            .expect("the archive lands");

        let rows = database
            .query_timeline(&TimelineFilter::of(TimelineScope::Project(1)))
            .expect("the Project timeline is readable");

        assert_eq!(rows.len(), 2, "registration and archive both land");
        for row in &rows {
            assert_eq!(row.scope, "project");
            assert_eq!(row.project_id, "1");
            assert_eq!(
                TimelineEventKind::parse(&row.kind),
                Some(TimelineEventKind::Transition),
                "`{}` must decode without migration repair",
                row.kind
            );
            assert_eq!(
                row.entity_kind
                    .as_deref()
                    .and_then(TimelineEntityKind::parse),
                Some(TimelineEntityKind::Project)
            );
            assert_eq!(row.entity_id.as_deref(), Some("1"));
        }
        assert_eq!(
            rows.iter()
                .map(|row| row.detail["action"].clone())
                .collect::<Vec<_>>(),
            vec![json!("registered"), json!("archived")],
            "the action names each transition"
        );
    }

    #[test]
    fn listing_covers_every_project_in_id_order() {
        let (_dir, _database, store) = store();
        for (code, session) in [("CORE", Some("kanban-main")), ("WAVE", None)] {
            store
                .create(&registration(code, session), &move |id| {
                    transition(id, "registered", json!({ "code": code }))
                })
                .expect("the registration lands");
        }

        let listed = store.list().expect("the list serves");

        let bindings: Vec<_> = listed
            .iter()
            .map(|project| {
                (
                    project.code().as_str(),
                    project.registration().herdr_session(),
                    project.registration().herdr_workspace(),
                )
            })
            .collect();
        assert_eq!(
            bindings,
            vec![
                ("CORE", Some("kanban-main"), "kanban.seed"),
                ("WAVE", None, "kanban.seed"),
            ]
        );
    }

    #[test]
    fn deleting_a_project_is_refused_by_the_schema() {
        let (_dir, _database, store) = store();
        store
            .create(&named("CORE", "kanban-main"), &registered("CORE"))
            .expect("the registration lands");

        let outcome = store
            .lock()
            .execute("DELETE FROM projects WHERE id = 1", []);

        let error = outcome.expect_err("the schema must refuse deletes");
        assert!(
            error.to_string().contains("never deleted"),
            "the refusal should say never deleted, got: {error}"
        );
        let survivor = store
            .find(ProjectId::new(1))
            .expect("the find serves")
            .expect("the Project survives");
        assert_eq!(survivor.code().as_str(), "CORE");
    }

    #[test]
    fn the_store_serves_through_a_shared_connection() {
        let (_dir, _database, store) = store();
        let boxed: Box<dyn ProjectStore> = Box::new(store);

        // The boxed trait object must be usable from another thread:
        // the core serves commands across transport threads.
        let served = std::thread::spawn(move || {
            boxed
                .create(&named("CORE", "kanban-main"), &registered("CORE"))
                .map(|project| project.code().as_str().to_owned())
        })
        .join()
        .expect("the serving thread finishes");

        assert_eq!(
            served.expect("the threaded registration lands"),
            "CORE",
            "the port is Send + Sync over one connection"
        );
    }
}
