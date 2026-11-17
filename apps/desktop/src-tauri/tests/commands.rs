//! Shell command boundary: unknown fields are refused and catalogued
//! requests reach the core with their shape unchanged.

use std::sync::{Arc, Mutex};

use kanban_app::{
    CommandEffects, CommandHandler, Core, MemoryIdempotencyStore, OperationDescriptor,
    OperationKind, ParsedCommand, QueryHandler, exposed_operations,
};
use kanban_desktop_lib::Shell;
use kanban_desktop_lib::commands::{
    decode_invoke_args, forward_command_value, forward_query_value, install_link,
};
use kanban_dto::{
    BoardGlobalQuery, CapacityDefaultsGetQuery, CapacityDefaultsUpdateRequest,
    CapacitySettingsGetQuery, CapacitySettingsUpdateRequest, CloneCreateRequest,
    CloneRemoveRequest, CommentCreateRequest, CommentEditRequest, CommentListQuery,
    CommentResolveRequest, CommentRevisionsQuery, DeferralListQuery, DeferralRecordRequest,
    DeferralSupersedeRequest, DiagnosticsExportQuery, DispatchClaimRequest, DispatchQueueQuery,
    DispatchRequestCreateRequest, EvidenceAttachRequest, EvidenceListQuery, ExportDriftQuery,
    ExportRenderRequest, HealthQuery, HerdrDefaultsGetQuery, HerdrDefaultsUpdateRequest,
    HerdrSettingsGetQuery, HerdrSettingsUpdateRequest, InitiativeArchiveRequest,
    InitiativeCreateRequest, InitiativeListQuery, InitiativeRenameRequest, IssueCreateLabelRequest,
    IssueCreateMilestoneRequest, IssueGetQuery, IssueLabelsQuery, IssueListQuery,
    IssueMilestonesQuery, IssueProjectsQuery, IssueRetireLabelRequest, IssueSaveRequest,
    IssueUpdateProjectSettingsRequest, IssueWorkflowStatesQuery, LaneCreateRequest, LaneListQuery,
    LaneTicketAssignRequest, LaneTicketReleaseRequest, LaneWorkspaceAssignRequest,
    LaneWorkspaceReleaseRequest, MutationContext, PlanActivateRequest, PlanArchiveRequest,
    PlanCancelRequest, PlanCompleteRequest, PlanCreateRequest, PlanDiagnosticsQuery,
    PlanEdgeAddRequest, PlanEdgeRemoveRequest, PlanGetQuery, PlanListQuery, PlanReplanRequest,
    PlanSpecAddRequest, PlanSpecMoveRequest, PlanSpecRemoveRequest, ProfileDefineRequest,
    ProfileGetQuery, ProfileListQuery, ProfileRetireRequest, ProfileUpdateRequest,
    ProjectArchiveRequest, ProjectListQuery, ProjectRegisterRequest, ProjectUpdateRequest,
    RulingListQuery, RulingRecordRequest, RulingSupersedeRequest, RunAcknowledgeRequest,
    RunListQuery, SearchGlobalQuery, ShellPreferencesQuery, ShellPreferencesUpdateRequest,
    SpecContent, SpecContentUpdateRequest, SpecCoverageCheckQuery, SpecCoverageMatrixQuery,
    SpecCreateRequest, SpecExecutionMoveRequest, SpecGetQuery, SpecListQuery, SpecPlanJoinRequest,
    SpecVersionApproveRequest, SpecVersionGetQuery, SpecVersionSupersedeRequest,
    TicketAssignRequest, TicketBlockerAddRequest, TicketBlockerRemoveRequest,
    TicketBugFactsRequest, TicketBugQualifyRequest, TicketCancelRequest, TicketCreateRequest,
    TicketDependenciesQuery, TicketDependencyAddRequest, TicketDependencyRemoveRequest,
    TicketEditRequest, TicketEmergencyOverrideRequest, TicketGetQuery, TicketGraphApproveRequest,
    TicketGraphListQuery, TicketGraphProposeRequest, TicketListQuery, TicketParkRequest,
    TicketPrioritiseRequest, TicketReadinessQuery, TicketReassignRequest, TicketReviewConfigQuery,
    TicketReviewConfigureRequest, TicketReviewRequest, TicketScheduleRequest,
    TicketSpecMoveRequest, TicketTransitionRequest, TicketTransitionsQuery, TicketUnparkRequest,
    TimelineEntityKind, TimelineEntityRef, TimelineQuery, TimelineScope, ViewCreateRequest,
    ViewListQuery, ViewRemoveRequest, ViewRenameRequest, ViewUpdateRequest, WorkspaceListQuery,
    WorkspaceObserveRequest, WorkspaceRegisterRequest, WorkspaceRetireRequest,
};
use kanban_scratch::TempDir;
use kanban_transport::SocketServer;
use serde_json::{Value, json};

/// Payloads the recording core saw, keyed by operation name.
#[derive(Default)]
struct Recorder {
    payloads: Mutex<Vec<(String, Value)>>,
}

impl Recorder {
    fn push(&self, operation: &str, payload: &Value) {
        self.payloads
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push((operation.to_owned(), payload.clone()));
    }

    fn last_for(&self, operation: &str) -> Option<Value> {
        self.payloads
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .iter()
            .rev()
            .find(|(name, _)| name == operation)
            .map(|(_, payload)| payload.clone())
    }
}

struct RecordingQuery {
    recorder: Arc<Recorder>,
    operation: &'static str,
}

impl QueryHandler for RecordingQuery {
    fn handle(&self, payload: &Value) -> Result<Value, kanban_dto::ApiError> {
        self.recorder.push(self.operation, payload);
        Ok(json!({}))
    }
}

struct RecordingCommand {
    recorder: Arc<Recorder>,
    operation: &'static str,
}

impl CommandHandler for RecordingCommand {
    fn parse(&self, payload: &Value) -> Result<ParsedCommand, kanban_dto::ApiError> {
        ParsedCommand::lift("recording", payload)
    }

    fn current_version(&self, _command: &ParsedCommand) -> Result<u64, kanban_dto::ApiError> {
        Ok(0)
    }

    fn apply(
        &self,
        command: &ParsedCommand,
        _effects: &dyn CommandEffects,
    ) -> Result<Value, kanban_dto::ApiError> {
        self.recorder.push(self.operation, &command.payload);
        Ok(json!({}))
    }
}

fn mutation_for(schema: &str) -> MutationContext {
    MutationContext {
        optimistic_version: 0,
        idempotency_key: format!("key-{schema}"),
    }
}

fn entity() -> TimelineEntityRef {
    TimelineEntityRef {
        kind: TimelineEntityKind::Ticket,
        id: "KAN-T1".to_owned(),
    }
}

fn production_timeline_query_fixture() -> Value {
    serde_json::to_value(TimelineQuery {
        scope: TimelineScope::Project(1),
        entity: None,
        kinds: None,
        since: None,
        until: None,
    })
    .expect("the production timeline query encodes")
}

fn spec_content() -> SpecContent {
    SpecContent {
        name: "Plans and specifications".to_owned(),
        short_description: "Versioned Plan graphs of Specs".to_owned(),
        problem_statement: "Planning must survive change.".to_owned(),
        solution: "Immutable approved versions.".to_owned(),
        user_stories: "KAN-S3-US4".to_owned(),
        implementation_decisions: "Supersession is explicit.".to_owned(),
        testing_decisions: "Domain tests prove immutability.".to_owned(),
        out_of_scope: "The Ticket graph proposal.".to_owned(),
        further_notes: "None".to_owned(),
    }
}

fn sample_request(schema: &str) -> Value {
    let mutation = mutation_for(schema);
    match schema {
        "HealthQuery"
        | "DiagnosticsExportQuery"
        | "InitiativeListQuery"
        | "ProjectListQuery"
        | "ShellPreferencesQuery" => json!({}),
        "InitiativeCreateRequest" => json!({ "mutation": mutation, "name": "Alpha" }),
        "InitiativeRenameRequest" => {
            json!({ "mutation": mutation, "initiative_id": 1, "name": "Beta" })
        }
        "InitiativeArchiveRequest" => json!({ "mutation": mutation, "initiative_id": 1 }),
        "ProjectRegisterRequest" => json!({
            "mutation": mutation,
            "code": "CORE",
            "name": "Control plane",
            "repository": "/repositories/kanban",
            "seed_workspace": "/workspaces/kanban.seed",
            "default_branch": "main",
            "herdr_workspace": "kanban.seed",
            "herdr_session": "kanban-main",
            "initiative_id": null,
        }),
        "ProjectUpdateRequest" => json!({
            "mutation": mutation,
            "project_id": 1,
            "name": "Control plane",
            "default_branch": "main",
            "herdr_workspace": "kanban.seed",
            "herdr_session": "kanban-main",
            "initiative_id": null,
        }),
        "ProjectArchiveRequest" => json!({ "mutation": mutation, "project_id": 1 }),
        "PlanCreateRequest" => json!({ "mutation": mutation, "project_id": 1 }),
        "PlanSpecAddRequest" => {
            json!({ "mutation": mutation, "plan_id": 1, "spec_number": 2 })
        }
        "PlanSpecRemoveRequest" => {
            json!({ "mutation": mutation, "plan_id": 1, "spec_number": 2 })
        }
        "PlanSpecMoveRequest" => json!({
            "mutation": mutation,
            "plan_id": 1,
            "spec_number": 2,
            "position": 0,
        }),
        "PlanEdgeAddRequest" => {
            json!({ "mutation": mutation, "plan_id": 1, "from_spec": 1, "to_spec": 2 })
        }
        "PlanEdgeRemoveRequest" => {
            json!({ "mutation": mutation, "plan_id": 1, "from_spec": 1, "to_spec": 2 })
        }
        "PlanActivateRequest" => json!({ "mutation": mutation, "plan_id": 1 }),
        "PlanReplanRequest" => json!({ "mutation": mutation, "plan_id": 1 }),
        "PlanCompleteRequest" => json!({ "mutation": mutation, "plan_id": 1 }),
        "PlanCancelRequest" => json!({ "mutation": mutation, "plan_id": 1 }),
        "PlanArchiveRequest" => json!({ "mutation": mutation, "plan_id": 1 }),
        "PlanListQuery" => json!({ "project_id": 1 }),
        "PlanGetQuery" => json!({ "plan_id": 1 }),
        "PlanDiagnosticsQuery" => json!({ "plan_id": 1, "version": null }),
        "SpecCreateRequest" => {
            json!({ "mutation": mutation, "project_id": 1, "content": spec_content() })
        }
        "SpecContentUpdateRequest" => {
            json!({ "mutation": mutation, "spec_id": 1, "content": spec_content() })
        }
        "SpecVersionApproveRequest" => json!({ "mutation": mutation, "spec_id": 1 }),
        "SpecVersionSupersedeRequest" => {
            json!({ "mutation": mutation, "spec_id": 1, "version": 1 })
        }
        "SpecPlanJoinRequest" => json!({ "mutation": mutation, "spec_id": 1, "plan_id": 1 }),
        "SpecExecutionMoveRequest" => {
            json!({ "mutation": mutation, "spec_id": 1, "execution": "ready" })
        }
        "SpecListQuery" => json!({ "project_id": 1 }),
        "SpecGetQuery" => json!({ "spec_id": 1 }),
        "SpecVersionGetQuery" => json!({ "spec_id": 1, "number": 1 }),
        "SpecCoverageCheckQuery" => json!({
            "spec_id": 1,
            "version": 1,
            "criteria": [
                {
                    "outcome": "Every criterion links to one or more User Stories.",
                    "stories": ["CORE-S3-US6"],
                }
            ],
        }),
        "TicketCreateRequest" => json!({
            "mutation": mutation,
            "project_id": 1,
            "kind": "implementation",
            "priority": "high",
            "spec_id": 1,
            "slice": "Registration creates Projects end to end",
            "criteria": [
                {
                    "outcome": "Projects register with unique codes.",
                    "stories": ["CORE-S1-US1"],
                }
            ],
        }),
        "TicketListQuery" => json!({ "project_id": 1 }),
        "TicketTransitionsQuery" => json!({ "ticket_id": 1 }),
        "TicketBugQualifyRequest" => json!({
            "mutation": mutation,
            "ticket_id": 1,
            "qualification": {
                "expected_behaviour": "The integration branch survives every landing.",
                "reproduction": "Re land a reviewed change.",
                "environment": "macOS 26.",
                "severity": "critical",
                "frequency": "Every landing.",
                "affected_scope": "Landings.",
                "risk": "Lost review state.",
                "criteria": [
                    {
                        "outcome": "The integration branch survives a landing.",
                        "stories": ["CORE-S1-US1"],
                    }
                ],
                "verification_steps": [
                    { "command": "cargo test -p kanban-storage tickets" }
                ],
            },
        }),
        "TicketBugFactsRequest" => json!({
            "mutation": mutation,
            "ticket_id": 1,
            "external_references": [
                { "uri": "https://example.invalid/issues/12", "label": "The report" }
            ],
            "occurrence_snapshots": [
                {
                    "observed_at": "2026-09-05T07:41:00Z",
                    "observation": "The log shows the drop.",
                }
            ],
            "evidence_ids": [2],
        }),
        "TicketGetQuery" => json!({ "ticket_id": 1 }),
        "TicketDependencyAddRequest" => {
            json!({ "mutation": mutation, "from_ticket": 1, "to_ticket": 2 })
        }
        "TicketDependencyRemoveRequest" => {
            json!({ "mutation": mutation, "from_ticket": 1, "to_ticket": 2 })
        }
        "TicketBlockerAddRequest" => {
            json!({ "mutation": mutation, "ticket_id": 2, "description": "Design sign-off" })
        }
        "TicketBlockerRemoveRequest" => {
            json!({ "mutation": mutation, "ticket_id": 2, "blocker_id": 1 })
        }
        "TicketDependenciesQuery" => json!({ "ticket_id": 2 }),
        "TicketReadinessQuery" => json!({ "ticket_id": 2 }),
        "TicketAssignRequest" => {
            json!({ "mutation": mutation, "ticket_id": 1, "profile": "standard" })
        }
        "TicketTransitionRequest" => {
            json!({ "mutation": mutation, "ticket_id": 1, "to": "ready" })
        }
        "TicketParkRequest" => json!({ "mutation": mutation, "ticket_id": 1 }),
        "TicketUnparkRequest" => json!({ "mutation": mutation, "ticket_id": 1 }),
        "TicketScheduleRequest" => json!({ "mutation": mutation, "ticket_id": 1 }),
        "TicketCancelRequest" => json!({ "mutation": mutation, "ticket_id": 1 }),
        "TicketReviewRequest" => {
            json!({ "mutation": mutation, "ticket_id": 1, "decision": "approve" })
        }
        "TicketReviewConfigureRequest" => json!({
            "mutation": mutation,
            "ticket_id": 1,
            "stages": [{
                "slots": [
                    {
                        "occupant": { "kind": "profile", "name": "outsider" },
                        "requirement": "required",
                    },
                    { "occupant": { "kind": "human" }, "requirement": "optional" },
                ],
            }],
        }),
        "TicketReviewConfigQuery" => json!({ "ticket_id": 1 }),
        "TicketPrioritiseRequest" => {
            json!({ "mutation": mutation, "ticket_id": 1, "priority": "urgent" })
        }
        "TicketEditRequest" => {
            json!({ "mutation": mutation, "ticket_id": 1, "title": "Landing drops every branch" })
        }
        "TicketEmergencyOverrideRequest" => json!({
            "mutation": mutation,
            "ticket_id": 1,
            "to": "ready",
            "who": "Sid Wood",
            "why": "Recovery after the core crashed mid move",
        }),
        "TicketSpecMoveRequest" => {
            json!({ "mutation": mutation, "ticket_id": 1, "spec_id": 2 })
        }
        "TicketGraphProposeRequest" => json!({
            "mutation": mutation,
            "spec_id": 1,
            "spec_version": 1,
            "tickets": [1, 2],
            "edges": [{ "from_ticket": 1, "to_ticket": 2 }],
        }),
        "TicketGraphApproveRequest" => {
            json!({ "mutation": mutation, "proposal_id": 1 })
        }
        "TicketGraphListQuery" => json!({ "spec_id": 1 }),
        "SpecCoverageMatrixQuery" => json!({ "spec_id": 1, "version": null }),
        "TicketReassignRequest" => json!({
            "mutation": mutation,
            "ticket_id": 1,
            "kind": "implementation",
            "priority": "high",
            "spec_id": 1,
            "slice": "Registration creates Projects end to end",
            "criteria": [
                {
                    "outcome": "Projects register with unique codes.",
                    "stories": ["CORE-S1-US1"],
                }
            ],
        }),
        "ProfileDefineRequest" => json!({
            "mutation": mutation,
            "name": "standard",
            "harness": "claude-code",
            "model": "opus",
            "effort": "high",
            "usage_pool": "operator",
        }),
        "ProfileUpdateRequest" => json!({
            "mutation": mutation,
            "name": "standard",
            "harness": "claude-code",
            "model": "sonnet",
            "effort": "medium",
            "usage_pool": "operator",
            "fallback": "nightly",
        }),
        "ProfileRetireRequest" => json!({ "mutation": mutation, "name": "standard" }),
        "ProfileListQuery" => json!({}),
        "ProfileGetQuery" => json!({ "name": "standard" }),
        "TimelineQuery" => production_timeline_query_fixture(),
        "CommentCreateRequest" => json!({
            "mutation": mutation,
            "project_id": 1,
            "target": entity(),
            "text": "hello",
        }),
        "CommentEditRequest" => json!({
            "mutation": mutation,
            "comment_id": 1,
            "text": "edited",
        }),
        "CommentRevisionsQuery" => json!({ "comment_id": 1 }),
        "CommentListQuery" => json!({
            "target": { "kind": "ticket", "id": "kan-t1" },
            "limit": 50,
        }),
        "RulingRecordRequest" => json!({
            "mutation": mutation,
            "project_id": 1,
            "summary": "ship it",
        }),
        "RulingSupersedeRequest" => json!({
            "mutation": mutation,
            "project_id": 1,
            "ruling_id": 1,
            "summary": "revise it",
        }),
        "RulingListQuery" => json!({ "project_id": 1 }),
        "DeferralRecordRequest" => json!({
            "mutation": mutation,
            "project_id": 1,
            "finding_id": "f-1",
            "reason": "later",
        }),
        "DeferralSupersedeRequest" => json!({
            "mutation": mutation,
            "project_id": 1,
            "deferral_id": 1,
            "reason": "still later",
        }),
        "DeferralListQuery" => json!({ "project_id": 1 }),
        "EvidenceAttachRequest" => json!({
            "mutation": mutation,
            "project_id": 1,
            "entity_kind": "ticket",
            "entity_id": "KAN-T1",
            "evidence_kind": "repository",
            "relative_path": "evidence/review.txt",
            "commit_identity": "c9eac24",
        }),
        "EvidenceListQuery" => json!({ "project_id": 1 }),
        "CriterionEvidenceAttachRequest" => json!({
            "mutation": mutation,
            "ticket_id": 1,
            "criterion_index": 0,
            "evidence_id": 1,
            "tip": "a".repeat(40),
        }),
        "CriterionEvidenceReviewRequest" => json!({
            "mutation": mutation,
            "ticket_id": 1,
            "criterion_index": 0,
            "review": "validated",
        }),
        "CriterionSatisfyRequest" => json!({
            "mutation": mutation,
            "ticket_id": 1,
            "criterion_index": 0,
            "tip": "a".repeat(40),
        }),
        "CriterionCompleteRequest" => json!({
            "mutation": mutation,
            "ticket_id": 1,
            "criterion_index": 0,
        }),
        "CriterionInvalidateRequest" => json!({
            "mutation": mutation,
            "ticket_id": 1,
            "observed_tip": "b".repeat(40),
        }),
        "CriterionBindingListQuery" => json!({ "ticket_id": 1 }),
        "HerdrSettingsGetQuery" => json!({ "project_id": 1 }),
        "HerdrSettingsUpdateRequest" => json!({
            "mutation": mutation,
            "project_id": 1,
            "reconciliation_interval_secs": 300,
            "polling_fallback_enabled": false,
            "polling_fallback_interval_secs": 10,
            "stall_deadline_secs": 3600,
            "missing_result_deadline_secs": 7200,
        }),
        "HerdrDefaultsGetQuery" => json!({}),
        "HerdrDefaultsUpdateRequest" => json!({
            "mutation": mutation,
            "reconciliation_interval_secs": 300,
            "stall_deadline_secs": 3600,
            "missing_result_deadline_secs": 7200,
        }),
        "CapacityDefaultsGetQuery" => json!({}),
        "CapacityDefaultsUpdateRequest" => json!({
            "mutation": mutation,
            "max_active_per_harness": 2,
            "max_active_per_model": 2,
            "max_active_per_usage_pool": 4,
        }),
        "CapacitySettingsGetQuery" => json!({ "project_id": 1 }),
        "CapacitySettingsUpdateRequest" => json!({
            "mutation": mutation,
            "project_id": 1,
            "max_active_lanes": 2,
        }),
        "DispatchRequestCreateRequest" => json!({
            "mutation": mutation,
            "ticket_id": 1,
        }),
        "DispatchClaimRequest" => json!({
            "mutation": mutation,
            "dispatch_request_id": 1,
        }),
        "DispatchQueueQuery" => json!({ "project_id": 1 }),
        "RunAcknowledgeRequest" => json!({
            "mutation": mutation,
            "dispatch_request_id": 1,
        }),
        "RunListQuery" | "SubmissionListQuery" => json!({ "project_id": 1 }),
        "RunRecoveryRuleRequest" | "RunRecoveryRetryRequest" | "RunRecoveryResumeRequest" => {
            json!({ "mutation": mutation, "run_id": 1, "summary": "Keep the original verdict pending" })
        }
        "RunRecoveryListQuery" => json!({ "run_id": 1 }),
        "DeferralPromoteRequest" => {
            json!({"mutation":mutation,"project_id":1,"deferral_id":1,"priority":"normal","target":{"kind":"bug"}})
        }
        "FindingListQuery" => json!({"project_id":1,"review_id":null}),
        "FindingGetQuery" => json!({"project_id":1,"finding_id":"review:1:slot:1:finding:0"}),
        "ReviewStartRequest" => json!({"mutation":mutation,"ticket_id":1,"submission_id":1}),
        "ReviewHumanSubmitRequest" => {
            json!({"mutation":mutation,"review_id":1,"slot_id":1,"tip":"a".repeat(40),"approve":true,"summary":"Verified","findings":[]})
        }
        "ReviewRevalidateRequest" => json!({"mutation":mutation,"ticket_id":1}),
        "ReviewExpireRequest" => json!({"mutation":mutation,"review_id":1}),
        "ReviewGetQuery" => json!({"review_id":1}),
        "ReviewLatestQuery" => json!({"ticket_id":1}),
        "ReviewHistoryQuery" => json!({"ticket_id":1}),
        "ProjectSchedulePolicyQuery" => json!({"project_id":1}),
        "ProjectSchedulePolicySetRequest" => {
            json!({"mutation":mutation,"project_id":1,"catch_up_one":false})
        }
        "ScheduleAttentionListQuery" => json!({"project_id":1}),
        "ScheduleGetQuery" => json!({"ticket_id":1}),
        "SchedulePreviewQuery" => {
            json!({"cron":"0 9 * * *","timezone":"UTC","after":"2026-09-08T00:00:00Z","count":5})
        }
        "AttentionAcknowledgeRequest" => {
            json!({"mutation":mutation,"item_id":"attention-1","who":"Operator"})
        }
        "NotificationPermissionQuery" => json!({}),
        "NotificationPermissionRequest" => json!({"mutation":mutation}),
        "NotificationDeliveriesQuery" => json!({"project_id":1}),
        "NotificationRetryRequest" => json!({"mutation":mutation,"delivery_id":1}),
        "NotificationSettingsQuery" => json!({"project_id":1}),
        "NotificationSettingsUpdateRequest" => {
            json!({"mutation":mutation,"project_id":1,"local_enabled":false,"mirror_role":null})
        }
        "AttentionListQuery" => json!({"include_acknowledged":false,"include_inactive":false}),
        "SpecIntegrationClaimRequest" => {
            json!({"mutation":mutation,"spec_id":1,"branch":"kan-s1","workspace_path":"/workspaces/kanban.kan-s1"})
        }
        "SpecIntegrationApproveRequest" => {
            json!({"mutation":mutation,"spec_id":1,"reviewed_tip":"a".repeat(40),"reviewer":"operator","evidence":"Combined-result review"})
        }
        "LandingLaneRequest" => {
            json!({"mutation":mutation,"project_id":1,"spec_id":1,"from_path":"/workspaces/kanban.kan-t1","into_path":"/workspaces/kanban.kan-s1"})
        }
        "LandingSeedRequest" => {
            json!({"mutation":mutation,"project_id":1,"spec_id":1,"from_path":"/workspaces/kanban.kan-s1","into_path":"/workspaces/kanban.seed"})
        }
        "LandingBugRequest" => {
            json!({"mutation":mutation,"project_id":1,"ticket_id":1,"from_path":"/workspaces/kanban.kan-t2","into_path":"/workspaces/kanban.seed"})
        }
        "LandingReconcileRequest" => {
            json!({"mutation":mutation,"project_id":1,"intent_key":"recovery-land","policy":"complete"})
        }
        "SubmissionSubmitRequest" => json!({
            "mutation": mutation, "run_id": 1, "capability_id": 1,
            "result": {"kind": "implementation", "tip": "a".repeat(40), "summary": "Finished"}
        }),
        "WorkspaceRegisterRequest" => json!({
            "mutation": mutation,
            "project_id": 1,
            "path": "/workspaces/kanban.seed",
        }),
        "WorkspaceObserveRequest" => json!({
            "mutation": mutation,
            "workspace_id": 1,
        }),
        "WorkspaceRetireRequest" => json!({
            "mutation": mutation,
            "workspace_id": 1,
        }),
        "WorkspaceListQuery" => json!({ "project_id": 1 }),
        "LaneCreateRequest" => json!({ "mutation": mutation, "project_id": 1 }),
        "LaneWorkspaceAssignRequest" => {
            json!({ "mutation": mutation, "lane_id": 1, "workspace_id": 2 })
        }
        "LaneWorkspaceReleaseRequest" => json!({ "mutation": mutation, "lane_id": 1 }),
        "LaneTicketAssignRequest" => {
            json!({ "mutation": mutation, "lane_id": 1, "ticket_id": 3 })
        }
        "LaneTicketReleaseRequest" => json!({ "mutation": mutation, "lane_id": 1 }),
        "LaneListQuery" => json!({ "project_id": 1 }),
        "CloneAdoptRequest" => {
            json!({"mutation":mutation,"project_id":1,"intent_key":"original-clone"})
        }
        "CloneRecoveriesQuery" => json!({"project_id":1}),
        "CloneCreateRequest" => json!({
            "mutation": mutation,
            "project_id": 1,
            "path": "/workspaces/kanban.fleet-kan-t37",
            "branch": "fleet/kan-t37",
        }),
        "CloneRemoveRequest" => json!({ "mutation": mutation, "workspace_id": 1 }),
        "ExportRenderRequest" => json!({
            "mutation": mutation,
            "project_id": 1,
            "directory": "temp/project-management/docs",
        }),
        "ExportDriftQuery" => json!({
            "project_id": 1,
            "directory": "temp/project-management/docs",
        }),
        "BoardGlobalQuery" => json!({
            "filter": {
                "projects": [1],
                "kinds": ["task"],
            },
        }),
        "ViewListQuery" => json!({}),
        "ViewCreateRequest" => json!({
            "mutation": mutation,
            "scope": "global",
            "name": "Review queue",
            "filter": { "states": ["in_review"] },
            "expanded_groups": ["backlog"],
            "hidden_columns": ["draft"],
            "mode": "board",
            "done_placement": "column",
            "sorting": "priority",
        }),
        "ViewUpdateRequest" => json!({
            "mutation": mutation,
            "view_id": 1,
            "filter": {},
            "expanded_groups": [],
            "hidden_columns": ["draft"],
            "mode": "board",
            "done_placement": "column",
            "sorting": "priority",
        }),
        "ViewRenameRequest" => json!({ "mutation": mutation, "view_id": 1, "name": "Deep work" }),
        "ViewRemoveRequest" => json!({ "mutation": mutation, "view_id": 1 }),
        "ServiceStopWarningQuery" | "LoginLaunchQuery" => json!({}),
        "ServiceStopRequest" => {
            json!({ "mutation": mutation, "instance_id": "fixture", "warning_id": "current-warning", "confirmed": true })
        }
        "LoginLaunchSetRequest" => {
            json!({ "mutation": mutation, "instance_id": "fixture", "enabled": true })
        }
        "SearchGlobalQuery" => json!({ "q": "core-t1" }),
        "IssueSaveRequest" => json!({
            "mutation": mutation,
            "project_id": 1,
            "title": "Operator fixture issue",
            "state": "Draft",
            "priority": 3,
        }),
        "IssueGetQuery" => json!({ "identifier": "CORE-1" }),
        "IssueListQuery" => json!({ "project_id": 1, "limit": 10 }),
        "IssueWorkflowStatesQuery" => json!({ "project_id": 1 }),
        "IssueLabelsQuery" => json!({ "project_id": 1 }),
        "IssueMilestonesQuery" => json!({ "project_id": 1 }),
        "CommentResolveRequest" => json!({
            "mutation": mutation,
            "comment_id": 1,
            "resolved": true,
        }),
        "IssueProjectsQuery" => json!({}),
        "IssueCreateMilestoneRequest" => json!({
            "mutation": mutation,
            "project_id": 1,
            "name": "Stage 2",
        }),
        "IssueCreateLabelRequest" => json!({
            "mutation": mutation,
            "project_id": 1,
            "name": "severity-high",
            "color": "#ff0000",
        }),
        "IssueRetireLabelRequest" => json!({
            "mutation": mutation,
            "project_id": 1,
            "name": "severity-high",
        }),
        "IssueUpdateProjectSettingsRequest" => json!({
            "mutation": mutation,
            "project_id": 1,
            "auto_close_sub_issues": true,
        }),
        "ShellPreferencesUpdateRequest" => json!({
            "mutation": mutation,
            "rail_open": true,
            "collapsed_columns": [],
        }),
        other => panic!("no sample request fixture for {other}"),
    }
}

fn forward_catalogued(shell: &Arc<Shell>, operation: &OperationDescriptor) {
    let request = sample_request(operation.request_schema);
    match operation.kind {
        OperationKind::Query => {
            let _: Value = forward_query_value(shell, operation.name, operation.name, request)
                .expect("the query forwards");
        }
        OperationKind::Command => {
            let _: Value = forward_command_value(shell, operation.name, operation.name, request)
                .expect("the command forwards");
        }
    }
}

fn served(dir: &TempDir, recorder: Arc<Recorder>) -> (kanban_transport::ServerHandle, Arc<Shell>) {
    let server = SocketServer::bind(dir.path()).expect("the server binds");
    let broker = server.broker();
    let mut core = Core::new(
        exposed_operations(),
        Arc::new(MemoryIdempotencyStore::new()),
        broker,
    );
    for operation in exposed_operations() {
        match operation.kind {
            OperationKind::Query => core
                .register_query(
                    operation.name,
                    Arc::new(RecordingQuery {
                        recorder: recorder.clone(),
                        operation: operation.name,
                    }),
                )
                .expect("the query registers"),
            OperationKind::Command => core
                .register_command(
                    operation.name,
                    Arc::new(RecordingCommand {
                        recorder: recorder.clone(),
                        operation: operation.name,
                    }),
                )
                .expect("the command registers"),
        }
    }
    let handle = server.serve(Arc::new(core)).expect("the server serves");
    let shell = Arc::new(Shell::default());
    let link = kanban_desktop_lib::core_link::CoreLink::connect(handle.socket_path())
        .expect("the link connects");
    install_link(&shell, link);
    (handle, shell)
}

#[test]
fn commands_forward_catalogued_requests_unchanged() {
    let dir = kanban_scratch::tempdir().expect("a scratch directory is available");
    let recorder = Arc::new(Recorder::default());
    let (handle, shell) = served(&dir, recorder.clone());

    for operation in exposed_operations() {
        forward_catalogued(&shell, operation);
        assert_eq!(
            recorder
                .last_for(operation.name)
                .expect("the core saw the request"),
            sample_request(operation.request_schema),
            "{} should forward its request unchanged",
            operation.name
        );
    }

    handle.shutdown();
}

fn assert_unknown_fields_refused(schema: &str, request: Value) {
    let refused = match schema {
        "ServiceStopWarningQuery" => {
            decode_invoke_args::<kanban_dto::ServiceStopWarningQuery>(request).is_err()
        }
        "ServiceStopRequest" => {
            decode_invoke_args::<kanban_dto::ServiceStopRequest>(request).is_err()
        }
        "LoginLaunchQuery" => decode_invoke_args::<kanban_dto::LoginLaunchQuery>(request).is_err(),
        "LoginLaunchSetRequest" => {
            decode_invoke_args::<kanban_dto::LoginLaunchSetRequest>(request).is_err()
        }
        "HealthQuery" => decode_invoke_args::<HealthQuery>(request).is_err(),
        "DiagnosticsExportQuery" => decode_invoke_args::<DiagnosticsExportQuery>(request).is_err(),
        "InitiativeCreateRequest" => {
            decode_invoke_args::<InitiativeCreateRequest>(request).is_err()
        }
        "InitiativeRenameRequest" => {
            decode_invoke_args::<InitiativeRenameRequest>(request).is_err()
        }
        "InitiativeArchiveRequest" => {
            decode_invoke_args::<InitiativeArchiveRequest>(request).is_err()
        }
        "InitiativeListQuery" => decode_invoke_args::<InitiativeListQuery>(request).is_err(),
        "ProjectRegisterRequest" => decode_invoke_args::<ProjectRegisterRequest>(request).is_err(),
        "ProjectUpdateRequest" => decode_invoke_args::<ProjectUpdateRequest>(request).is_err(),
        "ProjectArchiveRequest" => decode_invoke_args::<ProjectArchiveRequest>(request).is_err(),
        "PlanCreateRequest" => decode_invoke_args::<PlanCreateRequest>(request).is_err(),
        "PlanSpecAddRequest" => decode_invoke_args::<PlanSpecAddRequest>(request).is_err(),
        "PlanSpecRemoveRequest" => decode_invoke_args::<PlanSpecRemoveRequest>(request).is_err(),
        "PlanSpecMoveRequest" => decode_invoke_args::<PlanSpecMoveRequest>(request).is_err(),
        "PlanEdgeAddRequest" => decode_invoke_args::<PlanEdgeAddRequest>(request).is_err(),
        "PlanEdgeRemoveRequest" => decode_invoke_args::<PlanEdgeRemoveRequest>(request).is_err(),
        "PlanActivateRequest" => decode_invoke_args::<PlanActivateRequest>(request).is_err(),
        "PlanReplanRequest" => decode_invoke_args::<PlanReplanRequest>(request).is_err(),
        "PlanCompleteRequest" => decode_invoke_args::<PlanCompleteRequest>(request).is_err(),
        "PlanCancelRequest" => decode_invoke_args::<PlanCancelRequest>(request).is_err(),
        "PlanArchiveRequest" => decode_invoke_args::<PlanArchiveRequest>(request).is_err(),
        "PlanListQuery" => decode_invoke_args::<PlanListQuery>(request).is_err(),
        "PlanGetQuery" => decode_invoke_args::<PlanGetQuery>(request).is_err(),
        "PlanDiagnosticsQuery" => decode_invoke_args::<PlanDiagnosticsQuery>(request).is_err(),
        "ProjectListQuery" => decode_invoke_args::<ProjectListQuery>(request).is_err(),
        "TimelineQuery" => decode_invoke_args::<TimelineQuery>(request).is_err(),
        "CommentCreateRequest" => decode_invoke_args::<CommentCreateRequest>(request).is_err(),
        "CommentEditRequest" => decode_invoke_args::<CommentEditRequest>(request).is_err(),
        "CommentResolveRequest" => decode_invoke_args::<CommentResolveRequest>(request).is_err(),
        "CommentRevisionsQuery" => decode_invoke_args::<CommentRevisionsQuery>(request).is_err(),
        "CommentListQuery" => decode_invoke_args::<CommentListQuery>(request).is_err(),
        "RulingRecordRequest" => decode_invoke_args::<RulingRecordRequest>(request).is_err(),
        "RulingSupersedeRequest" => decode_invoke_args::<RulingSupersedeRequest>(request).is_err(),
        "RulingListQuery" => decode_invoke_args::<RulingListQuery>(request).is_err(),
        "DeferralRecordRequest" => decode_invoke_args::<DeferralRecordRequest>(request).is_err(),
        "DeferralSupersedeRequest" => {
            decode_invoke_args::<DeferralSupersedeRequest>(request).is_err()
        }
        "DeferralListQuery" => decode_invoke_args::<DeferralListQuery>(request).is_err(),
        "EvidenceAttachRequest" => decode_invoke_args::<EvidenceAttachRequest>(request).is_err(),
        "EvidenceListQuery" => decode_invoke_args::<EvidenceListQuery>(request).is_err(),
        "CriterionEvidenceAttachRequest" => {
            decode_invoke_args::<kanban_dto::CriterionEvidenceAttachRequest>(request).is_err()
        }
        "CriterionEvidenceReviewRequest" => {
            decode_invoke_args::<kanban_dto::CriterionEvidenceReviewRequest>(request).is_err()
        }
        "CriterionSatisfyRequest" => {
            decode_invoke_args::<kanban_dto::CriterionSatisfyRequest>(request).is_err()
        }
        "CriterionCompleteRequest" => {
            decode_invoke_args::<kanban_dto::CriterionCompleteRequest>(request).is_err()
        }
        "CriterionInvalidateRequest" => {
            decode_invoke_args::<kanban_dto::CriterionInvalidateRequest>(request).is_err()
        }
        "CriterionBindingListQuery" => {
            decode_invoke_args::<kanban_dto::CriterionBindingListQuery>(request).is_err()
        }
        "HerdrSettingsGetQuery" => decode_invoke_args::<HerdrSettingsGetQuery>(request).is_err(),
        "HerdrSettingsUpdateRequest" => {
            decode_invoke_args::<HerdrSettingsUpdateRequest>(request).is_err()
        }
        "HerdrDefaultsGetQuery" => decode_invoke_args::<HerdrDefaultsGetQuery>(request).is_err(),
        "HerdrDefaultsUpdateRequest" => {
            decode_invoke_args::<HerdrDefaultsUpdateRequest>(request).is_err()
        }
        "CapacityDefaultsGetQuery" => {
            decode_invoke_args::<CapacityDefaultsGetQuery>(request).is_err()
        }
        "CapacityDefaultsUpdateRequest" => {
            decode_invoke_args::<CapacityDefaultsUpdateRequest>(request).is_err()
        }
        "CapacitySettingsGetQuery" => {
            decode_invoke_args::<CapacitySettingsGetQuery>(request).is_err()
        }
        "CapacitySettingsUpdateRequest" => {
            decode_invoke_args::<CapacitySettingsUpdateRequest>(request).is_err()
        }
        "DispatchRequestCreateRequest" => {
            decode_invoke_args::<DispatchRequestCreateRequest>(request).is_err()
        }
        "DispatchClaimRequest" => decode_invoke_args::<DispatchClaimRequest>(request).is_err(),
        "DispatchQueueQuery" => decode_invoke_args::<DispatchQueueQuery>(request).is_err(),
        "RunAcknowledgeRequest" => decode_invoke_args::<RunAcknowledgeRequest>(request).is_err(),
        "RunListQuery" => decode_invoke_args::<RunListQuery>(request).is_err(),
        "RunRecoveryRuleRequest" => {
            decode_invoke_args::<kanban_dto::RunRecoveryRuleRequest>(request).is_err()
        }
        "RunRecoveryRetryRequest" => {
            decode_invoke_args::<kanban_dto::RunRecoveryRetryRequest>(request).is_err()
        }
        "RunRecoveryResumeRequest" => {
            decode_invoke_args::<kanban_dto::RunRecoveryResumeRequest>(request).is_err()
        }
        "RunRecoveryListQuery" => {
            decode_invoke_args::<kanban_dto::RunRecoveryListQuery>(request).is_err()
        }
        "SubmissionListQuery" => {
            decode_invoke_args::<kanban_dto::submission::SubmissionListQuery>(request).is_err()
        }
        "DeferralPromoteRequest" => {
            decode_invoke_args::<kanban_dto::DeferralPromoteRequest>(request).is_err()
        }
        "FindingListQuery" => decode_invoke_args::<kanban_dto::FindingListQuery>(request).is_err(),
        "FindingGetQuery" => decode_invoke_args::<kanban_dto::FindingGetQuery>(request).is_err(),
        "ReviewStartRequest" => {
            decode_invoke_args::<kanban_dto::ReviewStartRequest>(request).is_err()
        }
        "ReviewHumanSubmitRequest" => {
            decode_invoke_args::<kanban_dto::ReviewHumanSubmitRequest>(request).is_err()
        }
        "ReviewRevalidateRequest" => {
            decode_invoke_args::<kanban_dto::ReviewRevalidateRequest>(request).is_err()
        }
        "ReviewExpireRequest" => {
            decode_invoke_args::<kanban_dto::ReviewExpireRequest>(request).is_err()
        }
        "ReviewGetQuery" => decode_invoke_args::<kanban_dto::ReviewGetQuery>(request).is_err(),
        "ReviewLatestQuery" => {
            decode_invoke_args::<kanban_dto::ReviewLatestQuery>(request).is_err()
        }
        "ReviewHistoryQuery" => {
            decode_invoke_args::<kanban_dto::ReviewHistoryQuery>(request).is_err()
        }
        "ProjectSchedulePolicyQuery" => {
            decode_invoke_args::<kanban_dto::ProjectSchedulePolicyQuery>(request).is_err()
        }
        "ProjectSchedulePolicySetRequest" => {
            decode_invoke_args::<kanban_dto::ProjectSchedulePolicySetRequest>(request).is_err()
        }
        "ScheduleAttentionListQuery" => {
            decode_invoke_args::<kanban_dto::ScheduleAttentionListQuery>(request).is_err()
        }
        "ScheduleGetQuery" => decode_invoke_args::<kanban_dto::ScheduleGetQuery>(request).is_err(),
        "SchedulePreviewQuery" => {
            decode_invoke_args::<kanban_dto::SchedulePreviewQuery>(request).is_err()
        }
        "AttentionAcknowledgeRequest" => {
            decode_invoke_args::<kanban_dto::AttentionAcknowledgeRequest>(request).is_err()
        }
        "NotificationPermissionQuery" => {
            decode_invoke_args::<kanban_dto::NotificationPermissionQuery>(request).is_err()
        }
        "NotificationPermissionRequest" => {
            decode_invoke_args::<kanban_dto::NotificationPermissionRequest>(request).is_err()
        }
        "NotificationDeliveriesQuery" => {
            decode_invoke_args::<kanban_dto::NotificationDeliveriesQuery>(request).is_err()
        }
        "NotificationRetryRequest" => {
            decode_invoke_args::<kanban_dto::NotificationRetryRequest>(request).is_err()
        }
        "NotificationSettingsQuery" => {
            decode_invoke_args::<kanban_dto::NotificationSettingsQuery>(request).is_err()
        }
        "NotificationSettingsUpdateRequest" => {
            decode_invoke_args::<kanban_dto::NotificationSettingsUpdateRequest>(request).is_err()
        }
        "AttentionListQuery" => {
            decode_invoke_args::<kanban_dto::AttentionListQuery>(request).is_err()
        }
        "SpecIntegrationClaimRequest" => {
            decode_invoke_args::<kanban_dto::SpecIntegrationClaimRequest>(request).is_err()
        }
        "SpecIntegrationApproveRequest" => {
            decode_invoke_args::<kanban_dto::SpecIntegrationApproveRequest>(request).is_err()
        }
        "LandingLaneRequest" => {
            decode_invoke_args::<kanban_dto::LandingLaneRequest>(request).is_err()
        }
        "LandingSeedRequest" => {
            decode_invoke_args::<kanban_dto::LandingSeedRequest>(request).is_err()
        }
        "LandingBugRequest" => {
            decode_invoke_args::<kanban_dto::LandingBugRequest>(request).is_err()
        }
        "LandingReconcileRequest" => {
            decode_invoke_args::<kanban_dto::LandingReconcileRequest>(request).is_err()
        }
        "SubmissionSubmitRequest" => {
            decode_invoke_args::<kanban_dto::SubmissionSubmitRequest>(request).is_err()
        }
        "SpecCreateRequest" => decode_invoke_args::<SpecCreateRequest>(request).is_err(),
        "SpecContentUpdateRequest" => {
            decode_invoke_args::<SpecContentUpdateRequest>(request).is_err()
        }
        "SpecVersionApproveRequest" => {
            decode_invoke_args::<SpecVersionApproveRequest>(request).is_err()
        }
        "SpecVersionSupersedeRequest" => {
            decode_invoke_args::<SpecVersionSupersedeRequest>(request).is_err()
        }
        "SpecPlanJoinRequest" => decode_invoke_args::<SpecPlanJoinRequest>(request).is_err(),
        "SpecExecutionMoveRequest" => {
            decode_invoke_args::<SpecExecutionMoveRequest>(request).is_err()
        }
        "SpecListQuery" => decode_invoke_args::<SpecListQuery>(request).is_err(),
        "SpecGetQuery" => decode_invoke_args::<SpecGetQuery>(request).is_err(),
        "SpecVersionGetQuery" => decode_invoke_args::<SpecVersionGetQuery>(request).is_err(),
        "SpecCoverageCheckQuery" => decode_invoke_args::<SpecCoverageCheckQuery>(request).is_err(),
        "SpecCoverageMatrixQuery" => {
            decode_invoke_args::<SpecCoverageMatrixQuery>(request).is_err()
        }
        "TicketSpecMoveRequest" => decode_invoke_args::<TicketSpecMoveRequest>(request).is_err(),
        "TicketGraphProposeRequest" => {
            decode_invoke_args::<TicketGraphProposeRequest>(request).is_err()
        }
        "TicketGraphApproveRequest" => {
            decode_invoke_args::<TicketGraphApproveRequest>(request).is_err()
        }
        "TicketGraphListQuery" => decode_invoke_args::<TicketGraphListQuery>(request).is_err(),
        "TicketCreateRequest" => decode_invoke_args::<TicketCreateRequest>(request).is_err(),
        "TicketBugQualifyRequest" => {
            decode_invoke_args::<TicketBugQualifyRequest>(request).is_err()
        }
        "TicketBugFactsRequest" => decode_invoke_args::<TicketBugFactsRequest>(request).is_err(),
        "TicketListQuery" => decode_invoke_args::<TicketListQuery>(request).is_err(),
        "TicketTransitionsQuery" => decode_invoke_args::<TicketTransitionsQuery>(request).is_err(),
        "TicketGetQuery" => decode_invoke_args::<TicketGetQuery>(request).is_err(),
        "TicketDependencyAddRequest" => {
            decode_invoke_args::<TicketDependencyAddRequest>(request).is_err()
        }
        "TicketDependencyRemoveRequest" => {
            decode_invoke_args::<TicketDependencyRemoveRequest>(request).is_err()
        }
        "TicketBlockerAddRequest" => {
            decode_invoke_args::<TicketBlockerAddRequest>(request).is_err()
        }
        "TicketBlockerRemoveRequest" => {
            decode_invoke_args::<TicketBlockerRemoveRequest>(request).is_err()
        }
        "TicketDependenciesQuery" => {
            decode_invoke_args::<TicketDependenciesQuery>(request).is_err()
        }
        "TicketReadinessQuery" => decode_invoke_args::<TicketReadinessQuery>(request).is_err(),
        "TicketAssignRequest" => decode_invoke_args::<TicketAssignRequest>(request).is_err(),
        "TicketTransitionRequest" => {
            decode_invoke_args::<TicketTransitionRequest>(request).is_err()
        }
        "TicketParkRequest" => decode_invoke_args::<TicketParkRequest>(request).is_err(),
        "TicketUnparkRequest" => decode_invoke_args::<TicketUnparkRequest>(request).is_err(),
        "TicketScheduleRequest" => decode_invoke_args::<TicketScheduleRequest>(request).is_err(),
        "TicketCancelRequest" => decode_invoke_args::<TicketCancelRequest>(request).is_err(),
        "TicketReviewRequest" => decode_invoke_args::<TicketReviewRequest>(request).is_err(),
        "TicketReviewConfigureRequest" => {
            decode_invoke_args::<TicketReviewConfigureRequest>(request).is_err()
        }
        "TicketReviewConfigQuery" => {
            decode_invoke_args::<TicketReviewConfigQuery>(request).is_err()
        }
        "TicketPrioritiseRequest" => {
            decode_invoke_args::<TicketPrioritiseRequest>(request).is_err()
        }
        "TicketEditRequest" => decode_invoke_args::<TicketEditRequest>(request).is_err(),
        "TicketEmergencyOverrideRequest" => {
            decode_invoke_args::<TicketEmergencyOverrideRequest>(request).is_err()
        }
        "TicketReassignRequest" => decode_invoke_args::<TicketReassignRequest>(request).is_err(),
        "ProfileDefineRequest" => decode_invoke_args::<ProfileDefineRequest>(request).is_err(),
        "ProfileUpdateRequest" => decode_invoke_args::<ProfileUpdateRequest>(request).is_err(),
        "ProfileRetireRequest" => decode_invoke_args::<ProfileRetireRequest>(request).is_err(),
        "ProfileListQuery" => decode_invoke_args::<ProfileListQuery>(request).is_err(),
        "ProfileGetQuery" => decode_invoke_args::<ProfileGetQuery>(request).is_err(),
        "WorkspaceRegisterRequest" => {
            decode_invoke_args::<WorkspaceRegisterRequest>(request).is_err()
        }
        "WorkspaceObserveRequest" => {
            decode_invoke_args::<WorkspaceObserveRequest>(request).is_err()
        }
        "WorkspaceRetireRequest" => decode_invoke_args::<WorkspaceRetireRequest>(request).is_err(),
        "LaneCreateRequest" => decode_invoke_args::<LaneCreateRequest>(request).is_err(),
        "LaneWorkspaceAssignRequest" => {
            decode_invoke_args::<LaneWorkspaceAssignRequest>(request).is_err()
        }
        "LaneWorkspaceReleaseRequest" => {
            decode_invoke_args::<LaneWorkspaceReleaseRequest>(request).is_err()
        }
        "LaneTicketAssignRequest" => {
            decode_invoke_args::<LaneTicketAssignRequest>(request).is_err()
        }
        "LaneTicketReleaseRequest" => {
            decode_invoke_args::<LaneTicketReleaseRequest>(request).is_err()
        }
        "LaneListQuery" => decode_invoke_args::<LaneListQuery>(request).is_err(),
        "CloneAdoptRequest" => {
            decode_invoke_args::<kanban_dto::CloneAdoptRequest>(request).is_err()
        }
        "CloneRecoveriesQuery" => {
            decode_invoke_args::<kanban_dto::CloneRecoveriesQuery>(request).is_err()
        }
        "CloneCreateRequest" => decode_invoke_args::<CloneCreateRequest>(request).is_err(),
        "CloneRemoveRequest" => decode_invoke_args::<CloneRemoveRequest>(request).is_err(),
        "ExportRenderRequest" => decode_invoke_args::<ExportRenderRequest>(request).is_err(),
        "ExportDriftQuery" => decode_invoke_args::<ExportDriftQuery>(request).is_err(),
        "BoardGlobalQuery" => decode_invoke_args::<BoardGlobalQuery>(request).is_err(),
        "ViewListQuery" => decode_invoke_args::<ViewListQuery>(request).is_err(),
        "ViewCreateRequest" => decode_invoke_args::<ViewCreateRequest>(request).is_err(),
        "ViewUpdateRequest" => decode_invoke_args::<ViewUpdateRequest>(request).is_err(),
        "ViewRenameRequest" => decode_invoke_args::<ViewRenameRequest>(request).is_err(),
        "ViewRemoveRequest" => decode_invoke_args::<ViewRemoveRequest>(request).is_err(),
        "SearchGlobalQuery" => decode_invoke_args::<SearchGlobalQuery>(request).is_err(),
        "ShellPreferencesQuery" => decode_invoke_args::<ShellPreferencesQuery>(request).is_err(),
        "ShellPreferencesUpdateRequest" => {
            decode_invoke_args::<ShellPreferencesUpdateRequest>(request).is_err()
        }
        "IssueSaveRequest" => decode_invoke_args::<IssueSaveRequest>(request).is_err(),
        "IssueGetQuery" => decode_invoke_args::<IssueGetQuery>(request).is_err(),
        "IssueListQuery" => decode_invoke_args::<IssueListQuery>(request).is_err(),
        "IssueWorkflowStatesQuery" => {
            decode_invoke_args::<IssueWorkflowStatesQuery>(request).is_err()
        }
        "IssueLabelsQuery" => decode_invoke_args::<IssueLabelsQuery>(request).is_err(),
        "IssueMilestonesQuery" => decode_invoke_args::<IssueMilestonesQuery>(request).is_err(),
        "IssueProjectsQuery" => decode_invoke_args::<IssueProjectsQuery>(request).is_err(),
        "IssueCreateLabelRequest" => {
            decode_invoke_args::<IssueCreateLabelRequest>(request).is_err()
        }
        "IssueCreateMilestoneRequest" => {
            decode_invoke_args::<IssueCreateMilestoneRequest>(request).is_err()
        }
        "IssueRetireLabelRequest" => {
            decode_invoke_args::<IssueRetireLabelRequest>(request).is_err()
        }
        "IssueUpdateProjectSettingsRequest" => {
            decode_invoke_args::<IssueUpdateProjectSettingsRequest>(request).is_err()
        }
        "WorkspaceListQuery" => decode_invoke_args::<WorkspaceListQuery>(request).is_err(),
        other => panic!("no unknown-field arm for {other}"),
    };
    assert!(refused, "{schema} should reject unknown request fields");
}

#[test]
fn commands_refuse_unknown_request_fields() {
    for operation in exposed_operations() {
        let mut request = sample_request(operation.request_schema);
        request
            .as_object_mut()
            .expect("sample requests are objects")
            .insert("definitely_unknown".to_owned(), json!(true));
        assert_unknown_fields_refused(operation.request_schema, request);
    }
}

#[test]
fn commands_timeline_query_fixture_matches_production_and_refuses_unknown_fields() {
    assert_eq!(
        sample_request("TimelineQuery"),
        production_timeline_query_fixture(),
        "the catalogue forwarding fixture must match the production TimelineQuery shape"
    );

    let mut request = production_timeline_query_fixture();
    request
        .as_object_mut()
        .expect("the production timeline query is an object")
        .insert("definitely_unknown".to_owned(), json!(true));
    assert_unknown_fields_refused("TimelineQuery", request);
}
