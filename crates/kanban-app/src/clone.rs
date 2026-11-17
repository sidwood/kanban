//! Guarded branch-clone commands (KAN-S6-US4). Creating and removing
//! branch clones goes through the fleet's `git bc-add` family — the
//! only sanctioned clone mechanism — so these commands wrap the fleet
//! skill, never reimplement it (DR-LW-09). Every precondition is
//! validated first: conflicting paths — a declared Seed, a registered
//! Workspace, or a target that already exists on the filesystem —
//! branches, and Lane assignments are refused before anything is
//! invoked, with the conflict named (DR-LW-10). Paths are judged by
//! the filesystem identity they resolve to, so a case or symlink
//! alias of the Seed Workspace or a registered Workspace is refused
//! as itself, a destination that does not exist yet is resolved
//! through its parent with the leaf's case folded, and a symlink
//! whose target is gone is followed to that target (KAN-T122). Every
//! invocation and every refusal appends a timeline row, so the audit
//! trail outlives both outcomes: a refused precondition records one
//! refusal row and invokes nothing, while a skill that runs records
//! its invocation in its own write before its outcome is known, so
//! the invocation survives both a failing skill and a persistence
//! failure that loses the outcome row — an invocation that failed is
//! never recorded as a refusal that was never invoked (KAN-T128).
//! Removal never deletes the Workspace
//! record (DR-LW-11); a successful removal records the checkout gone
//! itself — health missing, stale git facts cleared, optimistic
//! version bumped — inside the command's span, so no guard mistakes
//! a deleted directory for a live checkout before the next
//! observation runs (KAN-T133).

use std::path::Path;
use std::sync::Arc;

use kanban_domain::{
    CloneConflict, ProjectId, WorkspaceCloneFacts, WorkspaceId, clone_create_conflict,
    clone_remove_conflict, validate_clone_target,
};
use kanban_dto::{
    ApiError, CloneCreateRequest, CloneCreatedRecord, CloneRemoveRequest, CloneRemovedRecord,
    ErrorCode, LiveEventName, TimelineEntityKind, TimelineEntityRef, TimelineEventKind,
};
use serde_json::{Value, json};

use crate::dispatch::{Core, RegistrationError};
use crate::events::emit_catalogued;
use crate::mutation::{CommandEffects, CommandHandler, ParsedCommand, parse_payload};
use crate::project::ProjectStore;
use crate::timeline::TimelineEnvelope;
use crate::workspace::WorkspaceStore;

/// The fleet branch-clone skill port: `git bc-add` and `git bc-rm`.
/// Kanban wraps the skill and never reimplements it, so this port is
/// the only way a guarded command touches the filesystem's clones —
/// and it is invoked only after every precondition has held.
pub trait FleetCloneTool: Send + Sync {
    /// Create the branch clone of `source` at `path` on `branch`.
    fn add_clone(&self, source: &str, path: &str, branch: &str) -> Result<(), ApiError>;

    /// Remove the branch clone at `path`.
    fn remove_clone(&self, path: &str) -> Result<(), ApiError>;
}

/// The storage port guarded clone commands append their timeline rows
/// through. A row appended while the command's mutation span is open
/// commits with it; a row a refused command still owes is appended
/// after the discard, in its own span.
pub trait CloneGuardStore: Send + Sync {
    /// Append one timeline row.
    fn append(&self, envelope: TimelineEnvelope) -> Result<(), ApiError>;
    /// Persist before starting the external operation, outside its write span.
    fn prepare_creation(&self, intent: &kanban_dto::CloneRecoveryRecord) -> Result<(), ApiError>;
    /// Complete in the same atomic write as Workspace adoption and replay.
    fn complete_creation(&self, key: &str, workspace_id: WorkspaceId) -> Result<(), ApiError>;
    /// Pending effects are deliberately visible after a process restart.
    fn pending_creations(
        &self,
        project_id: ProjectId,
    ) -> Result<Vec<kanban_dto::CloneRecoveryRecord>, ApiError>;
}

/// The filesystem probe the create guard reads before anything is
/// invoked: whether anything already occupies the target path. The
/// domain guard stays pure, so existence arrives here as a fact — and
/// an occupied target is refused before the fleet skill runs, because
/// `git bc-add` treats an existing clone as success and Kanban must
/// never record a creation it did not perform (DR-LW-10).
pub trait CloneTargetProbe: Send + Sync {
    /// Whether `path` already exists on the filesystem.
    fn exists(&self, path: &str) -> bool;
}

/// The reason code recorded when the fleet skill itself refuses the
/// request after Kanban's own guards passed: a refusal the caller
/// caused, surfaced as an invalid request.
pub const FLEET_TOOL_REFUSED: &str = "fleet_tool_refused";

/// The reason code recorded when the fleet skill fails its way rather
/// than refusing — it could not run, or it died without its own
/// deliberate report — surfaced as an internal failure.
pub const FLEET_TOOL_FAILED: &str = "fleet_tool_failed";

/// The reason code recorded when the Project itself is archived: no
/// clone command may touch it, so nothing is ever invoked.
pub const PROJECT_ARCHIVED: &str = "project_archived";

/// What every archived-Project refusal says, in fixed words, on both
/// the caller's error and the durable row.
const ARCHIVED_PROJECT_REFUSAL: &str = "archived Projects accept no clone commands";

/// Which fleet tool outcome a durable row names, keeping the timeline
/// and the caller's error agreeing on what happened: the tool's error
/// code already carries the classification.
fn tool_failure_reason(error: &ApiError) -> &'static str {
    if error.code == ErrorCode::InvalidRequest {
        FLEET_TOOL_REFUSED
    } else {
        FLEET_TOOL_FAILED
    }
}

/// One clone-guard timeline row: on the Project's timeline, about the
/// entity the command touched, with `action` naming the outcome.
fn clone_transition(
    project_id: ProjectId,
    entity: TimelineEntityRef,
    action: &str,
    facts: Value,
) -> TimelineEnvelope {
    let mut detail = facts;
    let object = detail
        .as_object_mut()
        .expect("clone guard facts are a JSON object");
    object.insert("action".to_owned(), Value::from(action));
    TimelineEnvelope::project(
        project_id.value(),
        TimelineEventKind::Transition,
        Some(entity),
        detail,
    )
}

fn project_entity(project_id: ProjectId) -> TimelineEntityRef {
    TimelineEntityRef {
        kind: TimelineEntityKind::Project,
        id: project_id.value().to_string(),
    }
}

fn workspace_entity(workspace_id: WorkspaceId) -> TimelineEntityRef {
    TimelineEntityRef {
        kind: TimelineEntityKind::Workspace,
        id: workspace_id.value().to_string(),
    }
}

/// Defer one timeline row until the failed command's span has rolled
/// back — inside that span it would be discarded with the rejection it
/// records — so the row outlives the command that was refused or
/// invoked. A row that cannot land even then is reported on stderr and
/// lost; the refusal itself still reaches its caller (KAN-T128).
fn record_after_discard(
    timeline: &Arc<dyn CloneGuardStore>,
    events: &dyn CommandEffects,
    envelope: TimelineEnvelope,
) {
    let timeline = timeline.clone();
    events.after_discard(Box::new(move || {
        if let Err(error) = timeline.append(envelope) {
            eprintln!(
                "kanban: the clone timeline row could not be recorded: {}",
                error.message
            );
        }
    }));
}

/// Report a refused precondition as the stable invalid-request code.
fn refuse(error: impl std::fmt::Display) -> ApiError {
    ApiError::invalid_request(&error.to_string())
}

fn encode(record: &impl serde::Serialize) -> Result<Value, ApiError> {
    serde_json::to_value(record).map_err(|error| ApiError::internal(&error.to_string()))
}

/// How many symlinks one identity resolution will follow on its own:
/// more than any alias chain and fewer than a cycle needs to spin.
const ALIAS_SYMLINK_LIMIT: usize = 8;

/// Resolve one clone-guard path to the filesystem identity it names
/// (KAN-T122): the directory a symlink or a case-insensitive spelling
/// reaches and, for a destination that does not exist yet, the
/// identity its parent resolves to with the leaf appended. Every side
/// of the conflict check is resolved this way, so a differently
/// spelled Seed Workspace or registered Workspace cannot clone onto
/// protected identity. A leaf the filesystem holds no case for is
/// folded, so two spellings of one missing leaf are one identity, and
/// a symlink whose target is gone is followed to that target — a
/// dangling alias names where the clone would land, not the link's
/// own spelling. What nothing can resolve — a parent chain that names
/// nothing, a symlink cycle past the follow bound — keeps its
/// spelling as the documented residual.
fn resolved_filesystem_identity(path: &str) -> String {
    resolved_filesystem_identity_within(path, 0)
}

/// The resolution above, carrying how many symlinks it has already
/// followed so a cycle cannot turn it into a spin.
fn resolved_filesystem_identity_within(path: &str, followed: usize) -> String {
    if let Ok(canonical) = std::fs::canonicalize(path) {
        return canonical.to_string_lossy().into_owned();
    }
    if followed < ALIAS_SYMLINK_LIMIT
        && let Ok(target) = std::fs::read_link(path)
    {
        let resolution = match target.is_absolute() {
            true => target,
            false => Path::new(path)
                .parent()
                .map(|parent| parent.join(&target))
                .unwrap_or(target),
        };
        return resolved_filesystem_identity_within(&resolution.to_string_lossy(), followed + 1);
    }
    let destination = Path::new(path);
    if let (Some(parent), Some(leaf)) = (destination.parent(), destination.file_name())
        && let Ok(canonical_parent) = std::fs::canonicalize(parent)
    {
        return canonical_parent
            .join(leaf.to_string_lossy().to_lowercase())
            .to_string_lossy()
            .into_owned();
    }
    path.to_owned()
}

/// Announce one applied clone command to every live subscriber.
fn announce(events: &dyn CommandEffects, event: LiveEventName, record: &impl serde::Serialize) {
    emit_catalogued(events, event, record);
}

/// The facts a refused create records beside its outcome.
fn create_refusal_facts(path: &str, branch: &str, conflict: &CloneConflict) -> Value {
    let mut facts = json!({
        "path": path,
        "branch": branch,
        "reason": conflict.reason(),
        "message": conflict.to_string(),
    });
    match conflict {
        CloneConflict::PathTaken { workspace_id, .. }
        | CloneConflict::BranchCheckedOut { workspace_id, .. } => {
            facts["workspace_id"] = Value::from(*workspace_id);
        }
        _ => {}
    }
    facts
}

/// The facts a refused remove records beside its outcome.
fn remove_refusal_facts(workspace_id: u64, path: &str, conflict: &CloneConflict) -> Value {
    let mut facts = json!({
        "workspace_id": workspace_id,
        "path": path,
        "reason": conflict.reason(),
        "message": conflict.to_string(),
    });
    if let CloneConflict::LaneAssigned { lane_id, .. } = conflict {
        facts["lane_id"] = Value::from(*lane_id);
    }
    facts
}

/// The ports every guarded clone command calls through.
#[derive(Clone)]
struct CloneContext {
    tool: Arc<dyn FleetCloneTool>,
    projects: Arc<dyn ProjectStore>,
    workspaces: Arc<dyn WorkspaceStore>,
    timeline: Arc<dyn CloneGuardStore>,
    probe: Arc<dyn CloneTargetProbe>,
    git: Arc<dyn crate::workspace::WorkspaceGitObserver>,
}

impl CloneContext {
    fn creation_conflict(
        &self,
        project: &kanban_domain::Project,
        path: &str,
        branch: &str,
    ) -> Result<Option<CloneConflict>, ApiError> {
        let facts: Vec<_> = self
            .workspaces
            .list_for_project(project.id())?
            .iter()
            .map(|workspace| {
                let mut facts = WorkspaceCloneFacts::from_workspace(workspace);
                facts.path = resolved_filesystem_identity(&facts.path);
                facts
            })
            .collect();
        Ok(clone_create_conflict(
            &resolved_filesystem_identity(path),
            branch,
            &resolved_filesystem_identity(project.registration().seed_workspace()),
            &facts,
            self.probe.exists(path),
        ))
    }
}

impl Core {
    /// Register the guarded clone operations against the fleet `tool`,
    /// resolving Projects through `projects`, Workspace conflicts
    /// through `workspaces`, appending timeline rows through
    /// `timeline`, and reading target occupancy through `probe`.
    pub fn register_clones(
        &mut self,
        tool: Arc<dyn FleetCloneTool>,
        projects: Arc<dyn ProjectStore>,
        workspaces: Arc<dyn WorkspaceStore>,
        timeline: Arc<dyn CloneGuardStore>,
        probe: Arc<dyn CloneTargetProbe>,
        git: Arc<dyn crate::workspace::WorkspaceGitObserver>,
    ) -> Result<(), RegistrationError> {
        let context = CloneContext {
            tool,
            projects,
            workspaces,
            timeline,
            probe,
            git,
        };
        self.register_query(
            "clone.recoveries",
            Arc::new(CloneRecoveries(context.clone())),
        )?;
        self.register_command("clone.create", Arc::new(CreateClone(context.clone())))?;
        self.register_command("clone.adopt", Arc::new(AdoptClone(context.clone())))?;
        self.register_command("clone.remove", Arc::new(RemoveClone(context)))?;
        Ok(())
    }
}

fn load_project(
    store: &Arc<dyn ProjectStore>,
    id: ProjectId,
) -> Result<kanban_domain::Project, ApiError> {
    store
        .find(id)?
        .ok_or_else(|| ApiError::not_found(&format!("project {}", id.value())))
}

fn load_workspace(
    store: &Arc<dyn WorkspaceStore>,
    id: u64,
) -> Result<kanban_domain::Workspace, ApiError> {
    store
        .find(WorkspaceId::new(id))?
        .ok_or_else(|| ApiError::not_found(&format!("workspace {id}")))
}

/// Serves `clone.create`: validate every precondition, then — and
/// only then — let the fleet skill create the clone.
struct CreateClone(CloneContext);

struct AdoptClone(CloneContext);
impl CommandHandler for AdoptClone {
    fn parse(&self, payload: &Value) -> Result<ParsedCommand, ApiError> {
        let request: kanban_dto::CloneAdoptRequest = parse_payload(payload)?;
        if request.intent_key.is_empty() {
            return Err(ApiError::invalid_request("an intent key is required"));
        }
        ParsedCommand::lift("clone_adoption", payload)
    }
    fn current_version(&self, _command: &ParsedCommand) -> Result<u64, ApiError> {
        Ok(0)
    }
    fn apply(
        &self,
        command: &ParsedCommand,
        events: &dyn CommandEffects,
    ) -> Result<Value, ApiError> {
        let request: kanban_dto::CloneAdoptRequest = parse_payload(&command.payload)?;
        let project_id = ProjectId::new(request.project_id);
        let project = load_project(&self.0.projects, project_id)?;
        if project.is_archived() {
            return Err(refuse(ARCHIVED_PROJECT_REFUSAL));
        }
        let intent = self
            .0
            .timeline
            .pending_creations(project_id)?
            .into_iter()
            .find(|intent| intent.idempotency_key == request.intent_key)
            .ok_or_else(|| ApiError::not_found("pending clone intent"))?;
        if intent.source != project.registration().repository()
            || resolved_filesystem_identity(&intent.path)
                == resolved_filesystem_identity(project.registration().seed_workspace())
        {
            return Err(ApiError::invalid_request(
                "the clone intent no longer matches the Project",
            ));
        }
        let existing = self
            .0
            .workspaces
            .list_for_project(project_id)?
            .into_iter()
            .find(|workspace| workspace.registration().path() == intent.path);
        let workspace = match existing {
            Some(mut workspace) => {
                if workspace.registration().is_seed() || workspace.is_retired() {
                    return Err(ApiError::invalid_request(
                        "a Seed or retired Workspace cannot be adopted",
                    ));
                }
                crate::workspace::observe_workspace(
                    &mut workspace,
                    &intent.source,
                    self.0.workspaces.as_ref(),
                    self.0.git.as_ref(),
                    events,
                )?;
                workspace
            }
            None => crate::workspace::adopt_created_workspace(
                self.0.workspaces.as_ref(),
                self.0.git.as_ref(),
                &project,
                &intent.path,
                events,
            )?,
        };
        if !workspace.reuse_evaluation().reusable()
            || workspace.observation().branch() != Some(intent.branch.as_str())
            // The observer proves membership in source. Identity itself names
            // this clone's Git common directory, not the source's path.
            || workspace.observation().repository_identity().is_none()
        {
            return Err(ApiError::invalid_request(
                "the surviving clone must be clean, unassigned, and match its recorded source and branch",
            ));
        }
        self.0
            .timeline
            .complete_creation(&intent.idempotency_key, workspace.id())?;
        self.0.timeline.append(clone_transition(
            project_id,
            workspace_entity(workspace.id()),
            "clone_adoption_reconciled",
            json!({"intent_key":intent.idempotency_key,
                "path":intent.path,"branch":intent.branch,"source":intent.source}),
        ))?;
        crate::workspace::encode_record(&workspace)
    }
}

struct CloneRecoveries(CloneContext);
impl crate::dispatch::QueryHandler for CloneRecoveries {
    fn handle(&self, payload: &Value) -> Result<Value, ApiError> {
        let query: kanban_dto::CloneRecoveriesQuery = parse_payload(payload)?;
        load_project(&self.0.projects, ProjectId::new(query.project_id))?;
        encode(&kanban_dto::CloneRecoveriesResponse {
            project_id: query.project_id,
            attempts: self
                .0
                .timeline
                .pending_creations(ProjectId::new(query.project_id))?,
        })
    }
}

impl CommandHandler for CreateClone {
    fn parse(&self, payload: &Value) -> Result<ParsedCommand, ApiError> {
        parse_payload::<CloneCreateRequest>(payload)?;
        ParsedCommand::lift("clone", payload)
    }

    fn current_version(&self, _command: &ParsedCommand) -> Result<u64, ApiError> {
        // A fresh clone target is created at version 0.
        Ok(0)
    }

    fn prepare(&self, command: &ParsedCommand) -> Result<(), ApiError> {
        let request: CloneCreateRequest = parse_payload(&command.payload)?;
        let project_id = ProjectId::new(request.project_id);
        let project = load_project(&self.0.projects, project_id)?;
        // Refusals still go through apply, which records their exact reason.
        // A rejected precondition creates no external-effect intent.
        if project.is_archived() {
            return Ok(());
        }
        let Ok((path, branch)) = validate_clone_target(&request.path, &request.branch) else {
            return Ok(());
        };
        if self
            .0
            .creation_conflict(&project, &path, &branch)?
            .is_some()
        {
            return Ok(());
        }
        self.0
            .timeline
            .prepare_creation(&kanban_dto::CloneRecoveryRecord {
                project_id: request.project_id,
                idempotency_key: command.idempotency_key.clone(),
                path,
                branch,
                source: project.registration().repository().to_owned(),
            })
    }

    fn apply(
        &self,
        command: &ParsedCommand,
        events: &dyn CommandEffects,
    ) -> Result<Value, ApiError> {
        let request: CloneCreateRequest = parse_payload(&command.payload)?;
        let project_id = ProjectId::new(request.project_id);
        let project = load_project(&self.0.projects, project_id)?;
        if project.is_archived() {
            // The refusal is evidence too: it records what was asked
            // and why nothing will run, and if the row cannot land the
            // refusal itself still reaches the caller (KAN-T128-AC2).
            record_after_discard(
                &self.0.timeline,
                events,
                clone_transition(
                    project_id,
                    project_entity(project_id),
                    "clone_create_refused",
                    json!({
                        "path": request.path,
                        "branch": request.branch,
                        "reason": PROJECT_ARCHIVED,
                        "message": ARCHIVED_PROJECT_REFUSAL,
                    }),
                ),
            );
            return Err(refuse(ARCHIVED_PROJECT_REFUSAL));
        }
        let (path, branch) =
            validate_clone_target(&request.path, &request.branch).map_err(refuse)?;
        if let Some(conflict) = self.0.creation_conflict(&project, &path, &branch)? {
            record_after_discard(
                &self.0.timeline,
                events,
                clone_transition(
                    project_id,
                    project_entity(project_id),
                    "clone_create_refused",
                    create_refusal_facts(&path, &branch, &conflict),
                ),
            );
            return Err(refuse(&conflict));
        }
        let source = project.registration().repository().to_owned();
        // The invocation is a fact from the moment the skill runs, and
        // it must outlive whatever follows (KAN-T128). The row is
        // deferred until the command's span resolves: it lands in its
        // own write only when the command fails, after the mutation
        // has rolled back — a creation that records itself atomically
        // below carries the invocation in its own row and defers
        // nothing. Registering it here, before the skill runs, means
        // it can only ever land after an invocation, never instead of
        // one.
        record_after_discard(
            &self.0.timeline,
            events,
            clone_transition(
                project_id,
                project_entity(project_id),
                "clone_create_invoked",
                json!({
                    "path": path.clone(),
                    "branch": branch.clone(),
                    "source": source.clone(),
                }),
            ),
        );
        if let Err(error) = self.0.tool.add_clone(&source, &path, &branch) {
            record_after_discard(
                &self.0.timeline,
                events,
                clone_transition(
                    project_id,
                    project_entity(project_id),
                    "clone_create_failed",
                    json!({
                        "path": path,
                        "branch": branch,
                        "reason": tool_failure_reason(&error),
                        "error": error.message,
                    }),
                ),
            );
            return Err(error);
        }
        // The filesystem clone survives a rollback. Preserve its successful
        // creation and incomplete adoption for deliberate operator repair.
        record_after_discard(
            &self.0.timeline,
            events,
            clone_transition(
                project_id,
                project_entity(project_id),
                "clone_adoption_failed",
                json!({"path": path, "branch": branch, "source": source,
                    "message": "The clone was created, but Workspace adoption did not commit"}),
            ),
        );
        let workspace = crate::workspace::adopt_created_workspace(
            self.0.workspaces.as_ref(),
            self.0.git.as_ref(),
            &project,
            &path,
            events,
        )?;
        self.0
            .timeline
            .complete_creation(&command.idempotency_key, workspace.id())?;
        let record = CloneCreatedRecord {
            workspace_id: workspace.id().value(),
            project_id: project_id.value(),
            path: path.clone(),
            branch: branch.clone(),
        };
        self.0.timeline.append(clone_transition(
            project_id,
            project_entity(project_id),
            "branch_clone_created",
            json!({
                "workspace_id": workspace.id().value(),
                "path": path,
                "branch": branch,
                "source": source,
            }),
        ))?;
        announce(events, LiveEventName::CloneCreated, &record);
        encode(&record)
    }
}

/// Serves `clone.remove`: validate every precondition, then — and only
/// then — let the fleet skill remove the clone. The Workspace record
/// is preserved, never deleted or retired (DR-LW-11). The removal
/// itself is the observation that the checkout is gone: health moves
/// to missing, the stale git facts clear, and the optimistic version
/// bumps, all in this command's span (KAN-T133).
struct RemoveClone(CloneContext);

impl CommandHandler for RemoveClone {
    fn parse(&self, payload: &Value) -> Result<ParsedCommand, ApiError> {
        parse_payload::<CloneRemoveRequest>(payload)?;
        ParsedCommand::lift("clone", payload)
    }

    fn current_version(&self, command: &ParsedCommand) -> Result<u64, ApiError> {
        let request: CloneRemoveRequest = parse_payload(&command.payload)?;
        Ok(load_workspace(&self.0.workspaces, request.workspace_id)?.version())
    }

    fn apply(
        &self,
        command: &ParsedCommand,
        events: &dyn CommandEffects,
    ) -> Result<Value, ApiError> {
        let request: CloneRemoveRequest = parse_payload(&command.payload)?;
        let mut workspace = load_workspace(&self.0.workspaces, request.workspace_id)?;
        let project_id = workspace.registration().project_id();
        let project = load_project(&self.0.projects, project_id)?;
        if project.is_archived() {
            // The create side's rule, on the Workspace it protects:
            // record the refusal, invoke nothing, and let the
            // refusal reach its caller even if the row cannot land
            // (KAN-T128-AC2).
            record_after_discard(
                &self.0.timeline,
                events,
                clone_transition(
                    project_id,
                    workspace_entity(workspace.id()),
                    "clone_remove_refused",
                    json!({
                        "workspace_id": workspace.id().value(),
                        "path": workspace.registration().path(),
                        "reason": PROJECT_ARCHIVED,
                        "message": ARCHIVED_PROJECT_REFUSAL,
                    }),
                ),
            );
            return Err(refuse(ARCHIVED_PROJECT_REFUSAL));
        }
        let path = workspace.registration().path().to_owned();
        let facts = WorkspaceCloneFacts::from_workspace(&workspace);
        if let Some(conflict) = clone_remove_conflict(&facts) {
            record_after_discard(
                &self.0.timeline,
                events,
                clone_transition(
                    project_id,
                    workspace_entity(workspace.id()),
                    "clone_remove_refused",
                    remove_refusal_facts(workspace.id().value(), &path, &conflict),
                ),
            );
            return Err(refuse(&conflict));
        }
        // The invocation row, deferred exactly as the create side
        // defers it: it lands only when the command fails, after the
        // mutation has rolled back, in its own write (KAN-T128).
        record_after_discard(
            &self.0.timeline,
            events,
            clone_transition(
                project_id,
                workspace_entity(workspace.id()),
                "clone_remove_invoked",
                json!({
                    "workspace_id": workspace.id().value(),
                    "path": path.clone(),
                }),
            ),
        );
        if let Err(error) = self.0.tool.remove_clone(&path) {
            record_after_discard(
                &self.0.timeline,
                events,
                clone_transition(
                    project_id,
                    workspace_entity(workspace.id()),
                    "clone_remove_failed",
                    json!({
                        "workspace_id": workspace.id().value(),
                        "path": path,
                        "reason": tool_failure_reason(&error),
                        "error": error.message,
                    }),
                ),
            );
            return Err(error);
        }
        // The removal is authoritative: the checkout is gone. Record
        // that the way the Workspace model requires — health missing,
        // stale git facts cleared — and persist it through the
        // Workspace store, whose span nests inside this command's, so
        // the update, the invocation row, and the command's outcome
        // land together or not at all (KAN-T133).
        let branch = workspace.observation().branch().map(str::to_owned);
        let health_change = workspace.observe(false, None, None, None, None, None);
        let record = CloneRemovedRecord {
            project_id: project_id.value(),
            workspace_id: workspace.id().value(),
            branch,
            path,
        };
        let mut facts = json!({
            "workspace_id": record.workspace_id,
            "path": record.path,
            "branch": record.branch,
        });
        if let Some((from, to)) = health_change {
            facts["from"] = Value::from(from.as_str());
            facts["to"] = Value::from(to.as_str());
        }
        self.0.workspaces.save(
            &workspace,
            clone_transition(
                project_id,
                workspace_entity(workspace.id()),
                "branch_clone_removed",
                facts,
            ),
        )?;
        announce(events, LiveEventName::CloneRemoved, &record);
        encode(&record)
    }
}

#[cfg(test)]
pub(crate) mod testing {
    use std::sync::{Arc, Mutex};

    use kanban_dto::ApiError;
    use serde_json::Value;

    use super::{CloneGuardStore, CloneTargetProbe, FleetCloneTool};
    use crate::catalog::exposed_operations;
    use crate::dispatch::Core;
    use crate::events::EventSink;
    use crate::lane::testing::MemoryLaneStore;
    use crate::mutation::MemoryIdempotencyStore;
    use crate::plan::testing::MemoryProjects;
    use crate::spec::testing::MemorySpecs;
    use crate::ticket::testing::{MemoryTicketEvidence, MemoryTickets};
    use crate::timeline::TimelineEnvelope;
    use crate::workspace::testing::MemoryWorkspaceStore;

    /// One recorded fleet skill invocation.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(crate) enum CloneCall {
        Add {
            source: String,
            path: String,
            branch: String,
        },
        Remove {
            path: String,
        },
    }

    /// The fleet tool the tests steer: it records every invocation and
    /// answers from a script of per-call outcomes. An empty script
    /// accepts everything, so a test that forgets to steer simply
    /// succeeds like the real skill would.
    #[derive(Default)]
    pub(crate) struct ScriptedCloneTool {
        pub(crate) calls: Mutex<Vec<CloneCall>>,
        pub(crate) outcomes: Mutex<Vec<Result<(), ApiError>>>,
    }

    impl ScriptedCloneTool {
        /// Answer the next call from the script.
        fn next_outcome(&self) -> Result<(), ApiError> {
            let mut outcomes = self.outcomes.lock().expect("the script lock is sound");
            if outcomes.is_empty() {
                Ok(())
            } else {
                outcomes.remove(0)
            }
        }

        /// Every invocation so far, in order.
        pub(crate) fn calls(&self) -> Vec<CloneCall> {
            self.calls.lock().expect("the calls lock is sound").clone()
        }
    }

    impl FleetCloneTool for ScriptedCloneTool {
        fn add_clone(&self, source: &str, path: &str, branch: &str) -> Result<(), ApiError> {
            self.calls
                .lock()
                .expect("the calls lock is sound")
                .push(CloneCall::Add {
                    source: source.to_owned(),
                    path: path.to_owned(),
                    branch: branch.to_owned(),
                });
            self.next_outcome()
        }

        fn remove_clone(&self, path: &str) -> Result<(), ApiError> {
            self.calls
                .lock()
                .expect("the calls lock is sound")
                .push(CloneCall::Remove {
                    path: path.to_owned(),
                });
            self.next_outcome()
        }
    }

    /// The in-memory clone guard timeline: the rows it was asked to
    /// land, invocation and refusal alike. A scripted outcome answers
    /// one append the way a failing storage layer would, so a test can
    /// fail persistence at a chosen append and let the rest land.
    #[derive(Default)]
    pub(crate) struct MemoryCloneGuardStore {
        rows: Mutex<Vec<TimelineEnvelope>>,
        intents: Mutex<Vec<kanban_dto::CloneRecoveryRecord>>,
        pub(crate) outcomes: Mutex<Vec<Result<(), ApiError>>>,
    }

    impl MemoryCloneGuardStore {
        /// The appended rows, in order.
        pub(crate) fn rows(&self) -> Vec<TimelineEnvelope> {
            self.rows.lock().expect("the rows lock is sound").clone()
        }

        /// Answer the next append from the script.
        fn next_outcome(&self) -> Result<(), ApiError> {
            let mut outcomes = self.outcomes.lock().expect("the script lock is sound");
            if outcomes.is_empty() {
                Ok(())
            } else {
                outcomes.remove(0)
            }
        }
    }

    impl CloneGuardStore for MemoryCloneGuardStore {
        fn prepare_creation(
            &self,
            intent: &kanban_dto::CloneRecoveryRecord,
        ) -> Result<(), ApiError> {
            let mut intents = self.intents.lock().unwrap();
            if let Some(existing) = intents
                .iter()
                .find(|i| i.idempotency_key == intent.idempotency_key)
            {
                if existing != intent {
                    return Err(ApiError::duplicate_idempotency_key(&intent.idempotency_key));
                }
            } else {
                intents.push(intent.clone());
            }
            Ok(())
        }
        fn complete_creation(
            &self,
            key: &str,
            _workspace_id: kanban_domain::WorkspaceId,
        ) -> Result<(), ApiError> {
            self.intents
                .lock()
                .unwrap()
                .retain(|intent| intent.idempotency_key != key);
            Ok(())
        }
        fn pending_creations(
            &self,
            project_id: kanban_domain::ProjectId,
        ) -> Result<Vec<kanban_dto::CloneRecoveryRecord>, ApiError> {
            Ok(self
                .intents
                .lock()
                .unwrap()
                .iter()
                .filter(|i| i.project_id == project_id.value())
                .cloned()
                .collect())
        }
        fn append(&self, envelope: TimelineEnvelope) -> Result<(), ApiError> {
            self.next_outcome()?;
            self.rows
                .lock()
                .expect("the rows lock is sound")
                .push(envelope);
            Ok(())
        }
    }

    /// Records every live event the core publishes.
    #[derive(Default)]
    pub(crate) struct RecordingSink {
        pub(crate) events: Mutex<Vec<(String, Value)>>,
    }

    impl EventSink for RecordingSink {
        fn emit(&self, event_type: &str, payload: Value) {
            self.events
                .lock()
                .expect("the sink lock is sound")
                .push((event_type.to_owned(), payload));
        }
    }

    /// The clone-target probe the tests steer: only the paths the test
    /// has occupied exist.
    #[derive(Default)]
    pub(crate) struct ScriptedTargetProbe {
        pub(crate) occupied: Mutex<Vec<String>>,
    }

    impl CloneTargetProbe for ScriptedTargetProbe {
        fn exists(&self, path: &str) -> bool {
            self.occupied
                .lock()
                .expect("the probe lock is sound")
                .iter()
                .any(|occupied| occupied == path)
        }
    }

    /// An idempotency store whose spans cannot commit their outcome,
    /// standing in for a database that refuses the write after the
    /// mutation itself applied.
    struct RefusingOutcomeStore;

    impl crate::mutation::IdempotencyStore for RefusingOutcomeStore {
        fn recorded(
            &self,
            _key: &str,
        ) -> Result<Option<crate::mutation::RecordedOutcome>, ApiError> {
            Ok(None)
        }

        fn begin(&self) -> Result<Box<dyn crate::mutation::MutationSpan + '_>, ApiError> {
            Ok(Box::new(RefusingOutcomeSpan))
        }
    }

    struct RefusingOutcomeSpan;

    impl crate::mutation::MutationSpan for RefusingOutcomeSpan {
        fn commit(
            self: Box<Self>,
            _key: &str,
            _outcome: crate::mutation::RecordedOutcome,
        ) -> Result<(), ApiError> {
            Err(ApiError::internal("the outcome row could not be recorded"))
        }
    }

    /// A core with the Workspace, Lane, and guarded clone operations
    /// wired to in-memory stores over one active Project, whose fleet
    /// tool and published events the test steers and reads. The Lane
    /// store shares the Workspace rows, exactly as the SQLite store
    /// does.
    pub(crate) struct CloneHarness {
        pub(crate) projects: Arc<MemoryProjects>,
        pub(crate) workspaces: Arc<MemoryWorkspaceStore>,
        pub(crate) tool: Arc<ScriptedCloneTool>,
        pub(crate) timeline: Arc<MemoryCloneGuardStore>,
        pub(crate) probe: Arc<ScriptedTargetProbe>,
        pub(crate) sink: Arc<RecordingSink>,
        pub(crate) core: Core,
    }

    /// A harness whose idempotency store and git observer the test
    /// chooses.
    pub(crate) fn clone_harness_over(
        idempotency: Arc<dyn crate::mutation::IdempotencyStore>,
        observer: Arc<dyn crate::workspace::WorkspaceGitObserver>,
    ) -> CloneHarness {
        let projects = Arc::new(MemoryProjects::default());
        projects.seed(crate::plan::testing::active_project(
            1,
            "CORE",
            kanban_domain::ProjectCounters::zeroed(),
        ));
        let specs = Arc::new(MemorySpecs::sharing(projects.clone()));
        let tickets = Arc::new(MemoryTickets::sharing(projects.clone()));
        let workspaces = Arc::new(MemoryWorkspaceStore::default());
        let lanes = Arc::new(MemoryLaneStore::sharing(workspaces.clone()));
        let tool = Arc::new(ScriptedCloneTool::default());
        let timeline = Arc::new(MemoryCloneGuardStore::default());
        let probe = Arc::new(ScriptedTargetProbe::default());
        let sink = Arc::new(RecordingSink::default());
        let mut core = Core::new(exposed_operations(), idempotency, sink.clone());
        core.register_tickets(
            tickets.clone(),
            projects.clone(),
            specs,
            Arc::new(MemoryTicketEvidence::default()),
        )
        .expect("the ticket operations register");
        core.register_workspaces(workspaces.clone(), projects.clone(), observer.clone())
            .expect("the workspace operations register");
        core.register_lanes(
            lanes.clone(),
            projects.clone(),
            workspaces.clone(),
            tickets.clone(),
        )
        .expect("the lane operations register");
        core.register_clones(
            tool.clone(),
            projects.clone(),
            workspaces.clone(),
            timeline.clone(),
            probe.clone(),
            observer,
        )
        .expect("the clone operations register");
        CloneHarness {
            projects,
            workspaces,
            tool,
            timeline,
            probe,
            sink,
            core,
        }
    }

    /// A harness whose git observer the test chooses, recording its
    /// outcomes in memory.
    pub(crate) fn clone_harness_with_observer(
        observer: Arc<dyn crate::workspace::WorkspaceGitObserver>,
    ) -> CloneHarness {
        clone_harness_over(Arc::new(MemoryIdempotencyStore::new()), observer)
    }

    /// A harness with a silent git observer: paths read as missing.
    pub(crate) fn clone_harness() -> CloneHarness {
        clone_harness_with_observer(Arc::new(
            crate::workspace::testing::ScriptedObserver::default(),
        ))
    }

    /// A harness whose command outcomes can never be recorded, with a
    /// silent git observer: every span refuses its commit, standing in
    /// for a database that fails the outcome write after the mutation
    /// itself applied.
    pub(crate) fn clone_harness_without_outcomes() -> CloneHarness {
        clone_harness_over(
            Arc::new(RefusingOutcomeStore),
            Arc::new(crate::workspace::testing::ScriptedObserver::default()),
        )
    }

    /// A harness whose observer reads `path` as a clean clone on
    /// `branch`, so a registered Workspace there reports that branch.
    pub(crate) fn observed_harness(path: &str, branch: &str) -> CloneHarness {
        use std::collections::HashMap;

        clone_harness_with_observer(Arc::new(crate::workspace::testing::ScriptedObserver {
            snapshots: HashMap::from([(
                path.to_owned(),
                crate::workspace::WorkspaceGitSnapshot {
                    present: true,
                    repository_identity: Some("identity".to_owned()),
                    checkout: Some(kanban_domain::WorkspaceCheckout::Branch(branch.to_owned())),
                    head: Some("abc123".to_owned()),
                    working_tree_clean: Some(true),
                    unique_unlanded_commits: Some(false),
                    tree: None,
                },
            )]),
        }))
    }
}

#[cfg(test)]
mod guarded_clone {
    use serde_json::{Value, json};

    use kanban_dto::ErrorCode;

    use super::testing::{
        CloneCall, clone_harness, clone_harness_without_outcomes, observed_harness,
    };
    use crate::clone::testing::CloneHarness;

    fn mutation(version: u64, key: &str) -> Value {
        json!({ "optimistic_version": version, "idempotency_key": key })
    }

    fn create(path: &str, branch: &str, key: &str) -> Value {
        json!({
            "mutation": mutation(0, key),
            "project_id": 1,
            "path": path,
            "branch": branch,
        })
    }

    fn create_in_project(project_id: u64, path: &str, branch: &str, key: &str) -> Value {
        json!({
            "mutation": mutation(0, key),
            "project_id": project_id,
            "path": path,
            "branch": branch,
        })
    }

    fn remove(workspace_id: u64, key: &str, version: u64) -> Value {
        json!({
            "mutation": mutation(version, key),
            "workspace_id": workspace_id,
        })
    }

    fn register_workspace(harness: &CloneHarness, path: &str, key: &str) -> Value {
        harness
            .core
            .command(
                "workspace.register",
                &json!({ "mutation": mutation(0, key), "project_id": 1, "path": path }),
            )
            .expect("the workspace registers")
    }

    fn register_and_observe(harness: &CloneHarness, path: &str, key: &str) -> Value {
        let workspace_id = register_workspace(harness, path, key)["id"]
            .as_u64()
            .expect("the identity is a number");
        harness
            .core
            .command(
                "workspace.observe",
                &json!({
                    "mutation": mutation(1, "observe-key"),
                    "workspace_id": workspace_id,
                }),
            )
            .expect("the observation applies")
    }

    #[test]
    fn created_clone_is_adopted_as_an_observed_workspace() {
        let harness = observed_harness("/workspaces/kanban.fleet-t34", "fleet/kan-t34");
        let payload = create("/workspaces/kanban.fleet-t34", "fleet/kan-t34", "adopt");
        let response = harness.core.command("clone.create", &payload).unwrap();
        assert_eq!(response["workspace_id"], 1);
        let (stored, rows) = harness.workspaces.snapshot();
        assert_eq!(stored.len(), 1);
        assert!(!stored[0].registration().is_seed());
        assert_eq!(
            stored[0].registration().path(),
            response["path"].as_str().unwrap()
        );
        assert_eq!(stored[0].observation().branch(), Some("fleet/kan-t34"));
        assert_eq!(
            stored[0].health(),
            kanban_domain::WorkspaceHealth::Available
        );
        assert!(rows.iter().any(|r| r.detail()["action"] == "registered"));
        assert!(
            rows.iter()
                .any(|r| r.detail()["action"] == "health_changed")
        );
        assert_eq!(
            harness.core.command("clone.create", &payload).unwrap(),
            response
        );
        assert_eq!(harness.workspaces.snapshot().0.len(), 1);
        assert_eq!(harness.tool.calls().len(), 1);
    }

    #[test]
    fn creating_invokes_the_fleet_skill_with_the_registered_repository() {
        let harness = clone_harness();

        let response = harness
            .core
            .command(
                "clone.create",
                &create("/workspaces/kanban.fleet-t34", "fleet/kan-t34", "key-1"),
            )
            .expect("the guarded create applies");

        assert_eq!(response["project_id"], json!(1));
        assert_eq!(response["path"], json!("/workspaces/kanban.fleet-t34"));
        assert_eq!(response["branch"], json!("fleet/kan-t34"));
        assert_eq!(
            harness.tool.calls(),
            vec![CloneCall::Add {
                source: "/repositories/kanban".to_owned(),
                path: "/workspaces/kanban.fleet-t34".to_owned(),
                branch: "fleet/kan-t34".to_owned(),
            }],
            "the wrapper hands the fleet skill the Project's registered repository, never a client-supplied source"
        );
    }

    #[test]
    fn creating_appends_the_invocation_and_announces_the_live_event() {
        let harness = clone_harness();

        harness
            .core
            .command(
                "clone.create",
                &create("/workspaces/kanban.fleet-t34", "fleet/kan-t34", "key-1"),
            )
            .expect("the guarded create applies");

        let rows = harness.timeline.rows();
        assert_eq!(rows.len(), 1, "one invocation row, nothing else");
        assert_eq!(rows[0].detail()["action"], json!("branch_clone_created"));
        assert_eq!(
            rows[0].detail()["path"],
            json!("/workspaces/kanban.fleet-t34")
        );
        assert_eq!(rows[0].detail()["branch"], json!("fleet/kan-t34"));
        assert_eq!(
            rows[0].detail()["source"],
            json!("/repositories/kanban"),
            "the durable record names the repository it cloned from"
        );
        assert_eq!(
            rows[0].entity().map(|entity| entity.kind),
            Some(kanban_dto::TimelineEntityKind::Project)
        );
        let events = harness
            .sink
            .events
            .lock()
            .expect("the sink lock is sound")
            .clone();
        assert_eq!(
            events.iter().map(|e| e.0.as_str()).collect::<Vec<_>>(),
            [
                "workspace.registered",
                "workspace.observed",
                "clone.created"
            ]
        );
        assert_eq!(events[2].1["path"], json!("/workspaces/kanban.fleet-t34"));
        assert_eq!(events[2].1["workspace_id"], 1);
    }

    #[test]
    fn removing_invokes_the_fleet_skill_on_the_workspace_path() {
        let harness = observed_harness("/workspaces/kanban.fleet-t31", "fleet/kan-t31");
        register_and_observe(&harness, "/workspaces/kanban.fleet-t31", "key-1");

        let response = harness
            .core
            .command("clone.remove", &remove(1, "key-2", 2))
            .expect("the guarded remove applies");

        assert_eq!(response["project_id"], json!(1));
        assert_eq!(response["workspace_id"], json!(1));
        assert_eq!(response["path"], json!("/workspaces/kanban.fleet-t31"));
        assert_eq!(
            response["branch"],
            json!("fleet/kan-t31"),
            "the record reports the branch the Workspace last observed"
        );
        assert_eq!(
            harness.tool.calls(),
            vec![CloneCall::Remove {
                path: "/workspaces/kanban.fleet-t31".to_owned(),
            }]
        );
    }

    #[test]
    fn removing_appends_the_invocation_on_the_workspace_timeline() {
        let harness = observed_harness("/workspaces/kanban.fleet-t31", "fleet/kan-t31");
        register_and_observe(&harness, "/workspaces/kanban.fleet-t31", "key-1");

        harness
            .core
            .command("clone.remove", &remove(1, "key-2", 2))
            .expect("the guarded remove applies");

        // The invocation row lands through the Workspace store, inside
        // the command's span, so it commits with the mutation it
        // records rather than beside it.
        let (_, rows) = harness.workspaces.snapshot();
        let removal: Vec<_> = rows
            .iter()
            .filter(|row| row.detail().get("action") == Some(&json!("branch_clone_removed")))
            .collect();
        assert_eq!(removal.len(), 1, "one invocation row, nothing else");
        assert_eq!(removal[0].detail()["workspace_id"], json!(1));
        assert_eq!(
            removal[0].detail()["path"],
            json!("/workspaces/kanban.fleet-t31")
        );
        assert_eq!(
            removal[0].entity().map(|entity| entity.kind),
            Some(kanban_dto::TimelineEntityKind::Workspace)
        );
    }

    #[test]
    fn removal_marks_the_workspace_missing_in_the_same_span() {
        let harness = observed_harness("/workspaces/kanban.fleet-t31", "fleet/kan-t31");
        register_and_observe(&harness, "/workspaces/kanban.fleet-t31", "key-1");

        harness
            .core
            .command("clone.remove", &remove(1, "key-2", 2))
            .expect("the guarded remove applies");

        let (stored, _) = harness.workspaces.snapshot();
        assert_eq!(
            stored[0].health(),
            kanban_domain::WorkspaceHealth::Missing,
            "a removed clone is reported missing at once, not at the next observation"
        );
    }

    #[test]
    fn removal_clears_the_stale_git_facts() {
        let harness = observed_harness("/workspaces/kanban.fleet-t31", "fleet/kan-t31");
        register_and_observe(&harness, "/workspaces/kanban.fleet-t31", "key-1");

        let response = harness
            .core
            .command("clone.remove", &remove(1, "key-2", 2))
            .expect("the guarded remove applies");

        assert_eq!(
            response["branch"],
            json!("fleet/kan-t31"),
            "the record still answers with the branch the Workspace last observed"
        );
        let (stored, _) = harness.workspaces.snapshot();
        let observation = stored[0].observation();
        assert_eq!(observation.repository_identity(), None);
        assert_eq!(observation.checkout(), None);
        assert_eq!(observation.branch(), None);
        assert_eq!(observation.head(), None);
        assert_eq!(observation.working_tree_clean(), None);
        assert_eq!(observation.unique_unlanded_commits(), None);
    }

    #[test]
    fn removal_bumps_the_optimistic_version() {
        let harness = observed_harness("/workspaces/kanban.fleet-t31", "fleet/kan-t31");
        register_and_observe(&harness, "/workspaces/kanban.fleet-t31", "key-1");

        harness
            .core
            .command("clone.remove", &remove(1, "key-2", 2))
            .expect("the guarded remove applies");

        let (stored, _) = harness.workspaces.snapshot();
        assert_eq!(stored[0].version(), 3, "the removal bumps the version");
        let refused = harness
            .core
            .command("clone.remove", &remove(1, "key-3", 2))
            .expect_err("the pre-removal version is spent");
        assert_eq!(refused.code, ErrorCode::StaleVersion);
        assert_eq!(refused.current_version, Some(3));
    }

    #[test]
    fn removal_preserves_the_workspace_record() {
        let harness = observed_harness("/workspaces/kanban.fleet-t31", "fleet/kan-t31");
        register_and_observe(&harness, "/workspaces/kanban.fleet-t31", "key-1");

        harness
            .core
            .command("clone.remove", &remove(1, "key-2", 2))
            .expect("the guarded remove applies");

        let (stored, _) = harness.workspaces.snapshot();
        assert_eq!(
            stored.len(),
            1,
            "the Workspace record is never deleted (DR-LW-11)"
        );
        assert_eq!(stored[0].id().value(), 1);
        assert!(!stored[0].is_retired(), "removal retires nothing");
    }

    #[test]
    fn removal_never_retires_and_retirement_stays_a_separate_command() {
        let harness = observed_harness("/workspaces/kanban.fleet-t31", "fleet/kan-t31");
        register_and_observe(&harness, "/workspaces/kanban.fleet-t31", "key-1");

        harness
            .core
            .command("clone.remove", &remove(1, "key-2", 2))
            .expect("the guarded remove applies");
        let (stored, _) = harness.workspaces.snapshot();
        assert_eq!(
            stored[0].health(),
            kanban_domain::WorkspaceHealth::Missing,
            "removal reports the clone gone, not the Workspace ended"
        );

        let retired = harness
            .core
            .command(
                "workspace.retire",
                &json!({
                    "mutation": mutation(3, "key-4"),
                    "workspace_id": 1,
                }),
            )
            .expect("retirement remains the operator's own explicit action");

        assert_eq!(retired["health"], json!("retired"));
        let (stored, _) = harness.workspaces.snapshot();
        assert!(stored[0].is_retired());
    }

    #[test]
    fn removing_a_retired_workspaces_clone_keeps_it_retired() {
        let harness = observed_harness("/workspaces/kanban.fleet-t31", "fleet/kan-t31");
        register_and_observe(&harness, "/workspaces/kanban.fleet-t31", "key-1");
        harness
            .core
            .command(
                "workspace.retire",
                &json!({ "mutation": mutation(2, "key-2"), "workspace_id": 1 }),
            )
            .expect("the retirement applies");

        harness
            .core
            .command("clone.remove", &remove(1, "key-3", 3))
            .expect("the guarded remove applies");

        let (stored, _) = harness.workspaces.snapshot();
        assert!(
            stored[0].is_retired(),
            "a retired record stays retired through its clone's removal"
        );
        assert_eq!(stored[0].health(), kanban_domain::WorkspaceHealth::Retired);
        assert_eq!(
            stored[0].observation().branch(),
            None,
            "the gone checkout still leaves no stale branch behind"
        );
    }

    #[test]
    fn after_removal_reuse_sees_no_live_checkout() {
        let harness = observed_harness("/workspaces/kanban.fleet-t31", "fleet/kan-t31");
        register_and_observe(&harness, "/workspaces/kanban.fleet-t31", "key-1");

        harness
            .core
            .command("clone.remove", &remove(1, "key-2", 2))
            .expect("the guarded remove applies");

        let listing = harness
            .core
            .query("workspace.list", &json!({ "project_id": 1 }))
            .expect("the listing serves");
        assert_eq!(listing["workspaces"][0]["health"], json!("missing"));
        assert_eq!(
            listing["workspaces"][0]["observation"]["branch"],
            json!(null)
        );
        assert_eq!(
            listing["workspaces"][0]["reuse"],
            json!({
                "reusable": false,
                "clean": false,
                "unassigned": true,
                "free_of_unlanded_commits": false,
            }),
            "a gone checkout is not reuse capacity, whatever it last observed"
        );
    }

    #[test]
    fn after_removal_the_freed_branch_conflicts_with_nothing() {
        let harness = observed_harness("/workspaces/kanban.fleet-t31", "fleet/kan-t31");
        register_and_observe(&harness, "/workspaces/kanban.fleet-t31", "key-1");

        harness
            .core
            .command("clone.remove", &remove(1, "key-2", 2))
            .expect("the guarded remove applies");

        let response = harness
            .core
            .command(
                "clone.create",
                &create("/workspaces/kanban.fleet-t34", "fleet/kan-t31", "key-3"),
            )
            .expect("the branch left with the deleted directory");

        assert_eq!(response["branch"], json!("fleet/kan-t31"));
        assert_eq!(
            harness.tool.calls(),
            vec![
                CloneCall::Remove {
                    path: "/workspaces/kanban.fleet-t31".to_owned(),
                },
                CloneCall::Add {
                    source: "/repositories/kanban".to_owned(),
                    path: "/workspaces/kanban.fleet-t34".to_owned(),
                    branch: "fleet/kan-t31".to_owned(),
                },
            ],
            "the create was invoked, not refused on stale facts"
        );
    }

    /// KAN-T121-AC3: an internal tool failure is a tool failure — it
    /// must not pose as an invalid request, and the durable row must
    /// agree with the caller's error about what happened.
    #[test]
    fn an_internal_tool_failure_is_not_mapped_as_a_refusal() {
        let harness = clone_harness();
        harness
            .tool
            .outcomes
            .lock()
            .expect("the script lock is sound")
            .push(Err(kanban_dto::ApiError::internal(
                "the fleet clone skill `git bc-add` failed: fatal: could not read from remote repository",
            )));

        let error = harness
            .core
            .command(
                "clone.create",
                &create("/workspaces/kanban.fleet-t34", "fleet/kan-t34", "key-1"),
            )
            .expect_err("the failed invocation refuses the command");

        assert_eq!(
            error.code,
            ErrorCode::Internal,
            "a tool failure must never surface as invalid_request"
        );
        assert!(
            error
                .message
                .contains("could not read from remote repository"),
            "the sanitised failure text survives the wrapping: {}",
            error.message
        );
        assert_eq!(harness.tool.calls().len(), 1, "the skill was invoked");
        let rows = harness.timeline.rows();
        let failure = rows
            .iter()
            .find(|row| row.detail()["action"] == json!("clone_create_failed"))
            .expect("the failed invocation still records");
        assert_eq!(failure.detail()["reason"], json!("fleet_tool_failed"));
        assert!(
            failure.detail()["error"]
                .as_str()
                .expect("the error text is recorded")
                .contains("could not read from remote repository"),
            "the durable row carries the sanitised failure"
        );
    }

    /// KAN-T121-AC3: the fleet skill's own refusal is the caller's
    /// refusal, and both surfaces — the caller's error and the durable
    /// row — classify it the same way.
    #[test]
    fn a_refused_invocation_classifies_the_caller_on_both_surfaces() {
        let harness = clone_harness();
        harness
            .tool
            .outcomes
            .lock()
            .expect("the script lock is sound")
            .push(Err(kanban_dto::ApiError::invalid_request(
                "the fleet clone skill `git bc-rm` refused: refusing to remove the clone holding unpushed work",
            )));

        let error = harness
            .core
            .command(
                "clone.create",
                &create("/workspaces/kanban.fleet-t34", "fleet/kan-t34", "key-1"),
            )
            .expect_err("the refused invocation refuses the command");

        assert_eq!(error.code, ErrorCode::InvalidRequest);
        assert_eq!(harness.tool.calls().len(), 1, "the skill was invoked");
        let rows = harness.timeline.rows();
        let failure = rows
            .iter()
            .find(|row| row.detail()["reason"] == json!("fleet_tool_refused"))
            .expect("the refused invocation still records");
        assert_eq!(
            failure.detail()["error"],
            json!(
                "the fleet clone skill `git bc-rm` refused: refusing to remove the clone holding unpushed work"
            ),
            "the durable row carries the refusal text verbatim"
        );
    }

    /// KAN-T128-AC1: a skill failure after invocation is the truth the
    /// timeline must tell as a pair — the invocation, then the failure
    /// it explains — never as a refusal, which reads as though nothing
    /// was ever invoked.
    #[test]
    fn a_failed_invocation_records_the_invocation_then_the_failure() {
        let harness = clone_harness();
        harness
            .tool
            .outcomes
            .lock()
            .expect("the script lock is sound")
            .push(Err(kanban_dto::ApiError::internal(
                "the fleet clone skill `git bc-add` failed: fatal: could not read from remote repository",
            )));

        let error = harness
            .core
            .command(
                "clone.create",
                &create("/workspaces/kanban.fleet-t34", "fleet/kan-t34", "key-1"),
            )
            .expect_err("the failed invocation refuses the command");

        assert_eq!(error.code, ErrorCode::Internal);
        assert_eq!(harness.tool.calls().len(), 1, "the skill was invoked");
        let rows = harness.timeline.rows();
        let actions: Vec<_> = rows
            .iter()
            .map(|row| row.detail()["action"].clone())
            .collect();
        assert_eq!(
            actions,
            vec![json!("clone_create_invoked"), json!("clone_create_failed")],
            "the invocation lands first, the failure it explains second: {rows:?}"
        );
        assert_eq!(
            rows[0].detail()["path"],
            json!("/workspaces/kanban.fleet-t34")
        );
        assert_eq!(rows[0].detail()["branch"], json!("fleet/kan-t34"));
        assert_eq!(
            rows[0].detail()["source"],
            json!("/repositories/kanban"),
            "the invocation row names the repository the skill was handed"
        );
        assert_eq!(rows[1].detail()["reason"], json!("fleet_tool_failed"));
    }

    /// KAN-T128-AC1: the invoked-then-failed pair is the remove
    /// command's truth too, and each row keeps the Workspace it was
    /// about.
    #[test]
    fn a_failed_removal_records_the_invocation_then_the_failure() {
        let harness = observed_harness("/workspaces/kanban.fleet-t31", "fleet/kan-t31");
        register_and_observe(&harness, "/workspaces/kanban.fleet-t31", "key-1");
        harness
            .tool
            .outcomes
            .lock()
            .expect("the script lock is sound")
            .push(Err(kanban_dto::ApiError::internal(
                "the fleet clone skill `git bc-rm` failed: the clone holds unique commits",
            )));

        let error = harness
            .core
            .command("clone.remove", &remove(1, "key-2", 2))
            .expect_err("the failed invocation refuses the command");

        assert_eq!(error.code, ErrorCode::Internal);
        assert_eq!(harness.tool.calls().len(), 1, "the skill was invoked");
        let rows = harness.timeline.rows();
        let actions: Vec<_> = rows
            .iter()
            .map(|row| row.detail()["action"].clone())
            .collect();
        assert_eq!(
            actions,
            vec![json!("clone_remove_invoked"), json!("clone_remove_failed")],
            "the invocation lands first, the failure it explains second: {rows:?}"
        );
        assert_eq!(rows[0].detail()["workspace_id"], json!(1));
        assert_eq!(
            rows[0].detail()["path"],
            json!("/workspaces/kanban.fleet-t31")
        );
        assert_eq!(rows[1].detail()["reason"], json!("fleet_tool_failed"));
        let (stored, _) = harness.workspaces.snapshot();
        assert_eq!(stored.len(), 1, "nothing was removed");
    }

    /// KAN-T128-AC1: a storage failure after a successful skill must
    /// not erase the invocation. The creation row cannot land, so the
    /// command fails — but the invocation row, written in its own span
    /// once the failed mutation has rolled back, remains as the
    /// evidence that the skill ran.
    #[test]
    fn a_storage_failure_after_a_successful_create_keeps_the_invocation() {
        let harness = clone_harness();
        harness
            .timeline
            .outcomes
            .lock()
            .expect("the script lock is sound")
            .push(Err(kanban_dto::ApiError::internal(
                "the timeline row could not be written",
            )));

        let error = harness
            .core
            .command(
                "clone.create",
                &create("/workspaces/kanban.fleet-t34", "fleet/kan-t34", "key-1"),
            )
            .expect_err("the unrecordable creation fails the command");

        assert_eq!(error.code, ErrorCode::Internal);
        assert_eq!(
            harness.tool.calls().len(),
            1,
            "the skill ran and succeeded before storage failed"
        );
        let rows = harness.timeline.rows();
        let actions: Vec<_> = rows
            .iter()
            .map(|row| row.detail()["action"].clone())
            .collect();
        assert_eq!(
            actions,
            vec![
                json!("clone_create_invoked"),
                json!("clone_adoption_failed")
            ],
            "the invocation evidence remains, and no creation row lands: {rows:?}"
        );
        assert_eq!(
            rows[0].detail()["path"],
            json!("/workspaces/kanban.fleet-t34")
        );
        assert_eq!(rows[0].detail()["branch"], json!("fleet/kan-t34"));
    }

    /// KAN-T128-AC1: the remove side owes the same survival — the
    /// removal's own persistence fails, and the invocation row remains
    /// as the evidence that the skill ran.
    #[test]
    fn a_storage_failure_after_a_successful_removal_keeps_the_invocation() {
        let harness = observed_harness("/workspaces/kanban.fleet-t31", "fleet/kan-t31");
        register_and_observe(&harness, "/workspaces/kanban.fleet-t31", "key-1");
        harness
            .workspaces
            .save_outcomes
            .lock()
            .expect("the script lock is sound")
            .push(Err(kanban_dto::ApiError::internal(
                "the workspace row could not be written",
            )));

        let error = harness
            .core
            .command("clone.remove", &remove(1, "key-2", 2))
            .expect_err("the unrecordable removal fails the command");

        assert_eq!(error.code, ErrorCode::Internal);
        assert_eq!(
            harness.tool.calls().len(),
            1,
            "the skill ran and succeeded before storage failed"
        );
        let rows = harness.timeline.rows();
        let actions: Vec<_> = rows
            .iter()
            .map(|row| row.detail()["action"].clone())
            .collect();
        assert_eq!(
            actions,
            vec![json!("clone_remove_invoked")],
            "the invocation evidence remains, and no removal row lands: {rows:?}"
        );
        assert_eq!(rows[0].detail()["workspace_id"], json!(1));
    }

    /// KAN-T128-AC1: the outcome row is the last write a landed
    /// command owes, and it can fail too. A create whose skill ran and
    /// whose creation row appended in its span still owes its
    /// invocation evidence when the outcome cannot be recorded: the
    /// row deferred to the discard must land once the failed span is
    /// gone. The in-memory timeline keeps the creation row — only the
    /// durable span could roll it back — so the guarantee under proof
    /// is the invocation row's presence, not the creation row's
    /// absence.
    #[test]
    fn an_unrecordable_outcome_after_a_successful_create_keeps_the_invocation() {
        let harness = clone_harness_without_outcomes();

        let error = harness
            .core
            .command(
                "clone.create",
                &create("/workspaces/kanban.fleet-t34", "fleet/kan-t34", "key-1"),
            )
            .expect_err("a command whose outcome cannot be recorded is not a success");

        assert_eq!(error.code, ErrorCode::Internal);
        assert_eq!(
            harness.tool.calls().len(),
            1,
            "the skill ran and succeeded before the outcome failed"
        );
        let rows = harness.timeline.rows();
        let invocation = rows
            .iter()
            .find(|row| row.detail()["action"] == json!("clone_create_invoked"))
            .expect("the invocation evidence survives the lost outcome");
        assert_eq!(
            invocation.detail()["path"],
            json!("/workspaces/kanban.fleet-t34")
        );
        assert_eq!(invocation.detail()["branch"], json!("fleet/kan-t34"));
        assert_eq!(
            invocation.detail()["source"],
            json!("/repositories/kanban"),
            "the invocation row names the repository the skill was handed"
        );
    }

    #[test]
    fn creating_refuses_an_unknown_project() {
        let harness = clone_harness();

        let error = harness
            .core
            .command(
                "clone.create",
                &create_in_project(9, "/workspaces/kanban.fleet-t34", "fleet/kan-t34", "key-1"),
            )
            .expect_err("the unknown Project is refused");

        assert_eq!(error.code, ErrorCode::NotFound);
        assert!(
            harness.tool.calls().is_empty(),
            "nothing is invoked for an unknown Project"
        );
        assert!(
            harness.timeline.rows().is_empty(),
            "no timeline row lands for an unknown Project"
        );
    }

    #[test]
    fn removing_an_unknown_workspace_is_not_found() {
        let harness = clone_harness();

        let error = harness
            .core
            .command("clone.remove", &remove(9, "key-1", 1))
            .expect_err("the unknown Workspace is refused");

        assert_eq!(error.code, ErrorCode::NotFound);
        assert!(harness.tool.calls().is_empty());
        assert!(harness.timeline.rows().is_empty());
    }

    #[test]
    fn creating_refuses_an_archived_project() {
        let harness = clone_harness();
        harness.projects.seed(kanban_domain::Project::restore(
            kanban_domain::ProjectId::new(2),
            kanban_domain::ProjectRegistration::new(
                "OLD",
                "Retired work",
                "/repositories/old",
                "/workspaces/old.seed",
                "main",
                "old.seed",
                Some("old-main"),
                None,
            )
            .expect("the fixture registration validates"),
            kanban_domain::ProjectState::Archived,
            kanban_domain::ProjectCounters::zeroed(),
            1,
        ));

        let error = harness
            .core
            .command(
                "clone.create",
                &create_in_project(2, "/workspaces/old.fleet", "fleet/old", "key-1"),
            )
            .expect_err("the archived Project is refused");

        assert_eq!(error.code, ErrorCode::InvalidRequest);
        assert!(error.message.contains("archived"));
        assert!(
            harness.tool.calls().is_empty(),
            "an archived Project invokes nothing"
        );
        // KAN-T128-AC2: the refusal is durable evidence, not only an
        // error that vanishes with its caller.
        let rows = harness.timeline.rows();
        assert_eq!(rows.len(), 1, "the archived refusal records");
        assert_eq!(rows[0].detail()["action"], json!("clone_create_refused"));
        assert_eq!(rows[0].detail()["reason"], json!("project_archived"));
        assert_eq!(rows[0].detail()["path"], json!("/workspaces/old.fleet"));
        assert_eq!(rows[0].detail()["branch"], json!("fleet/old"));
    }

    #[test]
    fn removing_refuses_an_archived_project() {
        let harness = observed_harness("/workspaces/kanban.fleet-t31", "fleet/kan-t31");
        register_and_observe(&harness, "/workspaces/kanban.fleet-t31", "key-1");
        // Archive the Project the Workspace belongs to, keeping its
        // identity, so the refusal is the archive rule alone.
        harness.projects.replace(kanban_domain::Project::restore(
            kanban_domain::ProjectId::new(1),
            kanban_domain::ProjectRegistration::new(
                "CORE",
                "Control plane",
                "/repositories/kanban",
                "/workspaces/kanban.seed",
                "main",
                "kanban.seed",
                Some("kanban-main"),
                None,
            )
            .expect("the fixture registration validates"),
            kanban_domain::ProjectState::Archived,
            kanban_domain::ProjectCounters::zeroed(),
            2,
        ));

        let error = harness
            .core
            .command("clone.remove", &remove(1, "key-2", 2))
            .expect_err("the archived Project is refused");

        assert_eq!(error.code, ErrorCode::InvalidRequest);
        assert!(error.message.contains("archived"));
        assert!(
            harness.tool.calls().is_empty(),
            "an archived Project invokes nothing"
        );
        // KAN-T128-AC2: the refusal records on the Workspace it
        // protected, and invokes nothing.
        let rows = harness.timeline.rows();
        assert_eq!(rows.len(), 1, "the archived refusal records");
        assert_eq!(rows[0].detail()["action"], json!("clone_remove_refused"));
        assert_eq!(rows[0].detail()["reason"], json!("project_archived"));
        assert_eq!(rows[0].detail()["workspace_id"], json!(1));
        assert_eq!(
            rows[0].entity().map(|entity| entity.kind),
            Some(kanban_dto::TimelineEntityKind::Workspace),
            "the refusal row is about the Workspace that was protected"
        );
    }

    /// KAN-T128-AC2: an archived refusal whose row cannot land stays
    /// observable anyway — the refusal still reaches its caller, the
    /// skill still never runs, and the failed write is reported rather
    /// than swallowed silently.
    #[test]
    fn an_archived_refusal_stays_observable_when_its_row_cannot_land() {
        let harness = clone_harness();
        harness.projects.seed(kanban_domain::Project::restore(
            kanban_domain::ProjectId::new(2),
            kanban_domain::ProjectRegistration::new(
                "OLD",
                "Retired work",
                "/repositories/old",
                "/workspaces/old.seed",
                "main",
                "old.seed",
                Some("old-main"),
                None,
            )
            .expect("the fixture registration validates"),
            kanban_domain::ProjectState::Archived,
            kanban_domain::ProjectCounters::zeroed(),
            1,
        ));
        harness
            .timeline
            .outcomes
            .lock()
            .expect("the script lock is sound")
            .push(Err(kanban_dto::ApiError::internal(
                "the timeline row could not be written",
            )));

        let error = harness
            .core
            .command(
                "clone.create",
                &create_in_project(2, "/workspaces/old.fleet", "fleet/old", "key-1"),
            )
            .expect_err("the archived Project is still refused");

        assert_eq!(
            error.code,
            ErrorCode::InvalidRequest,
            "the lost row never masks the refusal: {}",
            error.message
        );
        assert!(
            error.message.contains("archived"),
            "the refusal itself stays observable to its caller: {}",
            error.message
        );
        assert!(
            harness.tool.calls().is_empty(),
            "a lost refusal row still invokes nothing"
        );
        assert!(
            harness
                .timeline
                .outcomes
                .lock()
                .expect("the script lock is sound")
                .is_empty(),
            "the refusal row was written and lost, never skipped"
        );
        assert!(
            harness.timeline.rows().is_empty(),
            "the lost row landed nowhere"
        );
    }

    #[test]
    fn removing_with_a_stale_workspace_version_is_rejected() {
        let harness = observed_harness("/workspaces/kanban.fleet-t31", "fleet/kan-t31");
        register_and_observe(&harness, "/workspaces/kanban.fleet-t31", "key-1");

        let error = harness
            .core
            .command("clone.remove", &remove(1, "key-2", 1))
            .expect_err("the stale version is refused");

        assert_eq!(error.code, ErrorCode::StaleVersion);
        assert_eq!(error.current_version, Some(2));
        assert!(harness.tool.calls().is_empty());
    }
}

#[cfg(test)]
mod clone_conflicts {
    use serde_json::{Value, json};

    use kanban_dto::ErrorCode;

    use super::testing::{clone_harness, observed_harness};

    fn mutation(version: u64, key: &str) -> Value {
        json!({ "optimistic_version": version, "idempotency_key": key })
    }

    fn create(path: &str, branch: &str, key: &str) -> Value {
        json!({
            "mutation": mutation(0, key),
            "project_id": 1,
            "path": path,
            "branch": branch,
        })
    }

    fn remove(workspace_id: u64, key: &str, version: u64) -> Value {
        json!({
            "mutation": mutation(version, key),
            "workspace_id": workspace_id,
        })
    }

    #[test]
    fn creating_refuses_the_declared_seed_path_before_any_invocation() {
        let harness = clone_harness();

        let error = harness
            .core
            .command(
                "clone.create",
                &create("/workspaces/kanban.seed", "fleet/kan-t34", "key-1"),
            )
            .expect_err("the Seed path is refused");

        assert_eq!(error.code, ErrorCode::InvalidRequest);
        assert!(
            error.message.contains("/workspaces/kanban.seed"),
            "the refusal names the path: {}",
            error.message
        );
        assert!(
            error.message.contains("Seed"),
            "the refusal names the rule: {}",
            error.message
        );
        assert!(
            harness.tool.calls().is_empty(),
            "the conflict is refused before anything is invoked"
        );
        let rows = harness.timeline.rows();
        assert_eq!(rows.len(), 1, "the refusal is recorded");
        assert_eq!(rows[0].detail()["action"], json!("clone_create_refused"));
        assert_eq!(rows[0].detail()["reason"], json!("seed_path"));
        assert_eq!(rows[0].detail()["path"], json!("/workspaces/kanban.seed"));
    }

    #[test]
    fn creating_refuses_an_equivalent_spelling_of_the_seed_path() {
        let harness = clone_harness();

        let error = harness
            .core
            .command(
                "clone.create",
                &create("/workspaces/kanban.seed/", "fleet/kan-t34", "key-1"),
            )
            .expect_err("a trailing separator still names the Seed path");

        assert_eq!(error.code, ErrorCode::InvalidRequest);
        assert!(
            error.message.contains("Seed"),
            "the refusal names the rule: {}",
            error.message
        );
        assert!(
            harness.tool.calls().is_empty(),
            "the conflict is refused before anything is invoked"
        );
        let rows = harness.timeline.rows();
        assert_eq!(rows.len(), 1, "the refusal is recorded");
        assert_eq!(rows[0].detail()["action"], json!("clone_create_refused"));
        assert_eq!(rows[0].detail()["reason"], json!("seed_path"));
        assert_eq!(
            rows[0].detail()["path"],
            json!("/workspaces/kanban.seed/"),
            "the row records the spelling that was asked for"
        );
    }

    #[test]
    fn creating_refuses_a_registered_workspace_path_and_names_the_holder() {
        let harness = clone_harness();
        harness
            .core
            .command(
                "workspace.register",
                &json!({
                    "mutation": mutation(0, "key-1"),
                    "project_id": 1,
                    "path": "/workspaces/kanban.fleet-t31",
                }),
            )
            .expect("the workspace registers");

        let error = harness
            .core
            .command(
                "clone.create",
                &create("/workspaces/kanban.fleet-t31", "fleet/kan-t34", "key-2"),
            )
            .expect_err("the taken path is refused");

        assert_eq!(error.code, ErrorCode::InvalidRequest);
        assert!(
            error.message.contains("already registered as Workspace 1"),
            "the refusal names the holder: {}",
            error.message
        );
        assert!(harness.tool.calls().is_empty());
        let rows = harness.timeline.rows();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].detail()["reason"], json!("path_taken"));
        assert_eq!(rows[0].detail()["workspace_id"], json!(1));
    }

    #[test]
    fn creating_refuses_a_branch_another_workspace_holds() {
        let harness = observed_harness("/workspaces/kanban.fleet-t31", "fleet/kan-t31");
        harness
            .core
            .command(
                "workspace.register",
                &json!({
                    "mutation": mutation(0, "key-1"),
                    "project_id": 1,
                    "path": "/workspaces/kanban.fleet-t31",
                }),
            )
            .expect("the workspace registers");
        harness
            .core
            .command(
                "workspace.observe",
                &json!({ "mutation": mutation(1, "key-2"), "workspace_id": 1 }),
            )
            .expect("the observation applies");

        let error = harness
            .core
            .command(
                "clone.create",
                &create("/workspaces/kanban.fleet-t34", "fleet/kan-t31", "key-3"),
            )
            .expect_err("the held branch is refused");

        assert_eq!(error.code, ErrorCode::InvalidRequest);
        assert!(
            error.message.contains("already checked out"),
            "the refusal names the branch and its holder: {}",
            error.message
        );
        assert!(harness.tool.calls().is_empty());
        let rows = harness.timeline.rows();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].detail()["reason"], json!("branch_checked_out"));
        assert_eq!(rows[0].detail()["branch"], json!("fleet/kan-t31"));
    }

    #[test]
    fn removing_refuses_the_seed_workspace() {
        let harness = clone_harness();
        harness
            .core
            .command(
                "workspace.register",
                &json!({
                    "mutation": mutation(0, "key-1"),
                    "project_id": 1,
                    "path": "/workspaces/kanban.seed",
                }),
            )
            .expect("the Seed workspace registers");

        let error = harness
            .core
            .command("clone.remove", &remove(1, "key-2", 1))
            .expect_err("the Seed is never a branch clone");

        assert_eq!(error.code, ErrorCode::InvalidRequest);
        assert!(
            error.message.contains("Seed Workspace"),
            "the refusal names the rule: {}",
            error.message
        );
        assert!(harness.tool.calls().is_empty());
        let rows = harness.timeline.rows();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].detail()["action"], json!("clone_remove_refused"));
        assert_eq!(rows[0].detail()["reason"], json!("seed_workspace"));
        assert_eq!(
            rows[0].entity().map(|entity| entity.kind),
            Some(kanban_dto::TimelineEntityKind::Workspace),
            "the refusal row is about the Workspace that was protected"
        );
        let (stored, _) = harness.workspaces.snapshot();
        assert_eq!(stored.len(), 1, "the Seed record survives the refusal");
    }

    #[test]
    fn removing_refuses_a_workspace_a_lane_claims() {
        let harness = observed_harness("/workspaces/kanban.fleet-t31", "fleet/kan-t31");
        harness
            .core
            .command(
                "workspace.register",
                &json!({
                    "mutation": mutation(0, "key-1"),
                    "project_id": 1,
                    "path": "/workspaces/kanban.fleet-t31",
                }),
            )
            .expect("the workspace registers");
        harness
            .core
            .command(
                "workspace.observe",
                &json!({ "mutation": mutation(1, "key-2"), "workspace_id": 1 }),
            )
            .expect("the observation applies");
        harness
            .core
            .command(
                "lane.create",
                &json!({ "mutation": mutation(0, "key-3"), "project_id": 1 }),
            )
            .expect("the lane creates");
        harness
            .core
            .command(
                "lane.workspace.assign",
                &json!({
                    "mutation": mutation(1, "key-4"),
                    "lane_id": 1,
                    "workspace_id": 1,
                }),
            )
            .expect("the Lane claims the Workspace");

        let error = harness
            .core
            .command("clone.remove", &remove(1, "key-5", 3))
            .expect_err("a claimed Workspace is never removed");

        assert_eq!(error.code, ErrorCode::InvalidRequest);
        assert!(
            error.message.contains("assigned to Lane 1"),
            "the refusal names the Lane: {}",
            error.message
        );
        assert!(harness.tool.calls().is_empty());
        let rows = harness.timeline.rows();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].detail()["reason"], json!("lane_assigned"));
        assert_eq!(rows[0].detail()["lane_id"], json!(1));
        let (stored, _) = harness.workspaces.snapshot();
        assert_eq!(
            stored[0].lane_id(),
            Some(1),
            "the claim survives the refused removal"
        );
    }

    #[test]
    fn creating_refuses_an_existing_unregistered_target_before_invocation() {
        let harness = clone_harness();
        harness
            .probe
            .occupied
            .lock()
            .expect("the probe lock is sound")
            .push("/workspaces/kanban.fleet-t34".to_owned());

        let error = harness
            .core
            .command(
                "clone.create",
                &create("/workspaces/kanban.fleet-t34", "fleet/kan-t34", "key-1"),
            )
            .expect_err("an occupied target is refused even when no Workspace records it");

        assert_eq!(error.code, ErrorCode::InvalidRequest);
        assert!(
            error.message.contains("/workspaces/kanban.fleet-t34"),
            "the refusal names the target: {}",
            error.message
        );
        assert!(
            error.message.contains("registered to no Workspace"),
            "the refusal names the rule: {}",
            error.message
        );
        assert!(
            harness.tool.calls().is_empty(),
            "the occupied target is refused before anything is invoked"
        );
        let rows = harness.timeline.rows();
        assert_eq!(rows.len(), 1, "the refusal is recorded");
        assert_eq!(rows[0].detail()["action"], json!("clone_create_refused"));
        assert_eq!(rows[0].detail()["reason"], json!("target_exists"));
        assert_eq!(
            rows[0].detail()["path"],
            json!("/workspaces/kanban.fleet-t34")
        );
    }

    #[test]
    fn a_refused_existing_target_records_no_creation_and_announces_nothing() {
        let harness = clone_harness();
        harness
            .probe
            .occupied
            .lock()
            .expect("the probe lock is sound")
            .push("/workspaces/kanban.fleet-t34".to_owned());

        let error = harness
            .core
            .command(
                "clone.create",
                &create("/workspaces/kanban.fleet-t34", "fleet/kan-t34", "key-1"),
            )
            .expect_err("the occupied target is refused");

        assert_eq!(error.code, ErrorCode::InvalidRequest);
        let rows = harness.timeline.rows();
        assert!(
            rows.iter()
                .all(|row| row.detail()["action"] != json!("branch_clone_created")),
            "no successful creation row lands for a refused target: {rows:?}"
        );
        let events = harness
            .sink
            .events
            .lock()
            .expect("the sink lock is sound")
            .clone();
        assert!(
            events.iter().all(|(name, _)| name != "clone.created"),
            "a refused target announces no clone.created live event: {events:?}"
        );
    }

    #[test]
    fn an_occupied_registered_path_still_names_its_holder() {
        let harness = clone_harness();
        harness
            .core
            .command(
                "workspace.register",
                &json!({
                    "mutation": mutation(0, "key-1"),
                    "project_id": 1,
                    "path": "/workspaces/kanban.fleet-t31",
                }),
            )
            .expect("the workspace registers");
        harness
            .probe
            .occupied
            .lock()
            .expect("the probe lock is sound")
            .push("/workspaces/kanban.fleet-t31".to_owned());

        let error = harness
            .core
            .command(
                "clone.create",
                &create("/workspaces/kanban.fleet-t31", "fleet/kan-t34", "key-2"),
            )
            .expect_err("the taken path is refused by its holder first");

        assert_eq!(error.code, ErrorCode::InvalidRequest);
        assert!(
            error.message.contains("already registered as Workspace 1"),
            "the refusal names the holder, not the bare existence: {}",
            error.message
        );
        assert!(
            harness.tool.calls().is_empty(),
            "the conflict is refused before anything is invoked"
        );
        let rows = harness.timeline.rows();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].detail()["reason"], json!("path_taken"));
        assert_eq!(rows[0].detail()["workspace_id"], json!(1));
    }

    #[test]
    fn blank_targets_are_refused_without_invoking_or_recording() {
        let harness = clone_harness();

        let blank_path = harness
            .core
            .command("clone.create", &create("   ", "fleet/kan-t34", "key-1"))
            .expect_err("a blank path is refused");
        let blank_branch = harness
            .core
            .command(
                "clone.create",
                &create("/workspaces/kanban.fleet-t34", " ", "key-2"),
            )
            .expect_err("a blank branch is refused");

        assert_eq!(blank_path.code, ErrorCode::InvalidRequest);
        assert_eq!(blank_branch.code, ErrorCode::InvalidRequest);
        assert!(
            harness.tool.calls().is_empty(),
            "payload validation invokes nothing"
        );
        assert!(
            harness.timeline.rows().is_empty(),
            "payload validation is not a guard conflict and records no row"
        );
    }

    #[test]
    fn relative_targets_are_refused_before_invocation() {
        let harness = clone_harness();

        let error = harness
            .core
            .command(
                "clone.create",
                &create("workspaces/kanban.fleet-t34", "fleet/kan-t34", "key-1"),
            )
            .expect_err("a relative path is refused");

        assert_eq!(error.code, ErrorCode::InvalidRequest);
        assert!(
            error.message.contains("absolute"),
            "the refusal names the rule: {}",
            error.message
        );
        assert!(
            harness.tool.calls().is_empty(),
            "a relative target never reaches the skill, which would clone it against its own working directory"
        );
        assert!(
            harness.timeline.rows().is_empty(),
            "payload validation records no row"
        );
    }

    #[test]
    fn option_shaped_targets_and_branches_are_refused_before_invocation() {
        let harness = clone_harness();

        let dash_path = harness
            .core
            .command("clone.create", &create("--bare", "fleet/kan-t34", "key-1"))
            .expect_err("an option-shaped path is refused");
        let dash_branch = harness
            .core
            .command(
                "clone.create",
                &create("/workspaces/kanban.fleet-t34", "--offline", "key-2"),
            )
            .expect_err("an option-shaped branch is refused");

        assert_eq!(dash_path.code, ErrorCode::InvalidRequest);
        assert_eq!(dash_branch.code, ErrorCode::InvalidRequest);
        assert!(
            dash_path.message.contains("dash") && dash_branch.message.contains("dash"),
            "the refusals name the rule: {} / {}",
            dash_path.message,
            dash_branch.message
        );
        assert!(
            harness.tool.calls().is_empty(),
            "an option-shaped value never reaches the skill's inner git arguments"
        );
        assert!(
            harness.timeline.rows().is_empty(),
            "payload validation records no row"
        );
    }
}

/// The clone guard judges paths by the identity the filesystem gives
/// them, never by their spelling (KAN-T122). These tests run against
/// a real scratch tree, because a symlink and a case-insensitive
/// spelling are filesystem facts: no in-memory port can prove them.
#[cfg(test)]
mod clone_filesystem_identity {
    use std::fs;
    use std::os::unix::fs::symlink;

    use kanban_scratch::TempDir;
    use serde_json::{Value, json};

    use kanban_dto::ErrorCode;

    use super::testing::clone_harness;
    use crate::clone::testing::CloneHarness;

    fn mutation(key: &str) -> Value {
        json!({ "optimistic_version": 0, "idempotency_key": key })
    }

    fn create(path: &str, key: &str) -> Value {
        json!({
            "mutation": mutation(key),
            "project_id": 1,
            "path": path,
            "branch": "fleet/kan-t34",
        })
    }

    /// The spelling the filesystem itself holds for one directory
    /// created under the scratch tree: every identity the guard
    /// compares resolves through the filesystem, so the fixtures are
    /// anchored the same way.
    fn existing_directory(dir: &TempDir, name: &str) -> String {
        let directory = dir.path().join(name);
        fs::create_dir_all(&directory).expect("the scratch directory is created");
        directory
            .canonicalize()
            .expect("the scratch directory canonicalises")
            .to_str()
            .expect("the path is UTF-8")
            .to_owned()
    }

    /// A child that does not exist yet under an existing directory.
    fn missing_child(parent: &str, name: &str) -> String {
        format!("{parent}/{name}")
    }

    /// One more name for an existing directory, through a symlink.
    fn alias_symlink(dir: &TempDir, target: &str, name: &str) -> String {
        symlink(target, dir.path().join(name)).expect("the alias symlink is created");
        dir.path()
            .join(name)
            .to_str()
            .expect("the path is UTF-8")
            .to_owned()
    }

    /// The same existing path with its leaf segment uppercased, so
    /// case is the only difference from the original spelling.
    fn uppercased_leaf(path: &str) -> String {
        let (parent, leaf) = path.rsplit_once('/').expect("the path is anchored");
        format!("{parent}/{}", leaf.to_uppercase())
    }

    /// Re-anchor the harness Project's declared Seed at `seed_path`,
    /// keeping its identity, so the guard's Seed rule meets a path the
    /// filesystem really holds.
    fn project_with_seed(harness: &CloneHarness, seed_path: &str) {
        harness.projects.replace(kanban_domain::Project::restore(
            kanban_domain::ProjectId::new(1),
            kanban_domain::ProjectRegistration::new(
                "CORE",
                "Control plane",
                "/repositories/kanban",
                seed_path,
                "main",
                "kanban.seed",
                Some("kanban-main"),
                None,
            )
            .expect("the fixture registration validates"),
            kanban_domain::ProjectState::Active,
            kanban_domain::ProjectCounters::zeroed(),
            1,
        ));
    }

    fn register_workspace(harness: &CloneHarness, path: &str, key: &str) {
        harness
            .core
            .command(
                "workspace.register",
                &json!({
                    "mutation": mutation(key),
                    "project_id": 1,
                    "path": path,
                }),
            )
            .expect("the workspace registers");
    }

    /// KAN-T122-AC1: a symlink alias of the declared Seed Workspace is
    /// refused before anything is invoked.
    #[test]
    fn creating_refuses_a_symlink_alias_of_the_seed_path() {
        let dir = kanban_scratch::tempdir().expect("a scratch directory is available");
        let seed = existing_directory(&dir, "kanban.seed");
        let alias = alias_symlink(&dir, &seed, "seed-link");
        let harness = clone_harness();
        project_with_seed(&harness, &seed);

        let error = harness
            .core
            .command("clone.create", &create(&alias, "key-1"))
            .expect_err("a symlink alias still names the Seed path");

        assert_eq!(error.code, ErrorCode::InvalidRequest);
        assert!(
            error.message.contains("Seed"),
            "the refusal names the rule: {}",
            error.message
        );
        assert!(
            harness.tool.calls().is_empty(),
            "the alias is refused before anything is invoked"
        );
        let rows = harness.timeline.rows();
        assert_eq!(rows.len(), 1, "the refusal is recorded");
        assert_eq!(rows[0].detail()["action"], json!("clone_create_refused"));
        assert_eq!(rows[0].detail()["reason"], json!("seed_path"));
    }

    /// KAN-T122-AC1: on a case-insensitive filesystem an uppercased
    /// spelling of the declared Seed Workspace is the same directory.
    #[test]
    fn creating_refuses_a_case_alias_of_the_seed_path() {
        let dir = kanban_scratch::tempdir().expect("a scratch directory is available");
        let seed = existing_directory(&dir, "kanban.seed");
        let alias = uppercased_leaf(&seed);
        let harness = clone_harness();
        project_with_seed(&harness, &seed);

        let error = harness
            .core
            .command("clone.create", &create(&alias, "key-1"))
            .expect_err("an uppercased spelling still names the Seed path");

        assert_eq!(error.code, ErrorCode::InvalidRequest);
        assert!(
            error.message.contains("Seed"),
            "the refusal names the rule: {}",
            error.message
        );
        assert!(
            harness.tool.calls().is_empty(),
            "the alias is refused before anything is invoked"
        );
        let rows = harness.timeline.rows();
        assert_eq!(rows.len(), 1, "the refusal is recorded");
        assert_eq!(rows[0].detail()["reason"], json!("seed_path"));
    }

    /// KAN-T122-AC1: a symlink alias of a registered Workspace is
    /// refused and names the holder.
    #[test]
    fn creating_refuses_a_symlink_alias_of_a_registered_workspace() {
        let dir = kanban_scratch::tempdir().expect("a scratch directory is available");
        let workspace = existing_directory(&dir, "kanban.fleet-t31");
        let alias = alias_symlink(&dir, &workspace, "fleet-link");
        let harness = clone_harness();
        register_workspace(&harness, &workspace, "key-1");

        let error = harness
            .core
            .command("clone.create", &create(&alias, "key-2"))
            .expect_err("a symlink alias still names the registered path");

        assert_eq!(error.code, ErrorCode::InvalidRequest);
        assert!(
            error.message.contains("already registered as Workspace 1"),
            "the refusal names the holder: {}",
            error.message
        );
        assert!(
            harness.tool.calls().is_empty(),
            "the alias is refused before anything is invoked"
        );
        let rows = harness.timeline.rows();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].detail()["reason"], json!("path_taken"));
        assert_eq!(rows[0].detail()["workspace_id"], json!(1));
    }

    /// KAN-T122-AC1: on a case-insensitive filesystem an uppercased
    /// spelling of a registered Workspace is the same directory.
    #[test]
    fn creating_refuses_a_case_alias_of_a_registered_workspace() {
        let dir = kanban_scratch::tempdir().expect("a scratch directory is available");
        let workspace = existing_directory(&dir, "kanban.fleet-t31");
        let alias = uppercased_leaf(&workspace);
        let harness = clone_harness();
        register_workspace(&harness, &workspace, "key-1");

        let error = harness
            .core
            .command("clone.create", &create(&alias, "key-2"))
            .expect_err("an uppercased spelling still names the registered path");

        assert_eq!(error.code, ErrorCode::InvalidRequest);
        assert!(
            error.message.contains("already registered as Workspace 1"),
            "the refusal names the holder: {}",
            error.message
        );
        assert!(
            harness.tool.calls().is_empty(),
            "the alias is refused before anything is invoked"
        );
        let rows = harness.timeline.rows();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].detail()["reason"], json!("path_taken"));
    }

    /// KAN-T122-AC2: a destination that does not exist yet is judged
    /// through its resolved parent. The registered Workspace's clone
    /// is gone from disk, so both spellings name a missing directory —
    /// and the one through the symlinked parent is still the
    /// registered identity, which nothing may clone onto.
    #[test]
    fn creating_refuses_a_missing_destination_resolved_through_its_parent() {
        let dir = kanban_scratch::tempdir().expect("a scratch directory is available");
        let workspaces = existing_directory(&dir, "workspaces");
        let link = alias_symlink(&dir, &workspaces, "workspaces-link");
        let registered = missing_child(&workspaces, "kanban.gone");
        let harness = clone_harness();
        register_workspace(&harness, &registered, "key-1");

        let request = missing_child(&link, "kanban.gone");
        let error = harness
            .core
            .command("clone.create", &create(&request, "key-2"))
            .expect_err("a missing destination resolves through its parent");

        assert_eq!(error.code, ErrorCode::InvalidRequest);
        assert!(
            error.message.contains("already registered as Workspace 1"),
            "the refusal names the holder: {}",
            error.message
        );
        assert!(
            harness.tool.calls().is_empty(),
            "the alias is refused before anything is invoked"
        );
        let rows = harness.timeline.rows();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].detail()["reason"], json!("path_taken"));
        assert_eq!(
            rows[0].detail()["path"],
            json!(request),
            "the row records the spelling that was asked for"
        );
    }

    /// A missing destination whose resolved identity names nothing
    /// registered still proceeds: resolution judges identity, it does
    /// not tighten the guard.
    #[test]
    fn a_free_missing_destination_through_a_resolved_parent_proceeds() {
        let dir = kanban_scratch::tempdir().expect("a scratch directory is available");
        let workspaces = existing_directory(&dir, "workspaces");
        let link = alias_symlink(&dir, &workspaces, "workspaces-link");
        let harness = clone_harness();

        let request = missing_child(&link, "kanban.fresh");
        let response = harness
            .core
            .command("clone.create", &create(&request, "key-1"))
            .expect("a free identity is free however it is spelled");

        assert_eq!(
            response["path"],
            json!(request),
            "the skill is handed the spelling that was asked for"
        );
        assert_eq!(harness.tool.calls().len(), 1);
    }

    /// KAN-T122-AC1: a leaf that does not exist yet keeps no case of
    /// its own, so a differently cased alias of a registered Workspace
    /// whose clone is gone from disk is refused. Both spellings resolve
    /// through the parent the same way, so the refusal needs no
    /// case-insensitive volume to hold.
    #[test]
    fn creating_refuses_a_case_alias_of_a_missing_registered_workspace() {
        let dir = kanban_scratch::tempdir().expect("a scratch directory is available");
        let workspaces = existing_directory(&dir, "workspaces");
        let registered = missing_child(&workspaces, "kanban.gone");
        let harness = clone_harness();
        register_workspace(&harness, &registered, "key-1");

        let request = missing_child(&workspaces, "KANBAN.GONE");
        let error = harness
            .core
            .command("clone.create", &create(&request, "key-2"))
            .expect_err("a case alias of a registered identity is refused, leaf or no leaf");

        assert_eq!(error.code, ErrorCode::InvalidRequest);
        assert!(
            error.message.contains("already registered as Workspace 1"),
            "the refusal names the holder: {}",
            error.message
        );
        assert!(
            harness.tool.calls().is_empty(),
            "the alias is refused before anything is invoked"
        );
        let rows = harness.timeline.rows();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].detail()["reason"], json!("path_taken"));
        assert_eq!(
            rows[0].detail()["path"],
            json!(request),
            "the row records the spelling that was asked for"
        );
    }

    /// KAN-T122-AC1: a symlink whose target is gone still names its
    /// target, so a dangling alias of a registered Workspace is
    /// refused before anything is invoked.
    #[test]
    fn creating_refuses_a_dangling_symlink_alias_of_a_registered_workspace() {
        let dir = kanban_scratch::tempdir().expect("a scratch directory is available");
        let workspaces = existing_directory(&dir, "workspaces");
        let registered = missing_child(&workspaces, "kanban.gone");
        let alias = alias_symlink(&dir, &registered, "dangling-link");
        let harness = clone_harness();
        register_workspace(&harness, &registered, "key-1");

        let error = harness
            .core
            .command("clone.create", &create(&alias, "key-2"))
            .expect_err("a dangling alias still names the registered path");

        assert_eq!(error.code, ErrorCode::InvalidRequest);
        assert!(
            error.message.contains("already registered as Workspace 1"),
            "the refusal names the holder: {}",
            error.message
        );
        assert!(
            harness.tool.calls().is_empty(),
            "the alias is refused before anything is invoked"
        );
        let rows = harness.timeline.rows();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].detail()["reason"], json!("path_taken"));
        assert_eq!(
            rows[0].detail()["path"],
            json!(alias),
            "the row records the spelling that was asked for"
        );
    }

    /// KAN-T122-AC1: a dangling alias of the declared Seed Workspace
    /// is refused too. The link carries a relative target, so the
    /// resolution must join it against the link's own parent.
    #[test]
    fn creating_refuses_a_dangling_relative_symlink_alias_of_the_seed_path() {
        let dir = kanban_scratch::tempdir().expect("a scratch directory is available");
        let workspaces = existing_directory(&dir, "workspaces");
        let seed = missing_child(&workspaces, "kanban.seed");
        let alias = alias_symlink(&dir, "workspaces/kanban.seed", "seed-dangling-link");
        let harness = clone_harness();
        project_with_seed(&harness, &seed);

        let error = harness
            .core
            .command("clone.create", &create(&alias, "key-1"))
            .expect_err("a dangling alias still names the Seed path");

        assert_eq!(error.code, ErrorCode::InvalidRequest);
        assert!(
            error.message.contains("Seed"),
            "the refusal names the rule: {}",
            error.message
        );
        assert!(
            harness.tool.calls().is_empty(),
            "the alias is refused before anything is invoked"
        );
        let rows = harness.timeline.rows();
        assert_eq!(rows.len(), 1, "the refusal is recorded");
        assert_eq!(rows[0].detail()["reason"], json!("seed_path"));
    }

    /// A symlink cycle names nothing, and the resolution must not
    /// chase it forever: the follow bound leaves the identity at the
    /// last spelling's parent-resolved form, and a path nothing
    /// registered holds still proceeds.
    #[test]
    fn a_symlink_cycle_resolves_to_a_bound_identity_and_proceeds() {
        let dir = kanban_scratch::tempdir().expect("a scratch directory is available");
        symlink("cycle-b", dir.path().join("cycle-a")).expect("the first cycle link is created");
        symlink("cycle-a", dir.path().join("cycle-b")).expect("the second cycle link is created");
        let request = dir
            .path()
            .join("cycle-a")
            .to_str()
            .expect("the path is UTF-8")
            .to_owned();
        let harness = clone_harness();

        let response = harness
            .core
            .command("clone.create", &create(&request, "key-1"))
            .expect("a cycle is a spelling, not a hang");

        assert_eq!(
            response["path"],
            json!(request),
            "the skill is handed the spelling that was asked for"
        );
        assert_eq!(harness.tool.calls().len(), 1);
    }
}
