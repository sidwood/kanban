//! The SQLite implementation of the Ticket storage port: rows in
//! `tickets` carrying the Project, the minted number, the kind whose
//! schema the Ticket holds, the priority, the lifecycle state, and
//! the kind-specific fields — including a Bug's capture facts, its
//! qualification, and the vendor-neutral collections it carries, and
//! a Task's subtype, mode, completion criteria, and optional schedule
//! or due-date timing (DR-TK-06, DR-TK-07) — with the application's
//! timeline envelope landing unchanged in the same transaction as
//! every change. Creating a Ticket persists the Project counter its
//! number minted in the same write; saving an applied Ticket moves
//! its row under the version the aggregate moved from. The
//! schema-level CHECK and shape triggers keep each kind to
//! exactly its own fields and the trigger keeps Tickets never
//! deleted; every stored value passed domain validation on the way
//! in, so a row that fails to rehydrate is corruption the caller
//! must hear about.

use kanban_app::{TicketStore, TimelineEnvelope};
use kanban_domain::{
    AcceptanceCriterion, BugFacts, BugQualification, BugTicket, CompletionCriterion, EvidenceId,
    ExternalReference, ImplementationTicket, OccurrenceSnapshot, Priority, Project, ProjectId,
    Severity, SpecId, SpecNumber, TaskMode, TaskSubtype, TaskTicket, TaskTiming, Ticket,
    TicketBody, TicketId, TicketNumber, TicketState, UserStoryRef, VerificationStep,
    WorkflowStateType,
};
use kanban_dto::ApiError;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::db::{ConnectionHandle, Database, WriteSpan};
use crate::timeline::insert_event;

/// Every stored column of one Ticket row, in select order.
pub(crate) const TICKET_COLUMNS: &str = "id, project_id, number, kind, priority, state, spec_id, title, slice, criteria, actual_behaviour, reporter_evidence, bug_qualification, bug_facts, subtype, mode, completion, scheduled_for, due, profile, pinned_version, predecessor_id, version";

/// The Ticket port over the authoritative database.
pub struct SqliteTicketStore {
    conn: ConnectionHandle,
}

impl SqliteTicketStore {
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

impl TicketStore for SqliteTicketStore {
    /// Replace one Ticket by reassignment (DR-DE-07) in one
    /// transaction: the Project counter the replacement's number
    /// minted, the superseded original's row move under its version
    /// guard, the replacement's row referencing its predecessor, and
    /// both timeline envelopes — the creation row, then the
    /// supersession row — land together or not at all.
    fn reassign(
        &self,
        project: &Project,
        original: &Ticket,
        number: TicketNumber,
        priority: Priority,
        body: &TicketBody,
        envelopes: &dyn Fn(TicketId) -> (TimelineEnvelope, TimelineEnvelope),
    ) -> Result<Ticket, ApiError> {
        let conn = self.lock();
        let span = WriteSpan::begin(&conn).map_err(internal)?;
        // The minted number and the Project row move together: a
        // stale writer can never rewind a minted counter.
        let project_preceding = project.version() - 1;
        let changed = span
            .execute(
                "UPDATE projects
                 SET ticket_counter = ?2,
                     version = ?3
                 WHERE id = ?1 AND version = ?4",
                params![
                    project.id().value() as i64,
                    number.value() as i64,
                    project.version() as i64,
                    project_preceding as i64,
                ],
            )
            .map_err(internal)?;
        if changed != 1 {
            return Err(project_write_refused(
                &span,
                project.id(),
                project_preceding,
            ));
        }
        // The supersession moves the original's state and version
        // alone: every other recorded fact stands.
        let preceding = original.version() - 1;
        let changed = span
            .execute(
                "UPDATE tickets
                 SET state = ?2, version = ?3
                 WHERE id = ?1 AND version = ?4",
                params![
                    original.id().value() as i64,
                    original.state().wire_name(),
                    original.version() as i64,
                    preceding as i64,
                ],
            )
            .map_err(internal)?;
        if changed != 1 {
            return Err(ticket_write_refused(&span, original.id(), preceding));
        }
        sync_issue_state_after_legacy_move(&span, original)?;
        let stored = StoredTicket::of(priority, body);
        span.execute(
            "INSERT INTO tickets
                 (project_id, number, kind, priority, state, spec_id, title, slice,
                  criteria, actual_behaviour, reporter_evidence, bug_qualification,
                  bug_facts, subtype, mode, completion, scheduled_for, due,
                  due_date, predecessor_id, version)
             VALUES (?1, ?2, ?3, ?4, 'draft', ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13,
                     ?14, ?15, ?16, ?17, '', ?18, 1)",
            params![
                project.id().value() as i64,
                number.value() as i64,
                stored.kind,
                stored.priority,
                stored.spec_id,
                stored.title,
                stored.slice,
                stored.criteria,
                stored.actual_behaviour,
                stored.reporter_evidence,
                stored.bug_qualification,
                stored.bug_facts,
                stored.subtype,
                stored.mode,
                stored.completion,
                stored.scheduled_for,
                stored.due,
                original.id().value() as i64,
            ],
        )
        .map_err(internal)?;
        let id = TicketId::new(
            span.last_insert_rowid()
                .try_into()
                .map_err(|_| ApiError::internal("the Ticket identity overflowed"))?,
        );
        seed_issue_projection(&span, id, &priority, TicketState::Draft)?;
        let (created, superseded) = envelopes(id);
        append_timeline(&span, &created)?;
        append_timeline(&span, &superseded)?;
        span.commit().map_err(internal)?;
        Ok(Ticket::replacement(
            id,
            original.project(),
            number,
            priority,
            original.id(),
            body.clone(),
        ))
    }

    fn create(
        &self,
        project: &Project,
        number: TicketNumber,
        priority: Priority,
        body: &TicketBody,
        envelope: &dyn Fn(TicketId) -> TimelineEnvelope,
    ) -> Result<Ticket, ApiError> {
        let conn = self.lock();
        let span = WriteSpan::begin(&conn).map_err(internal)?;
        // The minted number and the Project row move together: a
        // stale writer can never rewind a minted counter.
        let preceding_version = project.version() - 1;
        let changed = span
            .execute(
                "UPDATE projects
                 SET ticket_counter = ?2,
                     version = ?3
                 WHERE id = ?1 AND version = ?4",
                params![
                    project.id().value() as i64,
                    number.value() as i64,
                    project.version() as i64,
                    preceding_version as i64,
                ],
            )
            .map_err(internal)?;
        if changed != 1 {
            return Err(project_write_refused(
                &span,
                project.id(),
                preceding_version,
            ));
        }
        let stored = StoredTicket::of(priority, body);
        span.execute(
            "INSERT INTO tickets
                 (project_id, number, kind, priority, state, spec_id, title, slice,
                  criteria, actual_behaviour, reporter_evidence, bug_qualification,
                  bug_facts, subtype, mode, completion, scheduled_for, due, due_date, version)
             VALUES (?1, ?2, ?3, ?4, 'draft', ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13,
                     ?14, ?15, ?16, ?17, '', 1)",
            params![
                project.id().value() as i64,
                number.value() as i64,
                stored.kind,
                stored.priority,
                stored.spec_id,
                stored.title,
                stored.slice,
                stored.criteria,
                stored.actual_behaviour,
                stored.reporter_evidence,
                stored.bug_qualification,
                stored.bug_facts,
                stored.subtype,
                stored.mode,
                stored.completion,
                stored.scheduled_for,
                stored.due,
            ],
        )
        .map_err(internal)?;
        let id = TicketId::new(
            span.last_insert_rowid()
                .try_into()
                .map_err(|_| ApiError::internal("the Ticket identity overflowed"))?,
        );
        seed_issue_projection(&span, id, &priority, TicketState::Draft)?;
        append_timeline(&span, &envelope(id))?;
        span.commit().map_err(internal)?;
        Ok(Ticket::new(
            id,
            project.id(),
            number,
            priority,
            body.clone(),
        ))
    }

    fn save(&self, ticket: &Ticket, envelope: TimelineEnvelope) -> Result<(), ApiError> {
        let conn = self.lock();
        let span = WriteSpan::begin(&conn).map_err(internal)?;
        move_row(&span, ticket)?;
        append_timeline(&span, &envelope)?;
        span.commit().map_err(internal)?;
        Ok(())
    }

    fn find(&self, id: TicketId) -> Result<Option<Ticket>, ApiError> {
        let conn = self.lock();
        let row = conn.query_row(
            &format!("SELECT {TICKET_COLUMNS} FROM tickets WHERE id = ?1"),
            params![id.value() as i64],
            load_ticket_row,
        );
        match row {
            Ok(loaded) => loaded.rehydrate().map(Some).map_err(internal),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(error) => Err(internal(error)),
        }
    }

    fn list(&self, project: ProjectId) -> Result<Vec<Ticket>, ApiError> {
        let conn = self.lock();
        let mut statement = conn
            .prepare(&format!(
                "SELECT {TICKET_COLUMNS} FROM tickets WHERE project_id = ?1 ORDER BY id"
            ))
            .map_err(internal)?;
        let rows = statement
            .query_map(params![project.value() as i64], load_ticket_row)
            .map_err(internal)?;
        let mut tickets = Vec::new();
        for row in rows {
            let loaded = row.map_err(internal)?;
            tickets.push(loaded.rehydrate().map_err(internal)?);
        }
        Ok(tickets)
    }

    fn begin_secondary_effects(&self) {
        crate::issue_store::begin_secondary_effect_recording();
    }

    fn take_secondary_effects(&self) -> Vec<kanban_app::SecondaryEffect> {
        crate::issue_store::take_secondary_effect_recording()
    }
}

/// Move the Ticket row under the version the aggregate moved from,
/// inside the caller's write span. Every stored column the aggregate
/// owns lands together, so a moved row never splits from the version
/// that moved it; a row that no longer holds the preceding version
/// refuses the move.
pub(crate) fn move_row(span: &WriteSpan<'_>, ticket: &Ticket) -> Result<(), ApiError> {
    let stored = StoredTicket::of(ticket.priority(), ticket.body());
    let preceding_version = ticket.version() - 1;
    // A legacy write that changes the priority moves the Linear
    // priority with it, the same way the migration maps stored rows;
    // one that keeps the priority leaves whatever the issue model
    // last held, so an operator's own priority edit survives an
    // unrelated legacy save. An explicit legacy assignment — the
    // aggregate moved through `prioritise` — carries the Linear
    // priority with it even onto the bucket the row already holds,
    // because No priority (0) and a real normal (3) share the legacy
    // normal bucket while meaning different priorities.
    let prior_priority: Option<String> = span
        .query_row(
            "SELECT priority FROM tickets WHERE id = ?1 AND version = ?2",
            params![ticket.id().value() as i64, preceding_version as i64],
            |row| row.get(0),
        )
        .optional()
        .map_err(internal)?;
    let priority_carried_unchanged = !ticket.priority_reassigned()
        && prior_priority.as_deref() == Some(ticket.priority().wire_name());
    let changed = if priority_carried_unchanged {
        span.execute(
            "UPDATE tickets
             SET priority = ?2, state = ?3, spec_id = ?4, title = ?5, slice = ?6,
                 criteria = ?7, actual_behaviour = ?8, reporter_evidence = ?9,
                 bug_qualification = ?10, bug_facts = ?11, profile = ?12,
                 pinned_version = ?13, version = ?14,
                 updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
             WHERE id = ?1 AND version = ?15",
            params![
                ticket.id().value() as i64,
                stored.priority,
                ticket.state().wire_name(),
                stored.spec_id,
                stored.title,
                stored.slice,
                stored.criteria,
                stored.actual_behaviour,
                stored.reporter_evidence,
                stored.bug_qualification,
                stored.bug_facts,
                ticket.profile().map(|name| name.as_str()),
                ticket.pinned_version().map(|version| version as i64),
                ticket.version() as i64,
                preceding_version as i64,
            ],
        )
        .map_err(internal)?
    } else {
        span.execute(
            "UPDATE tickets
             SET priority = ?2, state = ?3, spec_id = ?4, title = ?5, slice = ?6,
                 criteria = ?7, actual_behaviour = ?8, reporter_evidence = ?9,
                 bug_qualification = ?10, bug_facts = ?11, profile = ?12,
                 pinned_version = ?13, version = ?14,
                 linear_priority = ?16,
                 updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
             WHERE id = ?1 AND version = ?15",
            params![
                ticket.id().value() as i64,
                stored.priority,
                ticket.state().wire_name(),
                stored.spec_id,
                stored.title,
                stored.slice,
                stored.criteria,
                stored.actual_behaviour,
                stored.reporter_evidence,
                stored.bug_qualification,
                stored.bug_facts,
                ticket.profile().map(|name| name.as_str()),
                ticket.pinned_version().map(|version| version as i64),
                ticket.version() as i64,
                preceding_version as i64,
                i64::from(kanban_domain::LinearPriority::of_legacy(ticket.priority()).value()),
            ],
        )
        .map_err(internal)?
    };
    if changed != 1 {
        return Err(ticket_write_refused(span, ticket.id(), preceding_version));
    }
    sync_issue_state_after_legacy_move(span, ticket)
}

/// Move the waiting Ticket's aggregate version forward by one under
/// its optimistic guard and stamp the row's update time, inside the
/// caller's write span — the shared ticket-write boundary a legacy
/// write that changes no stored column (an edge or a blocker) moves
/// through, so the issue model's update stamp moves with the version
/// the legacy aggregate already moved. The application layer checked
/// the version before applying, so a refusal here means a concurrent
/// writer moved it first, and nothing this span wrote may land.
pub(crate) fn bump_version_and_stamp_update(
    span: &WriteSpan<'_>,
    waiting: &Ticket,
) -> Result<(), ApiError> {
    let expected = waiting.version();
    let changed = span
        .execute(
            "UPDATE tickets
             SET version = ?2, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
             WHERE id = ?1 AND version = ?3",
            params![
                waiting.id().value() as i64,
                expected as i64 + 1,
                expected as i64,
            ],
        )
        .map_err(internal)?;
    if changed != 1 {
        return Err(ticket_write_refused(span, waiting.id(), expected));
    }
    Ok(())
}

/// Seed the Linear issue projection a new Ticket row carries: the
/// initial workflow state with its open history row at the creation
/// stamp, the lifecycle stamps that state's entry rules call for,
/// and the Linear priority the legacy priority maps to. The ticket
/// lands in `initial`'s workflow state — the store's first state for
/// an ordinary creation, the state it was minted into for a minted
/// occurrence — so the seed opens that state's row.
pub(crate) fn seed_issue_projection(
    conn: &rusqlite::Connection,
    ticket_id: TicketId,
    priority: &Priority,
    initial: TicketState,
) -> Result<(), ApiError> {
    let ticket_id = ticket_id.value() as i64;
    let (project_id, created_at): (i64, String) = conn
        .query_row(
            "SELECT project_id, created_at FROM tickets WHERE id = ?1",
            [ticket_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map_err(internal)?;
    let state =
        super::linear_issue::workflow_state_by_legacy(conn, project_id, initial.wire_name())
            .map_err(|error| ApiError::internal(&error.to_string()))?
            .ok_or_else(|| ApiError::internal("the workflow state for a new ticket is missing"))?;
    let mut stamps = kanban_domain::IssueStateTimestamps::default();
    stamps.stamp_entry(state.state_type, &created_at);
    stamps.clear_terminal_on_reopen(state.state_type);
    conn.execute(
        "INSERT INTO issue_state_history (ticket_id, workflow_state_id, started_at, ended_at)
         VALUES (?1, ?2, ?3, NULL)",
        params![ticket_id, state.id, &created_at],
    )
    .map_err(internal)?;
    conn.execute(
        "UPDATE tickets
         SET workflow_state_id = ?2, started_at = ?3, completed_at = ?4, canceled_at = ?5,
             linear_priority = ?6
         WHERE id = ?1",
        params![
            ticket_id,
            state.id,
            stamps.started_at,
            stamps.completed_at,
            stamps.canceled_at,
            i64::from(kanban_domain::LinearPriority::of_legacy(*priority).value()),
        ],
    )
    .map_err(internal)?;
    Ok(())
}

/// Keep the Linear issue projection in step with one legacy state
/// move: the workflow state, its history rows, and the lifecycle
/// stamps move with the Ticket row inside the same write, and the
/// row's `updated_at` moves with the workflow change without an
/// extra version increment. The legacy aggregate keeps owning the
/// version; a save that rewrites the same state touches nothing.
fn sync_issue_state_after_legacy_move(
    span: &WriteSpan<'_>,
    ticket: &Ticket,
) -> Result<(), ApiError> {
    let ticket_id = ticket.id().value() as i64;
    let (project_id, prior_workflow): (i64, Option<i64>) = span
        .query_row(
            "SELECT project_id, workflow_state_id FROM tickets WHERE id = ?1",
            [ticket_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map_err(internal)?;
    let state =
        super::linear_issue::workflow_state_by_legacy(span, project_id, ticket.state().wire_name())
            .map_err(|error| ApiError::internal(&error.to_string()))?
            .ok_or_else(|| {
                ApiError::internal("the workflow state for a legacy state move is missing")
            })?;
    if prior_workflow == Some(state.id) {
        return Ok(());
    }
    let now: String = span
        .query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ', 'now')", [], |row| {
            row.get(0)
        })
        .map_err(internal)?;
    let mut stamps = kanban_domain::IssueStateTimestamps {
        started_at: span
            .query_row(
                "SELECT started_at FROM tickets WHERE id = ?1",
                [ticket_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(internal)?
            .flatten(),
        completed_at: span
            .query_row(
                "SELECT completed_at FROM tickets WHERE id = ?1",
                [ticket_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(internal)?
            .flatten(),
        canceled_at: span
            .query_row(
                "SELECT canceled_at FROM tickets WHERE id = ?1",
                [ticket_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(internal)?
            .flatten(),
    };
    stamps.stamp_entry(state.state_type, &now);
    stamps.clear_terminal_on_reopen(state.state_type);
    span.execute(
        "UPDATE issue_state_history SET ended_at = ?2
         WHERE ticket_id = ?1 AND ended_at IS NULL",
        params![ticket_id, &now],
    )
    .map_err(internal)?;
    span.execute(
        "INSERT INTO issue_state_history (ticket_id, workflow_state_id, started_at, ended_at)
         VALUES (?1, ?2, ?3, NULL)",
        params![ticket_id, state.id, &now],
    )
    .map_err(internal)?;
    span.execute(
        "UPDATE tickets
         SET workflow_state_id = ?2, started_at = ?3, completed_at = ?4, canceled_at = ?5,
             updated_at = ?6
         WHERE id = ?1",
        params![
            ticket_id,
            state.id,
            stamps.started_at,
            stamps.completed_at,
            stamps.canceled_at,
            &now,
        ],
    )
    .map_err(internal)?;
    if matches!(
        state.state_type,
        WorkflowStateType::Completed | WorkflowStateType::Canceled | WorkflowStateType::Duplicate
    ) {
        super::issue_store::close_open_sub_issues_with_parent(span, ticket_id, state.state_type)?;
        let parent_id: Option<i64> = span
            .query_row(
                "SELECT parent_ticket_id FROM tickets WHERE id = ?1",
                [ticket_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(internal)?
            .flatten();
        if let Some(parent_id) = parent_id {
            super::issue_store::auto_close_parent_if_children_done(span, parent_id)?;
        }
    }
    Ok(())
}

/// One decoded `tickets` row before its body is assembled.
pub(crate) struct LoadedTicket {
    id: u64,
    project: u64,
    number: u64,
    kind: String,
    priority: String,
    state: String,
    spec_id: Option<i64>,
    title: Option<String>,
    slice: Option<String>,
    criteria: String,
    actual_behaviour: Option<String>,
    reporter_evidence: Option<String>,
    bug_qualification: Option<String>,
    bug_facts: Option<String>,
    subtype: Option<String>,
    mode: Option<String>,
    completion: String,
    scheduled_for: Option<String>,
    due: Option<String>,
    profile: Option<String>,
    pinned_version: Option<u64>,
    predecessor_id: Option<i64>,
    version: u64,
}

/// Decode one `tickets` row.
pub(crate) fn load_ticket_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<LoadedTicket> {
    Ok(LoadedTicket {
        id: row.get::<_, i64>(0)?.unsigned_abs(),
        project: row.get::<_, i64>(1)?.unsigned_abs(),
        number: row.get::<_, i64>(2)?.unsigned_abs(),
        kind: row.get::<_, String>(3)?,
        priority: row.get::<_, String>(4)?,
        state: row.get::<_, String>(5)?,
        spec_id: row.get::<_, Option<i64>>(6)?,
        title: row.get::<_, Option<String>>(7)?,
        slice: row.get::<_, Option<String>>(8)?,
        criteria: row.get::<_, String>(9)?,
        actual_behaviour: row.get::<_, Option<String>>(10)?,
        reporter_evidence: row.get::<_, Option<String>>(11)?,
        bug_qualification: row.get::<_, Option<String>>(12)?,
        bug_facts: row.get::<_, Option<String>>(13)?,
        subtype: row.get::<_, Option<String>>(14)?,
        mode: row.get::<_, Option<String>>(15)?,
        completion: row.get::<_, String>(16)?,
        scheduled_for: row.get::<_, Option<String>>(17)?,
        due: row.get::<_, Option<String>>(18)?,
        profile: row.get::<_, Option<String>>(19)?,
        pinned_version: row
            .get::<_, Option<i64>>(20)?
            .map(|version| version.unsigned_abs()),
        predecessor_id: match row.get_ref(21)?.data_type() {
            rusqlite::types::Type::Null => None,
            _ => Some(row.get::<_, i64>(21)?),
        },
        version: row.get::<_, i64>(22)?.unsigned_abs(),
    })
}

impl LoadedTicket {
    /// Assemble the aggregate. Every stored value passed validation on
    /// the way in, so a failure here is corruption the caller must
    /// hear about, not silently accept. A Bug row the 0020 schema
    /// wrote names no capture facts; it rehydrates with empty ones
    /// until an edit records them.
    pub(crate) fn rehydrate(&self) -> Result<Ticket, rusqlite::Error> {
        let body = match self.kind.as_str() {
            "implementation" => TicketBody::Implementation(ImplementationTicket::restore(
                SpecId::new(self.spec_id.ok_or_else(corrupt)?.unsigned_abs()),
                self.slice.clone().ok_or_else(corrupt)?,
                decode_criteria(&self.criteria)?,
            )),
            "bug" => TicketBody::Bug(Box::new(BugTicket::restore(
                self.title.clone().ok_or_else(corrupt)?,
                self.spec_id.map(|spec| SpecId::new(spec.unsigned_abs())),
                self.actual_behaviour.clone().unwrap_or_default(),
                self.reporter_evidence.clone().unwrap_or_default(),
                self.bug_qualification
                    .as_deref()
                    .map(decode_qualification)
                    .transpose()?,
                decode_facts(self.bug_facts.as_deref().unwrap_or("{}"))?,
            ))),
            "task" => {
                let subtype = self
                    .subtype
                    .as_deref()
                    .and_then(TaskSubtype::parse)
                    .ok_or_else(corrupt)?;
                let mode = self
                    .mode
                    .as_deref()
                    .and_then(TaskMode::parse)
                    .ok_or_else(corrupt)?;
                let timing = TaskTiming::new(self.scheduled_for.clone(), self.due.clone())
                    .map_err(|_| corrupt())?;
                TicketBody::Task(TaskTicket::restore(
                    self.title.clone().ok_or_else(corrupt)?,
                    self.spec_id.map(|spec| SpecId::new(spec.unsigned_abs())),
                    subtype,
                    mode,
                    decode_completion(&self.completion)?,
                    timing,
                ))
            }
            _ => return Err(corrupt()),
        };
        Ok(Ticket::restore(
            TicketId::new(self.id),
            ProjectId::new(self.project),
            TicketNumber::new(self.number).map_err(|_| corrupt())?,
            Priority::parse(&self.priority).ok_or_else(corrupt)?,
            TicketState::parse(&self.state).ok_or_else(corrupt)?,
            body,
            self.predecessor_id
                .map(|id| TicketId::new(id.unsigned_abs())),
            self.profile
                .as_deref()
                .map(kanban_domain::ProfileName::new)
                .transpose()
                .map_err(|_| corrupt())?,
            self.pinned_version,
            self.version,
        ))
    }
}

/// The stored form of one Ticket's columns, ready to insert.
struct StoredTicket<'a> {
    kind: &'a str,
    priority: &'a str,
    spec_id: Option<i64>,
    title: Option<&'a str>,
    slice: Option<&'a str>,
    criteria: String,
    actual_behaviour: Option<&'a str>,
    reporter_evidence: Option<&'a str>,
    bug_qualification: Option<String>,
    bug_facts: Option<String>,
    subtype: Option<&'a str>,
    mode: Option<&'a str>,
    completion: String,
    scheduled_for: Option<&'a str>,
    due: Option<&'a str>,
}

impl<'a> StoredTicket<'a> {
    /// Flatten one validated body into its stored columns.
    fn of(priority: Priority, body: &'a TicketBody) -> Self {
        match body {
            TicketBody::Implementation(implementation) => Self {
                kind: "implementation",
                priority: priority.wire_name(),
                spec_id: Some(implementation.spec().value() as i64),
                title: None,
                slice: Some(implementation.slice()),
                criteria: encode_criteria(implementation.criteria()),
                actual_behaviour: None,
                reporter_evidence: None,
                bug_qualification: None,
                bug_facts: None,
                subtype: None,
                mode: None,
                completion: "[]".to_owned(),
                scheduled_for: None,
                due: None,
            },
            TicketBody::Bug(bug) => Self {
                kind: "bug",
                priority: priority.wire_name(),
                spec_id: bug.spec().map(|spec| spec.value() as i64),
                title: Some(bug.title()),
                slice: None,
                criteria: "[]".to_owned(),
                actual_behaviour: Some(bug.actual_behaviour()),
                reporter_evidence: Some(bug.reporter_evidence()),
                bug_qualification: bug.qualification().map(encode_qualification),
                bug_facts: Some(encode_facts(bug.facts())),
                subtype: None,
                mode: None,
                completion: "[]".to_owned(),
                scheduled_for: None,
                due: None,
            },
            TicketBody::Task(task) => Self {
                kind: "task",
                priority: priority.wire_name(),
                spec_id: task.spec().map(|spec| spec.value() as i64),
                title: Some(task.title()),
                slice: None,
                criteria: "[]".to_owned(),
                actual_behaviour: None,
                reporter_evidence: None,
                bug_qualification: None,
                bug_facts: None,
                subtype: Some(task.subtype().wire_name()),
                mode: Some(task.mode().wire_name()),
                completion: encode_completion(task.completion()),
                scheduled_for: task.timing().scheduled_for(),
                due: task.timing().due(),
            },
        }
    }
}

/// One criterion's stored form: the outcome and the stories it claims
/// as ordinal pairs, so rehydration needs no Project code.
#[derive(Serialize, Deserialize)]
struct StoredCriterion {
    outcome: String,
    stories: Vec<StoredStory>,
}

/// One story link's stored form: the Spec's minted number and the
/// story's ordinal.
#[derive(Serialize, Deserialize)]
struct StoredStory {
    spec: u64,
    story: u64,
}

/// Encode the criteria the domain validated.
fn encode_criteria(criteria: &[AcceptanceCriterion]) -> String {
    let stored: Vec<StoredCriterion> = criteria
        .iter()
        .map(|criterion| StoredCriterion {
            outcome: criterion.outcome().to_owned(),
            stories: criterion
                .stories()
                .iter()
                .map(|story| StoredStory {
                    spec: story.spec().value(),
                    story: story.story(),
                })
                .collect(),
        })
        .collect();
    serde_json::to_string(&stored).expect("the criteria serialise")
}

/// Decode stored criteria back into the domain's rule-valid form.
fn decode_criteria(stored: &str) -> Result<Vec<AcceptanceCriterion>, rusqlite::Error> {
    let rows: Vec<StoredCriterion> = serde_json::from_str(stored).map_err(|_| corrupt())?;
    let mut criteria = Vec::with_capacity(rows.len());
    for row in rows {
        criteria.push(
            AcceptanceCriterion::new(row.outcome, decode_stories(row.stories)?)
                .map_err(|_| corrupt())?,
        );
    }
    Ok(criteria)
}

/// Decode one stored story-link list into the domain's story refs.
fn decode_stories(stored: Vec<StoredStory>) -> Result<Vec<UserStoryRef>, rusqlite::Error> {
    let mut stories = Vec::with_capacity(stored.len());
    for story in stored {
        let spec = SpecNumber::new(story.spec).map_err(|_| corrupt())?;
        stories.push(UserStoryRef::new(spec, story.story).map_err(|_| corrupt())?);
    }
    Ok(stories)
}

/// One qualification's stored form: the ten facts as plain data, so
/// rehydration needs no Project code.
#[derive(Serialize, Deserialize)]
struct StoredQualification {
    expected_behaviour: String,
    reproduction: String,
    environment: String,
    severity: String,
    frequency: String,
    affected_scope: String,
    risk: String,
    criteria: Vec<StoredCriterion>,
    verification_steps: Vec<StoredStep>,
}

/// One Verification Step's stored form.
#[derive(Serialize, Deserialize)]
struct StoredStep {
    command: String,
}

/// Encode the qualification the domain validated.
fn encode_qualification(qualification: &BugQualification) -> String {
    let stored = StoredQualification {
        expected_behaviour: qualification.expected_behaviour().to_owned(),
        reproduction: qualification.reproduction().to_owned(),
        environment: qualification.environment().to_owned(),
        severity: qualification.severity().wire_name().to_owned(),
        frequency: qualification.frequency().to_owned(),
        affected_scope: qualification.affected_scope().to_owned(),
        risk: qualification.risk().to_owned(),
        criteria: qualification
            .criteria()
            .iter()
            .map(|criterion| StoredCriterion {
                outcome: criterion.outcome().to_owned(),
                stories: criterion
                    .stories()
                    .iter()
                    .map(|story| StoredStory {
                        spec: story.spec().value(),
                        story: story.story(),
                    })
                    .collect(),
            })
            .collect(),
        verification_steps: qualification
            .verification_steps()
            .iter()
            .map(|step| StoredStep {
                command: step.command().to_owned(),
            })
            .collect(),
    };
    serde_json::to_string(&stored).expect("the qualification serialises")
}

/// Decode a stored qualification back into the domain's rule-valid
/// form.
fn decode_qualification(stored: &str) -> Result<BugQualification, rusqlite::Error> {
    let row: StoredQualification = serde_json::from_str(stored).map_err(|_| corrupt())?;
    let mut criteria = Vec::with_capacity(row.criteria.len());
    for criterion in row.criteria {
        criteria.push(
            AcceptanceCriterion::new(criterion.outcome, decode_stories(criterion.stories)?)
                .map_err(|_| corrupt())?,
        );
    }
    let mut steps = Vec::with_capacity(row.verification_steps.len());
    for step in row.verification_steps {
        steps.push(VerificationStep::new(step.command).map_err(|_| corrupt())?);
    }
    BugQualification::new(
        row.expected_behaviour,
        row.reproduction,
        row.environment,
        Severity::parse(&row.severity).ok_or_else(corrupt)?,
        row.frequency,
        row.affected_scope,
        row.risk,
        criteria,
        steps,
    )
    .map_err(|_| corrupt())
}

/// One Bug facts blob's stored form: the vendor-neutral collections,
/// evidence items by identity. Every field defaults empty so an
/// absent blob — a Bug row the 0020 schema wrote — decodes to the
/// empty facts it means.
#[derive(Serialize, Deserialize)]
struct StoredFacts {
    #[serde(default)]
    external_references: Vec<StoredReference>,
    #[serde(default)]
    occurrence_snapshots: Vec<StoredSnapshot>,
    #[serde(default)]
    evidence_items: Vec<u64>,
}

/// One External Reference's stored form.
#[derive(Serialize, Deserialize)]
struct StoredReference {
    uri: String,
    #[serde(default)]
    label: Option<String>,
}

/// One Occurrence Snapshot's stored form.
#[derive(Serialize, Deserialize)]
struct StoredSnapshot {
    observed_at: String,
    observation: String,
}

/// Encode the facts the domain validated.
fn encode_facts(facts: &BugFacts) -> String {
    let stored = StoredFacts {
        external_references: facts
            .external_references()
            .iter()
            .map(|reference| StoredReference {
                uri: reference.uri().to_owned(),
                label: reference.label().map(str::to_owned),
            })
            .collect(),
        occurrence_snapshots: facts
            .occurrence_snapshots()
            .iter()
            .map(|snapshot| StoredSnapshot {
                observed_at: snapshot.observed_at().to_owned(),
                observation: snapshot.observation().to_owned(),
            })
            .collect(),
        evidence_items: facts
            .evidence_items()
            .iter()
            .map(|item| item.value())
            .collect(),
    };
    serde_json::to_string(&stored).expect("the Bug facts serialise")
}

/// Decode a stored facts blob back into the domain's rule-valid form.
fn decode_facts(stored: &str) -> Result<BugFacts, rusqlite::Error> {
    let row: StoredFacts = serde_json::from_str(stored).map_err(|_| corrupt())?;
    let references = row
        .external_references
        .into_iter()
        .map(|reference| ExternalReference::new(reference.uri, reference.label))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| corrupt())?;
    let snapshots = row
        .occurrence_snapshots
        .into_iter()
        .map(|snapshot| OccurrenceSnapshot::new(snapshot.observed_at, snapshot.observation))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| corrupt())?;
    let items = row
        .evidence_items
        .into_iter()
        .map(EvidenceId::new)
        .collect();
    BugFacts::new(references, snapshots, items).map_err(|_| corrupt())
}

/// Encode the completion criteria the domain validated: outcomes
/// alone, in their bounded order.
fn encode_completion(completion: &[CompletionCriterion]) -> String {
    let stored: Vec<&str> = completion
        .iter()
        .map(|criterion| criterion.outcome())
        .collect();
    serde_json::to_string(&stored).expect("the completion outcomes serialise")
}

/// Decode stored completion criteria back into the domain's
/// rule-valid form.
fn decode_completion(stored: &str) -> Result<Vec<CompletionCriterion>, rusqlite::Error> {
    let outcomes: Vec<String> = serde_json::from_str(stored).map_err(|_| corrupt())?;
    outcomes
        .into_iter()
        .map(|outcome| CompletionCriterion::new(outcome).map_err(|_| corrupt()))
        .collect()
}

/// Why a guarded Project write was refused, read from the row's
/// current state.
fn project_write_refused(
    conn: &rusqlite::Connection,
    id: ProjectId,
    attempted_from: u64,
) -> ApiError {
    match conn.query_row(
        "SELECT version FROM projects WHERE id = ?1",
        params![id.value() as i64],
        |row| row.get::<_, i64>(0),
    ) {
        Ok(current) => ApiError::stale_version(attempted_from, current.unsigned_abs()),
        Err(rusqlite::Error::QueryReturnedNoRows) => ApiError::not_found(&format!("project {id}")),
        Err(error) => internal(error),
    }
}

/// Why a guarded Ticket write was refused, read from the row's
/// current state.
fn ticket_write_refused(
    conn: &rusqlite::Connection,
    id: TicketId,
    attempted_from: u64,
) -> ApiError {
    match conn.query_row(
        "SELECT version FROM tickets WHERE id = ?1",
        params![id.value() as i64],
        |row| row.get::<_, i64>(0),
    ) {
        Ok(current) => ApiError::stale_version(attempted_from, current.unsigned_abs()),
        Err(rusqlite::Error::QueryReturnedNoRows) => ApiError::not_found(&format!("ticket {id}")),
        Err(error) => internal(error),
    }
}

/// Report a SQLite failure the caller cannot act on.
fn internal(error: rusqlite::Error) -> ApiError {
    ApiError::internal(&error.to_string())
}

/// A stored Ticket row failed domain validation.
#[derive(Debug)]
struct CorruptRow;

impl std::fmt::Display for CorruptRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "a stored Ticket row failed validation")
    }
}

impl std::error::Error for CorruptRow {}

/// The SQLite failure a corrupt row reports.
fn corrupt() -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(CorruptRow))
}

/// Insert the application's envelope, unchanged, on the same
/// transaction as the row it records.
fn append_timeline(
    conn: &rusqlite::Connection,
    envelope: &TimelineEnvelope,
) -> Result<(), ApiError> {
    insert_event(conn, envelope).map_err(|error| ApiError::internal(&error.to_string()))
}

#[cfg(test)]
mod tests {
    use kanban_app::{ProfileStore, ProjectStore, SpecStore, TicketStore, TimelineEnvelope};
    use kanban_domain::{
        NumberKind, Priority, Project, ProjectCounters, ProjectId, ProjectRegistration,
        ProjectState, SpecContent, SpecId, SpecNumber, TicketBody, TicketId, TicketNumber,
    };
    use kanban_dto::{
        ErrorCode, TimelineEntityKind, TimelineEntityRef, TimelineEventKind, TimelineScope,
    };
    use serde_json::json;

    use super::SqliteTicketStore;
    use crate::db::Database;
    use crate::migrations::AllowAllMigrations;
    use crate::projects::SqliteProjectStore;
    use crate::spec::SqliteSpecStore;
    use crate::test_support::scratch_database;
    use crate::timeline::TimelineFilter;

    fn story(spec: u64, ordinal: u64) -> kanban_domain::UserStoryRef {
        kanban_domain::UserStoryRef::new(
            SpecNumber::new(spec).expect("the fixture number is positive"),
            ordinal,
        )
        .expect("the fixture ordinal is positive")
    }

    /// An Implementation body delivering the seeded Spec's behaviour.
    fn implementation(spec: SpecId) -> TicketBody {
        TicketBody::implementation(
            Some(spec),
            SpecNumber::new(1).expect("the fixture number is positive"),
            "Spec authoring creates content versions end to end",
            vec![
                kanban_domain::AcceptanceCriterion::new(
                    "Specs mint unique numbers.",
                    vec![story(1, 1)],
                )
                .expect("the fixture criterion links"),
            ],
        )
        .expect("the fixture body validates")
    }

    /// A quick-captured Bug body, standing alone.
    fn bug_body() -> Result<TicketBody, kanban_domain::TicketError> {
        TicketBody::bug(
            "Landing drops the integration branch",
            None,
            "The integration branch is dropped after a review lands.",
            "The landing log names the drop immediately after the merge.",
        )
    }

    /// One complete qualification for the fixture Bug.
    fn qualification() -> kanban_domain::BugQualification {
        kanban_domain::BugQualification::new(
            "The integration branch survives every landing.",
            "Re land a reviewed change; the branch list still names it.",
            "macOS 26, Kanban 0.1.0.",
            kanban_domain::Severity::Critical,
            "Every landing so far.",
            "All landing reviews.",
            "Duplicate landings and lost review state.",
            vec![
                kanban_domain::AcceptanceCriterion::new(
                    "The integration branch survives a landing.",
                    vec![story(1, 1)],
                )
                .expect("the fixture criterion links"),
            ],
            vec![
                kanban_domain::VerificationStep::new("cargo test -p kanban-storage tickets")
                    .expect("the fixture step carries its command"),
            ],
        )
        .expect("the fixture qualification is complete")
    }

    fn store() -> (kanban_scratch::TempDir, Database, SqliteTicketStore) {
        let (dir, mut database) = scratch_database();
        database
            .migrate(&AllowAllMigrations)
            .expect("the migrations apply");
        let store = SqliteTicketStore::new(&database);
        (dir, database, store)
    }

    /// A bounded Task body with the fields a test varies.
    fn task_body(spec: Option<SpecId>) -> TicketBody {
        TicketBody::task(
            "Archive the old register",
            spec,
            Some(kanban_domain::TaskSubtype::Migration),
            Some(kanban_domain::TaskMode::Agent),
            vec![
                kanban_domain::CompletionCriterion::new("The register moves.")
                    .expect("the fixture outcome binds"),
            ],
            kanban_domain::TaskTiming::new(
                Some("2026-10-01T02:00:00+02:00".to_owned()),
                Some("2026-09-30T17:00:00Z".to_owned()),
            )
            .expect("the fixture timing validates"),
        )
        .expect("the fixture body validates")
    }

    fn registration() -> ProjectRegistration {
        ProjectRegistration::new(
            "CORE",
            "Control plane",
            "/repositories/kanban",
            "/workspaces/kanban.seed",
            "main",
            "kanban.seed",
            Some("kanban-main"),
            None,
        )
        .expect("the fixture registration validates")
    }

    /// Seed the Project and Spec rows the tickets write against.
    fn seeded_project_and_spec(database: &Database) -> (Project, SpecId) {
        let projects = SqliteProjectStore::new(database);
        let created = projects
            .create(&registration(), &|id| {
                TimelineEnvelope::project(
                    id.value(),
                    TimelineEventKind::Transition,
                    Some(TimelineEntityRef {
                        kind: TimelineEntityKind::Project,
                        id: id.value().to_string(),
                    }),
                    json!({ "action": "registered", "id": id.value() }),
                )
            })
            .expect("the fixture Project lands");
        let mut project = Project::restore(
            created.id(),
            created.registration().clone(),
            ProjectState::Active,
            ProjectCounters::restore(0, 0, 0),
            1,
        );
        let specs = SqliteSpecStore::new(database);
        let number = SpecNumber::new(project.mint(NumberKind::Spec).expect("active mints"))
            .expect("a minted number is positive");
        let spec = specs
            .create(&project, number, &spec_content(), &|id| {
                TimelineEnvelope::project(
                    1,
                    TimelineEventKind::Transition,
                    Some(TimelineEntityRef {
                        kind: TimelineEntityKind::Spec,
                        id: id.value().to_string(),
                    }),
                    json!({ "action": "created", "id": id.value(), "number": number.value() }),
                )
            })
            .expect("the fixture Spec lands");
        project = projects
            .find(project.id())
            .expect("the reload serves")
            .expect("the Project exists");
        (project, spec.id())
    }

    fn spec_content() -> SpecContent {
        SpecContent::new(
            "Registration",
            "Versioned Plan graphs of Specs",
            "Planning must survive change.",
            "Immutable approved versions.",
            "- CORE-S1-US1: As an operator, I want unique numbers.",
            "Supersession is explicit.",
            "Domain tests prove immutability.",
            "The Ticket graph proposal.",
            "None",
        )
        .expect("the fixture content validates")
    }

    /// The envelope the application layer builds for one Ticket
    /// transition, on the seeded Project's timeline.
    fn transition(ticket: TicketId, action: &str, facts: serde_json::Value) -> TimelineEnvelope {
        let mut detail = facts;
        let object = detail.as_object_mut().expect("the facts are an object");
        object.insert("action".to_owned(), serde_json::Value::from(action));
        object.insert("id".to_owned(), serde_json::Value::from(ticket.value()));
        TimelineEnvelope::project(
            1,
            TimelineEventKind::Transition,
            Some(TimelineEntityRef {
                kind: TimelineEntityKind::Ticket,
                id: ticket.value().to_string(),
            }),
            detail,
        )
    }

    /// Create one Ticket through the port, minting its number on the
    /// stored Project aggregate, and return the stored Ticket.
    fn created(
        store: &SqliteTicketStore,
        database: &Database,
        priority: Priority,
        body: &TicketBody,
    ) -> kanban_domain::Ticket {
        let mut project = SqliteProjectStore::new(database)
            .find(ProjectId::new(1))
            .expect("the reload serves")
            .expect("the Project exists");
        let number = TicketNumber::new(project.mint(NumberKind::Ticket).expect("active mints"))
            .expect("a minted number is positive");
        store
            .create(&project, number, priority, body, &|id| {
                transition(
                    id,
                    "created",
                    json!({ "project_id": 1, "number": number.value(), "kind": "bug" }),
                )
            })
            .expect("the Ticket lands")
    }

    /// Every ticket-scoped timeline row's detail, in landing order.
    fn ticket_timeline(database: &Database) -> Vec<serde_json::Value> {
        let conn = database.connection();
        let mut statement = conn
            .prepare(
                "SELECT detail FROM timeline_events
                 WHERE scope = 'project' AND entity_kind = 'ticket' ORDER BY id",
            )
            .expect("the timeline is readable");
        statement
            .query_map([], |row| {
                let detail: String = row.get(0)?;
                Ok(serde_json::from_str(&detail).expect("stored detail is JSON"))
            })
            .expect("the query runs")
            .collect::<Result<Vec<_>, _>>()
            .expect("the rows decode")
    }

    #[test]
    fn creating_lands_the_row_the_counter_and_the_timeline_append() {
        let (_dir, database, store) = store();
        let (_project, _spec) = seeded_project_and_spec(&database);

        let ticket = created(
            &store,
            &database,
            Priority::Urgent,
            &bug_body().expect("the fixture body validates"),
        );

        assert_eq!(ticket.id().value(), 1);
        assert_eq!(ticket.state(), kanban_domain::TicketState::Draft);
        let stored: (i64, i64, i64) = database
            .connection()
            .query_row(
                "SELECT (SELECT ticket_counter FROM projects WHERE id = 1),
                        (SELECT version FROM projects WHERE id = 1),
                        (SELECT COUNT(*) FROM tickets WHERE project_id = 1)",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .expect("the rows are readable");
        assert_eq!(
            stored,
            (1, 3, 1),
            "the minted number, the Project's version move, and the Ticket row land together"
        );
        assert_eq!(
            ticket_timeline(&database),
            vec![json!({
                "action": "created",
                "id": 1,
                "project_id": 1,
                "number": 1,
                "kind": "bug",
            })],
            "the envelope reaches the Project's own timeline unchanged"
        );
    }

    #[test]
    fn the_created_implementation_round_trips_with_its_criteria() {
        let (_dir, database, store) = store();
        let (_project, spec) = seeded_project_and_spec(&database);

        let ticket = created(&store, &database, Priority::High, &implementation(spec));

        let found = store
            .find(ticket.id())
            .expect("the find serves")
            .expect("the Ticket exists");

        assert_eq!(found, ticket);
        assert_eq!(found.kind(), kanban_domain::TicketKind::Implementation);
        assert_eq!(found.spec(), Some(spec));
        assert_eq!(
            found.slice(),
            Some("Spec authoring creates content versions end to end")
        );
        assert_eq!(found.criteria().len(), 1);
        assert_eq!(found.criteria()[0].stories(), [story(1, 1)].as_slice());
        assert_eq!(found.version(), 1);
    }

    #[test]
    fn a_moved_implementation_lands_its_spec_and_replaced_criteria_together() {
        let (_dir, database, store) = store();
        let (mut project, spec) = seeded_project_and_spec(&database);

        // A second Spec of the same Project to move to.
        let specs = SqliteSpecStore::new(&database);
        let number = SpecNumber::new(project.mint(NumberKind::Spec).expect("active mints"))
            .expect("a minted number is positive");
        let destination = specs
            .create(&project, number, &spec_content(), &|id| {
                TimelineEnvelope::project(
                    1,
                    TimelineEventKind::Transition,
                    Some(TimelineEntityRef {
                        kind: TimelineEntityKind::Spec,
                        id: id.value().to_string(),
                    }),
                    json!({ "action": "created", "id": id.value(), "number": number.value() }),
                )
            })
            .expect("the destination Spec lands");

        let mut ticket = created(&store, &database, Priority::High, &implementation(spec));
        let replacement = vec![
            kanban_domain::AcceptanceCriterion::new(
                "Tickets claim the Spec they move to.",
                vec![story(2, 1)],
            )
            .expect("the fixture criterion links"),
        ];
        ticket
            .move_to_spec(destination.id(), number, Some(replacement.clone()))
            .expect("the move replaces the criteria");
        store
            .save(
                &ticket,
                transition(
                    ticket.id(),
                    "spec_moved",
                    json!({
                        "spec_id": destination.id().value(),
                        "criteria": 1,
                        "version": ticket.version(),
                    }),
                ),
            )
            .expect("the move saves");

        let found = store
            .find(ticket.id())
            .expect("the find serves")
            .expect("the Ticket exists");
        assert_eq!(found.spec(), Some(destination.id()));
        assert_eq!(found.criteria(), replacement.as_slice());
        assert_eq!(found.version(), 2);

        // One write moved both columns: the row holds the destination
        // and the replaced claims side by side, never one without the
        // other.
        let stored: (i64, String) = database
            .connection()
            .query_row(
                "SELECT spec_id, criteria FROM tickets WHERE id = ?1",
                rusqlite::params![ticket.id().value() as i64],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("the row is readable");
        assert_eq!(stored.0, destination.id().value() as i64);
        assert!(
            stored.1.contains("Tickets claim the Spec they move to."),
            "the replaced criteria persist beside the moved spec_id"
        );
    }

    #[test]
    fn bug_and_task_bodies_round_trip_with_their_attachments() {
        let (_dir, database, store) = store();
        let (_project, spec) = seeded_project_and_spec(&database);

        let bug = created(
            &store,
            &database,
            Priority::Low,
            &bug_body().expect("the fixture body validates"),
        );
        let task = created(&store, &database, Priority::Normal, &task_body(Some(spec)));

        let found_bug = store
            .find(bug.id())
            .expect("the find serves")
            .expect("the Ticket exists");
        assert_eq!(
            found_bug.title(),
            Some("Landing drops the integration branch")
        );
        assert_eq!(found_bug.spec(), None, "a Bug may stand alone");
        assert_eq!(found_bug.subtype(), None, "a Bug carries no Task fields");

        let found_task = store
            .find(task.id())
            .expect("the find serves")
            .expect("the Ticket exists");
        assert_eq!(found_task.title(), Some("Archive the old register"));
        assert_eq!(
            found_task.spec(),
            Some(spec),
            "a Task may attach to one Spec"
        );
    }

    #[test]
    fn a_bugs_qualification_and_facts_round_trip_through_the_row() {
        let (_dir, database, store) = store();
        let (_project, _spec) = seeded_project_and_spec(&database);
        let created = created(
            &store,
            &database,
            Priority::Urgent,
            &bug_body().expect("the fixture body validates"),
        );

        // One command, one version bump, one save: the pattern the
        // application layer drives.
        let mut bug = created;
        bug.qualify(qualification()).expect("the Bug qualifies");
        store
            .save(
                &bug,
                transition(
                    bug.id(),
                    "qualified",
                    json!({ "severity": "critical", "version": bug.version() }),
                ),
            )
            .expect("the qualification saves");
        bug.record_bug_facts(
            kanban_domain::BugFacts::new(
                vec![
                    kanban_domain::ExternalReference::new(
                        "https://example.invalid/issues/12",
                        Some("The report".to_owned()),
                    )
                    .expect("the reference is a URI"),
                ],
                vec![
                    kanban_domain::OccurrenceSnapshot::new(
                        "2026-09-05T07:41:00Z",
                        "The log shows the drop.",
                    )
                    .expect("the snapshot carries its moment"),
                ],
                vec![kanban_domain::EvidenceId::new(2)],
            )
            .expect("the collections assemble"),
        )
        .expect("the Bug carries its facts");
        store
            .save(
                &bug,
                transition(
                    bug.id(),
                    "facts_recorded",
                    json!({ "version": bug.version() }),
                ),
            )
            .expect("the facts save");

        let found = store
            .find(bug.id())
            .expect("the find serves")
            .expect("the Ticket exists");
        let body = found.bug().expect("the Bug body rehydrates");
        assert_eq!(found.version(), 3);
        assert!(body.is_qualified());
        assert_eq!(body.severity(), Some(kanban_domain::Severity::Critical));
        let record = body.qualification().expect("the qualification stands");
        assert_eq!(
            record.expected_behaviour(),
            "The integration branch survives every landing."
        );
        assert_eq!(record.criteria()[0].stories(), [story(1, 1)].as_slice());
        assert_eq!(
            record.verification_steps()[0].command(),
            "cargo test -p kanban-storage tickets"
        );
        assert_eq!(
            body.facts().external_references()[0].uri(),
            "https://example.invalid/issues/12"
        );
        assert_eq!(
            body.facts().occurrence_snapshots()[0].observed_at(),
            "2026-09-05T07:41:00Z"
        );
        assert_eq!(
            body.facts().evidence_items(),
            [kanban_domain::EvidenceId::new(2)].as_slice()
        );
        assert_eq!(
            found.state(),
            kanban_domain::TicketState::Draft,
            "qualification and facts never move the state"
        );
    }

    #[test]
    fn a_stale_save_is_refused_without_a_row_move_or_a_timeline_append() {
        let (_dir, database, store) = store();
        let (_project, _spec) = seeded_project_and_spec(&database);
        let created = created(
            &store,
            &database,
            Priority::Normal,
            &bug_body().expect("the fixture body validates"),
        );
        let mut bug = created;
        bug.qualify(qualification()).expect("the fixture qualifies");
        store
            .save(
                &bug,
                transition(bug.id(), "qualified", json!({ "severity": "critical" })),
            )
            .expect("the first save lands");
        let timeline_before = ticket_timeline(&database).len();

        // The stored row has moved to version 2 while the saved
        // aggregate claims to save from version 1 again.
        let stale = bug;
        let error = store
            .save(
                &stale,
                transition(stale.id(), "qualified", json!({ "severity": "critical" })),
            )
            .expect_err("the stale save is refused");

        assert_eq!(error.code, ErrorCode::StaleVersion);
        let row: (i64, bool) = database
            .connection()
            .query_row(
                "SELECT version, bug_qualification IS NOT NULL FROM tickets WHERE id = ?1",
                rusqlite::params![stale.id().value() as i64],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("the row is readable");
        assert_eq!(
            row,
            (2, true),
            "the refused save must not move the row past the first save"
        );
        assert_eq!(
            ticket_timeline(&database).len(),
            timeline_before,
            "a stale save must not append a timeline row"
        );
    }

    #[test]
    fn a_row_the_0020_schema_wrote_rehydrates_with_empty_capture_facts() {
        let (_dir, mut database) = scratch_database();
        crate::migrations::apply_through(&database.connection(), 20)
            .expect("the 0020 schema applies");
        seeded_project_and_spec(&database);
        // The 0020 shape: a Bug named no capture columns, because they
        // did not exist yet.
        database
            .connection()
            .execute(
                "INSERT INTO tickets
                     (project_id, number, kind, priority, state, title, slice, criteria,
                      version)
                 VALUES (1, 7, 'bug', 'normal', 'draft', 'Legacy Bug', NULL, '[]', 1)",
                [],
            )
            .expect("the legacy row stands");

        let report = database
            .migrate(&AllowAllMigrations)
            .expect("the upgrade applies");
        assert_eq!(
            report.applied,
            (21..=crate::migrations::LATEST_SCHEMA_VERSION).collect::<Vec<_>>()
        );

        let store = SqliteTicketStore::new(&database);
        let found = store
            .find(kanban_domain::TicketId::new(1))
            .expect("the find serves")
            .expect("the legacy row rehydrates");
        let body = found.bug().expect("the legacy Bug body rehydrates");
        assert_eq!(body.title(), "Legacy Bug");
        assert_eq!(
            body.actual_behaviour(),
            "",
            "a 0020 Bug names no capture facts; it rehydrates empty until edited"
        );
        assert_eq!(body.reporter_evidence(), "");
        assert!(!body.is_qualified());
    }

    #[test]
    fn the_created_task_round_trips_with_its_bounded_fields() {
        let (_dir, database, store) = store();
        let (_project, spec) = seeded_project_and_spec(&database);

        let task = created(&store, &database, Priority::High, &task_body(Some(spec)));

        let found = store
            .find(task.id())
            .expect("the find serves")
            .expect("the Ticket exists");

        assert_eq!(found, task);
        assert_eq!(found.subtype(), Some(kanban_domain::TaskSubtype::Migration));
        assert_eq!(found.task_mode(), Some(kanban_domain::TaskMode::Agent));
        assert_eq!(
            found.completion()[0].outcome(),
            "The register moves.",
            "the completion criteria persist in their bounded order"
        );
        assert!(
            found.criteria().is_empty(),
            "a stored Task claims no story-linked criteria (DR-TK-07)"
        );
        // The offset instant stored as its normalised UTC shape.
        assert_eq!(found.scheduled_for(), Some("2026-10-01T00:00:00.000Z"));
        assert_eq!(found.due(), Some("2026-09-30T17:00:00.000Z"));

        let listed = store.list(ProjectId::new(1)).expect("the list serves");
        assert_eq!(listed[0].scheduled_for(), Some("2026-10-01T00:00:00.000Z"));
    }

    #[test]
    fn creating_two_tickets_mints_unique_numbers() {
        let (_dir, database, store) = store();
        let (_project, spec) = seeded_project_and_spec(&database);

        let first = created(&store, &database, Priority::Normal, &implementation(spec));
        // The helper reloads the Project row each create guards on,
        // so the second mint follows the first.
        let second = created(&store, &database, Priority::Normal, &task_body(None));

        assert_ne!(first.id(), second.id());
        assert_eq!(
            (first.number().value(), second.number().value()),
            (1, 2),
            "minted numbers never collide"
        );
    }

    #[test]
    fn a_stale_create_is_refused_without_a_row_or_a_timeline_append() {
        let (_dir, database, store) = store();
        let (project, spec) = seeded_project_and_spec(&database);
        // A second Ticket moves the Project row past the aggregate the
        // stale create guards on.
        let _ = created(
            &store,
            &database,
            Priority::Normal,
            &bug_body().expect("the fixture body validates"),
        );
        let timeline_before = ticket_timeline(&database).len();

        let mut stale = project.clone();
        let number = TicketNumber::new(stale.mint(NumberKind::Ticket).expect("active mints"))
            .expect("a minted number is positive");
        let error = store
            .create(
                &stale,
                number,
                Priority::Normal,
                &implementation(spec),
                &|id| transition(id, "created", json!({})),
            )
            .expect_err("the stale create is refused");

        assert_eq!(error.code, ErrorCode::StaleVersion);
        let rows: i64 = database
            .connection()
            .query_row("SELECT COUNT(*) FROM tickets", [], |row| row.get(0))
            .expect("the rows are readable");
        assert_eq!(rows, 1, "a stale create must not land a row");
        assert_eq!(
            ticket_timeline(&database).len(),
            timeline_before,
            "a stale create must not append a timeline row"
        );
    }

    #[test]
    fn listing_covers_every_ticket_of_one_project_in_id_order() {
        let (_dir, database, store) = store();
        let (_project, spec) = seeded_project_and_spec(&database);
        created(&store, &database, Priority::Normal, &implementation(spec));
        created(
            &store,
            &database,
            Priority::Normal,
            &bug_body().expect("the fixture body validates"),
        );

        let listed = store.list(ProjectId::new(1)).expect("the list serves");

        let numbers: Vec<_> = listed
            .iter()
            .map(|ticket| ticket.number().value())
            .collect();
        assert_eq!(numbers, vec![1, 2]);
        assert!(
            store
                .list(ProjectId::new(9))
                .expect("the list serves")
                .is_empty(),
            "another Project's Tickets stay out"
        );
    }

    #[test]
    fn saving_lands_a_pin_with_its_timeline_append() {
        let (_dir, database, store) = store();
        let (_project, _spec) = seeded_project_and_spec(&database);
        let created = created(
            &store,
            &database,
            Priority::Normal,
            &bug_body().expect("the fixture body validates"),
        );

        let mut pinned = created.clone();
        pinned.pin_to(3).expect("the approval pins its Tickets");
        store
            .save(
                &pinned,
                transition(pinned.id(), "pinned", json!({ "version": 3 })),
            )
            .expect("the pin saves");

        let found = store
            .find(pinned.id())
            .expect("the find serves")
            .expect("the Ticket exists");
        assert_eq!(found, pinned);
        assert_eq!(
            found.pinned_version(),
            Some(3),
            "the pin persists (DR-DE-06)"
        );
        assert_eq!(found.version(), 2);
    }

    #[test]
    fn saving_lands_an_assignment_with_its_timeline_append() {
        let (_dir, database, store) = store();
        let (_project, _spec) = seeded_project_and_spec(&database);
        // The assignment is a stored name guarded at the schema
        // level, so the named entry exists before the reference.
        let profile = kanban_domain::ExecutionProfile::define(
            kanban_domain::ProfileName::new("standard").expect("the fixture name validates"),
            kanban_domain::ProfileDefinition::new("claude-code", "opus", "high", "operator", None)
                .expect("the fixture definition validates"),
        )
        .expect("the fixture entry validates");
        crate::profiles::SqliteProfileStore::new(&database)
            .define(
                &profile,
                &kanban_app::TimelineEnvelope::global(
                    kanban_dto::TimelineEventKind::Transition,
                    Some(kanban_dto::TimelineEntityRef {
                        kind: kanban_dto::TimelineEntityKind::Profile,
                        id: profile.name().as_str().to_owned(),
                    }),
                    serde_json::json!({ "action": "defined", "name": profile.name().as_str() }),
                ),
            )
            .expect("the named entry lands");
        let ticket = created(
            &store,
            &database,
            Priority::Normal,
            &bug_body().expect("the fixture body validates"),
        );
        let timeline_before = ticket_timeline(&database).len();

        let mut assigned = ticket.clone();
        assigned
            .assign(
                kanban_domain::ProfileName::new("standard").expect("the fixture name validates"),
            )
            .expect("the assignment applies");
        store
            .save(
                &assigned,
                transition(assigned.id(), "assigned", json!({ "profile": "standard" })),
            )
            .expect("the save lands");

        let found = store
            .find(assigned.id())
            .expect("the find serves")
            .expect("the Ticket exists");
        assert_eq!(found, assigned);
        assert_eq!(found.profile().map(|name| name.as_str()), Some("standard"));
        assert_eq!(found.version(), 2);
        assert_eq!(
            ticket_timeline(&database).len(),
            timeline_before + 1,
            "the assignment appends exactly one timeline row"
        );

        let error = store
            .save(&assigned, transition(assigned.id(), "assigned", json!({})))
            .expect_err("the spent version is refused");
        assert_eq!(error.code, ErrorCode::StaleVersion);
    }

    #[test]
    fn reassignment_lands_both_rows_the_counter_and_both_timeline_rows_in_one_write() {
        let (_dir, database, store) = store();
        let (_project, _spec) = seeded_project_and_spec(&database);
        let original = created(
            &store,
            &database,
            Priority::Normal,
            &bug_body().expect("the fixture body validates"),
        );
        // The pattern the application layer drives: the domain rule
        // supersedes the aggregate, the mint lands both rows.
        let mut superseded = original.clone();
        kanban_domain::apply_reassignment(&mut superseded, original.id())
            .expect("the fixture original supersedes");
        let mut project = SqliteProjectStore::new(&database)
            .find(ProjectId::new(1))
            .expect("the reload serves")
            .expect("the Project exists");
        let number = TicketNumber::new(project.mint(NumberKind::Ticket).expect("active mints"))
            .expect("a minted number is positive");
        let replacement_body = task_body(None);
        let predecessor = superseded.id();

        let replacement = store
            .reassign(
                &project,
                &superseded,
                number,
                Priority::High,
                &replacement_body,
                &|id| {
                    (
                        transition(
                            id,
                            "created",
                            json!({ "project_id": 1, "number": number.value(), "predecessor": predecessor.value() }),
                        ),
                        transition(predecessor, "superseded", json!({ "replacement": id.value() })),
                    )
                },
            )
            .expect("the reassignment lands");

        assert_eq!(replacement.state(), kanban_domain::TicketState::Draft);
        assert_eq!(
            replacement.predecessor(),
            Some(predecessor),
            "the replacement references its predecessor (DR-DE-07)"
        );
        assert_eq!(replacement.number().value(), 2);
        let _ = project;

        let found_original = store
            .find(predecessor)
            .expect("the find serves")
            .expect("the original stands");
        assert_eq!(
            found_original.state(),
            kanban_domain::TicketState::Superseded
        );
        assert_eq!(found_original.version(), 2);
        assert_eq!(found_original.number().value(), 1, "the number stands");
        assert_eq!(
            found_original.predecessor(),
            None,
            "the original references nothing"
        );
        let found_replacement = store
            .find(replacement.id())
            .expect("the find serves")
            .expect("the replacement stands");
        assert_eq!(
            found_replacement, replacement,
            "the replacement round trips"
        );

        let counter: i64 = database
            .connection()
            .query_row(
                "SELECT ticket_counter FROM projects WHERE id = 1",
                [],
                |row| row.get(0),
            )
            .expect("the counter is readable");
        assert_eq!(counter, 2, "the replacement consumed the next number");
        assert_eq!(
            ticket_timeline(&database),
            vec![
                json!({
                    "action": "created",
                    "id": 1,
                    "project_id": 1,
                    "number": 1,
                    "kind": "bug",
                }),
                json!({
                    "action": "created",
                    "id": 2,
                    "project_id": 1,
                    "number": 2,
                    "predecessor": 1,
                }),
                json!({ "action": "superseded", "id": 1, "replacement": 2 }),
            ],
            "the creation row lands first, then the supersession row"
        );
    }

    #[test]
    fn a_stale_reassignment_is_refused_without_a_row_move_or_a_timeline_append() {
        let (_dir, database, store) = store();
        let (_project, _spec) = seeded_project_and_spec(&database);
        let original = created(
            &store,
            &database,
            Priority::Normal,
            &bug_body().expect("the fixture body validates"),
        );
        let mut superseded = original.clone();
        kanban_domain::apply_reassignment(&mut superseded, original.id())
            .expect("the fixture original supersedes");
        let mut project = SqliteProjectStore::new(&database)
            .find(ProjectId::new(1))
            .expect("the reload serves")
            .expect("the Project exists");
        let number = TicketNumber::new(project.mint(NumberKind::Ticket).expect("active mints"))
            .expect("a minted number is positive");
        let timeline_before = ticket_timeline(&database).len();

        // A second Ticket moved the Project row past the aggregate the
        // stale reassignment guards on.
        let _ = created(
            &store,
            &database,
            Priority::Normal,
            &bug_body().expect("the fixture body validates"),
        );
        let error = store
            .reassign(
                &project,
                &superseded,
                number,
                Priority::High,
                &task_body(None),
                &|id| {
                    (
                        transition(id, "created", json!({})),
                        transition(superseded.id(), "superseded", json!({})),
                    )
                },
            )
            .expect_err("the stale reassignment is refused");

        assert_eq!(error.code, ErrorCode::StaleVersion);
        let rows: (i64, i64) = database
            .connection()
            .query_row(
                "SELECT (SELECT COUNT(*) FROM tickets),
                        (SELECT ticket_counter FROM projects WHERE id = 1)",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("the rows are readable");
        assert_eq!(
            rows,
            (2, 2),
            "the refused reassignment landed no row and rewound no counter"
        );
        assert_eq!(
            ticket_timeline(&database).len(),
            timeline_before + 1,
            "only the intervening creation appended a row"
        );
        let stood = store
            .find(original.id())
            .expect("the find serves")
            .expect("the original stands");
        assert_eq!(
            stood.state(),
            kanban_domain::TicketState::Draft,
            "the refused write left the stored original as it stood"
        );
    }

    #[test]
    fn deleting_a_ticket_is_refused_by_the_schema() {
        let (_dir, database, store) = store();
        let (_project, _spec) = seeded_project_and_spec(&database);
        let ticket = created(
            &store,
            &database,
            Priority::Normal,
            &bug_body().expect("the fixture body validates"),
        );

        let outcome = store.lock().execute(
            "DELETE FROM tickets WHERE id = ?1",
            rusqlite::params![ticket.id().value() as i64],
        );

        let error = outcome.expect_err("the schema must refuse deletes");
        assert!(
            error.to_string().contains("never deleted"),
            "the refusal should say never deleted, got: {error}"
        );
    }

    #[test]
    fn the_schema_keeps_each_kind_to_its_own_fields() {
        let (_dir, database, store) = store();
        let (_project, spec) = seeded_project_and_spec(&database);
        created(&store, &database, Priority::Normal, &implementation(spec));

        let conn = database.connection();
        // A Bug shape carrying the Implementation's slice, an
        // Implementation without its Spec, and one without criteria;
        // a Bug carrying a Task's subtype, a Task outside the closed
        // subtype or mode vocabulary, and a Task bounded by nothing:
        // each violates its kind's schema. A Bug missing its capture
        // facts and a Task carrying them violate the shape triggers.
        for (sql, params) in [
            (
                "INSERT INTO tickets
                     (project_id, number, kind, priority, state, spec_id, title, slice,
                      criteria, actual_behaviour, reporter_evidence, bug_facts, version)
                 VALUES (1, 9, 'bug', 'normal', 'draft', NULL, 'A title', 'A slice', '[]',
                         'It drops.', 'The log.', '{}', 1)",
                Vec::new(),
            ),
            (
                "INSERT INTO tickets
                     (project_id, number, kind, priority, state, spec_id, title, slice,
                      criteria, version)
                 VALUES (1, 9, 'implementation', 'normal', 'draft', NULL, NULL, 'A slice', '[]', 1)",
                Vec::new(),
            ),
            (
                "INSERT INTO tickets
                     (project_id, number, kind, priority, state, spec_id, title, slice,
                      criteria, version)
                 VALUES (1, 9, 'implementation', 'normal', 'draft', ?1, NULL, 'A slice', '[]', 1)",
                vec![spec.value() as i64],
            ),
            (
                "INSERT INTO tickets
                     (project_id, number, kind, priority, state, spec_id, title,
                      criteria, bug_facts, version)
                 VALUES (1, 9, 'bug', 'normal', 'draft', NULL, 'A title', '[]', '{}', 1)",
                Vec::new(),
            ),
            (
                "INSERT INTO tickets
                     (project_id, number, kind, priority, state, spec_id, title,
                      criteria, actual_behaviour, subtype, mode, completion, version)
                 VALUES (1, 9, 'task', 'normal', 'draft', NULL, 'A title', '[]', 'It drops.',
                         'research', 'human', '[\"Done.\"]', 1)",
                Vec::new(),
            ),
            (
                "INSERT INTO tickets
                     (project_id, number, kind, priority, state, title, actual_behaviour,
                      reporter_evidence, bug_facts, subtype, mode, completion, version)
                 VALUES (1, 9, 'bug', 'normal', 'draft', 'A title', 'It drops.', 'The log.',
                         '{}', 'operational', 'human', '[]', 1)",
                Vec::new(),
            ),
            (
                "INSERT INTO tickets
                     (project_id, number, kind, priority, state, title, subtype, mode,
                      completion, version)
                 VALUES (1, 9, 'task', 'normal', 'draft', 'A title', 'ghost', 'human',
                         '[\"Done.\"]', 1)",
                Vec::new(),
            ),
            (
                "INSERT INTO tickets
                     (project_id, number, kind, priority, state, title, subtype, mode,
                      completion, version)
                 VALUES (1, 9, 'task', 'normal', 'draft', 'A title', 'research', 'ghost',
                         '[\"Done.\"]', 1)",
                Vec::new(),
            ),
            (
                "INSERT INTO tickets
                     (project_id, number, kind, priority, state, title, subtype, mode,
                      completion, version)
                 VALUES (1, 9, 'task', 'normal', 'draft', 'A title', 'research', 'human',
                         '[]', 1)",
                Vec::new(),
            ),
        ] {
            let outcome = if params.is_empty() {
                conn.execute(sql, [])
            } else {
                conn.execute(sql, rusqlite::params_from_iter(params))
            };
            let error = outcome.expect_err("the kind's schema is closed");
            assert!(
                error.to_string().contains("CHECK constraint failed")
                    || error.to_string().contains("exactly its own fields"),
                "`{sql}` should refuse, got: {error}"
            );
        }
        let stored: i64 = conn
            .query_row("SELECT COUNT(*) FROM tickets", [], |row| row.get(0))
            .expect("the rows are readable");
        assert_eq!(stored, 1, "every refused statement left the row intact");
    }

    #[test]
    fn ticket_history_decodes_from_the_projects_own_timeline() {
        let (_dir, database, store) = store();
        let (_project, _spec) = seeded_project_and_spec(&database);
        created(&store, &database, Priority::Normal, &task_body(None));

        let rows = database
            .query_timeline(&TimelineFilter::of(TimelineScope::Project(1)))
            .expect("the Project timeline is readable");

        let ticket_rows: Vec<_> = rows
            .iter()
            .filter(|row| row.entity_kind.as_deref() == Some("ticket"))
            .collect();
        assert_eq!(ticket_rows.len(), 1, "creation");
        assert_eq!(
            TimelineEventKind::parse(&ticket_rows[0].kind),
            Some(TimelineEventKind::Transition),
            "`{}` must decode without migration repair",
            ticket_rows[0].kind
        );
        assert_eq!(
            ticket_rows[0].detail["action"],
            serde_json::json!("created")
        );
    }

    #[test]
    fn the_store_serves_through_a_shared_connection() {
        let (_dir, database, store) = store();
        let (project, _spec) = seeded_project_and_spec(&database);
        let boxed: Box<dyn TicketStore> = Box::new(store);
        let mut project = project;
        let number = TicketNumber::new(project.mint(NumberKind::Ticket).expect("active mints"))
            .expect("a minted number is positive");
        let body = bug_body().expect("the fixture body validates");

        let served = std::thread::spawn(move || {
            boxed
                .create(&project, number, Priority::Normal, &body, &|id| {
                    transition(id, "created", json!({}))
                })
                .map(|ticket| ticket.number().value())
        })
        .join()
        .expect("the serving thread finishes");

        assert_eq!(
            served.expect("the threaded creation lands"),
            1,
            "the port is Send + Sync over one connection"
        );
    }
}
