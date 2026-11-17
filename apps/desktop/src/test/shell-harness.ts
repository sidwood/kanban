// The transport the shell and board specs mount over: every query a
// route can spend is answered with a small, steerable fixture, and
// every command is recorded. Nothing here is production code.
import { vi } from 'vitest'
import type {
  AttentionListResponse,
  BoardFilter,
  BoardFilterOptions,
  BoardGlobalCard,
  BoardGlobalResponse,
  CriterionBindingRecord,
  EvidenceRecord,
  FindingRecord,
  HealthResponse,
  IssueRecord,
  KanbanLiveEvent,
  LaneRecord,
  ReviewExecutionRecord,
  ReviewHumanSubmitRequest,
  ShellPreferencesRecord,
  ShellPreferencesUpdateRequest,
  ProjectRecord,
  RunRecord,
  SavedViewRecord,
  TicketDependenciesResponse,
  TicketReadinessResponse,
  TicketRecord,
  WorkspaceRecord,
} from '@kanban/contracts'
import { legacyStateToWorkflowName } from '../stores/issue-workflow'
import type { IShellTransport } from '../core/transport'
import { ReviewCore } from './review-core'

export const coreProject: ProjectRecord = {
  id: 1,
  code: 'CORE',
  name: 'Control plane',
  repository: '/repositories/kanban',
  seed_workspace: '/workspaces/kanban.seed',
  default_branch: 'main',
  herdr_session: 'kanban-main',
  herdr_workspace: 'kanban.seed',
  initiative_id: null,
  archived: false,
  counters: { plan: 0, spec: 0, ticket: 0 },
  version: 1,
}

export const edgeProject: ProjectRecord = {
  ...coreProject,
  id: 2,
  code: 'EDGE',
  name: 'Edge tooling',
}

export const ticket = (overrides: Partial<TicketRecord> = {}): TicketRecord => ({
  id: 7,
  project_id: 1,
  number: 12,
  kind: 'task',
  priority: 'normal',
  state: 'ready',
  spec_id: null,
  title: 'Archive the old exports',
  slice: null,
  criteria: [],
  bug: null,
  subtype: 'operational',
  mode: 'human',
  completion: ['The old exports are archived.'],
  scheduled_for: null,
  due: null,
  profile: null,
  version: 3,
  ...overrides,
})

const GROUP_OF: Record<TicketRecord['state'], BoardGlobalCard['group'] | null> = {
  draft: 'draft',
  parked: 'backlog',
  blocked: 'backlog',
  scheduled: 'backlog',
  ready: 'backlog',
  active: 'current',
  in_review: 'review',
  approved: 'staged',
  landing: 'staged',
  done: 'done',
  cancelled: null,
  superseded: null,
  duplicate: null,
}

// The canonical lifecycle, as the core's own table fixes it: what a
// human drag may reach from each state.
const LEGAL_TARGETS: Record<TicketRecord['state'], TicketRecord['state'][]> = {
  draft: ['parked', 'blocked', 'scheduled', 'ready'],
  parked: ['ready'],
  blocked: ['parked', 'ready'],
  scheduled: ['parked', 'ready'],
  ready: ['parked', 'active'],
  active: ['in_review'],
  in_review: ['active', 'approved'],
  approved: ['landing'],
  landing: ['done'],
  done: [],
  cancelled: [],
  superseded: [],
  duplicate: [],
}

const PRIORITY_RANK = { urgent: 0, high: 1, normal: 2, low: 3 }
const READINESS_RANK: Record<TicketRecord['state'], number> = {
  draft: 0,
  parked: 1,
  blocked: 2,
  scheduled: 3,
  ready: 4,
  active: 5,
  in_review: 6,
  approved: 7,
  landing: 8,
  done: 9,
  cancelled: -1,
  superseded: -1,
  duplicate: -1,
}

/** The projection the core would return: grouped by the fixed
 * mapping, terminal states left out, in the canonical order —
 * priority, then readiness, then number. */
export function projection(
  tickets: readonly TicketRecord[],
  extras: Partial<Record<number, Partial<BoardGlobalCard>>> = {},
): BoardGlobalCard[] {
  return [...tickets]
    .sort(
      (a, b) =>
        PRIORITY_RANK[a.priority] - PRIORITY_RANK[b.priority] ||
        READINESS_RANK[b.state] - READINESS_RANK[a.state] ||
        a.number - b.number,
    )
    .flatMap((entry) => {
      const group = GROUP_OF[entry.state]
      if (group === null) return []
      return [
        {
          group,
          project_code: entry.project_id === 2 ? 'EDGE' : 'CORE',
          spec_number: null,
          lane_id: null,
          ticket: entry,
          ...extras[entry.id],
        },
      ]
    })
}

export const boardOptions: BoardFilterOptions = {
  initiatives: [{ id: 1, label: 'Personal tooling' }],
  projects: [
    { id: 1, label: 'CORE — Control plane' },
    { id: 2, label: 'EDGE — Edge tooling' },
  ],
  plans: [{ id: 3, label: 'CORE-P1' }],
  specs: [{ id: 4, label: 'CORE-S9 · Serve the lifecycle command surface' }],
  lanes: [{ id: 5, label: 'CORE lane 5' }],
  profiles: ['standard', 'deep'],
  attention: ['blocker', 'stale_run'],
}

function defaultView(id: number, scope: SavedViewRecord['scope']): SavedViewRecord {
  return {
    id,
    name: 'All work',
    scope,
    filter: scope === 'global' ? {} : { projects: [scope.project] },
    expanded_groups: [],
    hidden_columns: ['draft'],
    mode: 'board',
    done_placement: 'column',
    sorting: 'priority',
    is_default: true,
    version: 1,
  }
}

export function defaultViews(): SavedViewRecord[] {
  return [
    defaultView(1, 'global'),
    defaultView(2, { project: 1 }),
    defaultView(3, { project: 2 }),
  ]
}

/** A healthy core, every component reporting. */
export function healthy(): HealthResponse {
  return {
    connected: true,
    service_version: '0.1.0',
    service: { started_at: '2026-09-13T09:00:00Z' },
    database: { journal_mode: 'wal', last_change_at: null, schema_version: 1 },
    scheduler: { last_backup_success_at: null },
    mcp: { exposed_tools: 0 },
    herdr: { connection_diagnostic: null, sessions: [] },
    workspaces: {
      by_health: { assigned: 0, available: 0, dirty: 0, missing: 0, retired: 0, unobserved: 0 },
      last_change_at: null,
    },
  }
}

export interface IHarnessOptions {
  tickets?: readonly TicketRecord[]
  extras?: Partial<Record<number, Partial<BoardGlobalCard>>>
  projects?: readonly ProjectRecord[]
  views?: readonly SavedViewRecord[]
  blockers?: Record<number, TicketReadinessResponse['blocked_by']>
  runs?: readonly RunRecord[]
  attention?: AttentionListResponse['items']
  health?: HealthResponse | null
  /** The shell arrangement the core already holds. */
  preferences?: ShellPreferencesRecord
  /** The registered dependencies and external blockers the core
   * holds per Ticket. */
  dependencies?: Record<number, Omit<TicketDependenciesResponse, 'ticket_id' | 'version'>>
  /** The criterion evidence bindings the core holds per Ticket. */
  bindings?: Record<number, CriterionBindingRecord[]>
  /** The Lanes and Workspaces of the Projects on the board. */
  lanes?: readonly LaneRecord[]
  workspaces?: readonly WorkspaceRecord[]
  /** The review executions the core holds. History, revalidation and
   * the audit a verdict appends are derived from them exactly as the
   * core derives them; none of the three can be authored by hand. */
  reviews?: readonly ReviewExecutionRecord[]
  /** The findings and evidence the core holds, filtered on read the
   * way the core filters them. */
  findings?: readonly FindingRecord[]
  evidence?: readonly EvidenceRecord[]
  /** Queries answered by hand instead of the fixture. */
  override?: (name: string, request: unknown) => Promise<unknown> | undefined
}

export interface IHarness {
  transport: IShellTransport
  query: ReturnType<typeof vi.fn>
  command: ReturnType<typeof vi.fn>
  /** The views the harness serves; a view.update or view.create
   * updates it, so a reload sees what was saved. */
  views: SavedViewRecord[]
  /** The Tickets the core holds; a test changes this to change what
   * the authoritative projection would answer next. */
  tickets: TicketRecord[]
  /** The shell arrangement the core holds; an update replaces it, so
   * a fresh mount reads back what was written. */
  preferences: () => ShellPreferencesRecord
  connection: (state: 'connected' | 'disconnected') => void
  /** Deliver one ordered live event to every subscriber, as the
   * shell's event stream would. */
  emit: (event: KanbanLiveEvent) => void
  /** The review executions, history and audit the core holds, so a
   * spec can read back what a command actually committed. */
  reviews: ReviewCore
}

/** A core refusal reaches the caller as a rejected promise, the way
 * the shell's transport delivers one. */
function settle<T>(answer: () => T): Promise<T> {
  try {
    return Promise.resolve(answer())
  } catch (refusal) {
    return Promise.reject(refusal)
  }
}

/** Whether one ticket passes one wire filter, the way the core
 * would judge the axes the specs exercise. */
function admits(filter: BoardFilter, entry: TicketRecord, extras: Partial<BoardGlobalCard>): boolean {
  if (filter.projects?.length && !filter.projects.includes(entry.project_id)) return false
  if (filter.kinds?.length && !filter.kinds.includes(entry.kind)) return false
  if (filter.states?.length && !filter.states.includes(entry.state)) return false
  if (filter.priorities?.length && !filter.priorities.includes(entry.priority)) return false
  if (filter.profiles?.length && !filter.profiles.includes(entry.profile ?? '')) return false
  if (filter.lanes?.length && !filter.lanes.includes(extras.lane_id ?? -1)) return false
  if (filter.initiatives?.length) return false
  if (filter.attention?.length) return false
  if (filter.plans?.length) return false
  if (filter.specs?.length) return false
  return true
}

/** The issue record the fake core answers for one Ticket, its
 * priority carried over from the legacy column. */
export function issueOf(found: TicketRecord, identifier: string): IssueRecord {
  return {
    identifier,
    ticket_id: found.id,
    project_id: found.project_id,
    title: found.title ?? found.slice ?? 'Untitled',
    description: found.slice ?? found.title ?? '',
    priority: found.priority === 'urgent' ? 1 : found.priority === 'high' ? 2 : found.priority === 'low' ? 4 : 3,
    state: legacyStateToWorkflowName(found.state),
    state_type: 'backlog',
    labels: [],
    relations: [],
    state_history: [
      {
        state: legacyStateToWorkflowName(found.state),
        state_type: 'backlog',
        started_at: '2026-01-01T00:00:00Z',
        ended_at: null,
      },
    ],
    due_date: found.due,
    milestone_id: null,
    parent: null,
    children: [],
    sub_issues: null,
    created_at: '2026-01-01T00:00:00Z',
    updated_at: '2026-01-01T00:00:00Z',
    url: `kanban://issue/${identifier}`,
    version: found.version,
  }
}

export function harness(options: IHarnessOptions = {}): IHarness {
  const tickets: TicketRecord[] = [...(options.tickets ?? [])]
  const extras = options.extras ?? {}
  const projects = options.projects ?? [coreProject, edgeProject]
  const views: SavedViewRecord[] = [...(options.views ?? defaultViews())]
  const runs = options.runs ?? []
  const reviews = new ReviewCore(options.reviews ?? [])
  let preferences: ShellPreferencesRecord = options.preferences ?? {
    rail_open: true,
    collapsed_columns: [],
    version: 0,
  }
  const connectionHandlers: Array<(state: 'connected' | 'disconnected') => void> = []
  const query = vi.fn((name: string, request: unknown): Promise<unknown> => {
    const overridden = options.override?.(name, request)
    if (overridden !== undefined) return overridden
    switch (name) {
      case 'health.get':
        return options.health === null
          ? Promise.reject({ code: 'unavailable', message: 'the core is offline' })
          : Promise.resolve(options.health ?? healthy())
      case 'project.list':
        return Promise.resolve({ projects })
      case 'view.list':
        return Promise.resolve({ views: [...views] })
      case 'attention.list':
        return Promise.resolve({ items: options.attention ?? [] })
      case 'board.global': {
        const { filter } = request as { filter: BoardFilter }
        const selected = tickets.filter((entry) => admits(filter, entry, extras[entry.id] ?? {}))
        return Promise.resolve({
          cards: projection(selected, extras),
          options: boardOptions,
        } satisfies BoardGlobalResponse)
      }
      case 'ticket.readiness': {
        const { ticket_id } = request as { ticket_id: number }
        const blocked_by = options.blockers?.[ticket_id] ?? []
        return Promise.resolve({
          blocked_by,
          ready: blocked_by.length === 0,
          state: 'ready',
          ticket_id,
        } satisfies TicketReadinessResponse)
      }
      case 'run.list': {
        const { project_id } = request as { project_id: number }
        return Promise.resolve({
          project_id,
          runs: runs.filter((run) => run.project_id === project_id),
        })
      }
      case 'ticket.get': {
        const { ticket_id } = request as { ticket_id: number }
        const found = tickets.find((entry) => entry.id === ticket_id)
        return found
          ? Promise.resolve(found)
          : Promise.reject({ code: 'not_found', message: `ticket ${ticket_id}` })
      }
      case 'timeline.query': {
        const { scope } = request as { scope: 'global' | { project: number } }
        return Promise.resolve({
          events: scope === 'global' ? [] : reviews.timeline(scope.project),
        })
      }
      case 'search.global':
        return Promise.resolve({ hits: [] })
      case 'initiative.list':
        return Promise.resolve({ initiatives: [] })
      case 'profile.list':
        return Promise.resolve({ profiles: [] })
      case 'plan.list':
        return Promise.resolve({ plans: [] })
      case 'spec.list':
        return Promise.resolve({ specs: [] })
      case 'workspace.list': {
        const { project_id } = request as { project_id: number }
        return Promise.resolve({
          workspaces: (options.workspaces ?? []).filter(
            (entry) => entry.project_id === project_id,
          ),
        })
      }
      case 'lane.list': {
        const { project_id } = request as { project_id: number }
        return Promise.resolve({
          lanes: (options.lanes ?? []).filter((entry) => entry.project_id === project_id),
        })
      }
      case 'ticket.dependencies': {
        const { ticket_id } = request as { ticket_id: number }
        const held = options.dependencies?.[ticket_id]
        return Promise.resolve({
          ticket_id,
          version: tickets.find((entry) => entry.id === ticket_id)?.version ?? 1,
          dependencies: held?.dependencies ?? [],
          blockers: held?.blockers ?? [],
        } satisfies TicketDependenciesResponse)
      }
      case 'review.history': {
        const { ticket_id } = request as { ticket_id: number }
        return Promise.resolve(reviews.history(ticket_id))
      }
      case 'review.latest': {
        const { ticket_id } = request as { ticket_id: number }
        return Promise.resolve(reviews.latest(ticket_id))
      }
      case 'review.get': {
        const { review_id } = request as { review_id: number }
        return settle(() => reviews.get(review_id))
      }
      case 'finding.list': {
        const { project_id } = request as { project_id: number }
        return Promise.resolve({
          project_id,
          findings: (options.findings ?? []).filter((entry) => entry.project_id === project_id),
        })
      }
      case 'evidence.list': {
        const { project_id, entity_kind, entity_id } = request as {
          project_id: number
          entity_kind?: string | null
          entity_id?: string | null
        }
        return Promise.resolve({
          evidence: (options.evidence ?? []).filter(
            (entry) =>
              entry.project_id === project_id &&
              (entity_kind == null || entry.entity_kind === entity_kind) &&
              (entity_id == null || entry.entity_id === entity_id),
          ),
        })
      }
      case 'ticket.list':
        return Promise.resolve({ tickets: [] })
      case 'ticket.review.config':
        return Promise.resolve({ config: null })
      case 'issue.list_workflow_states':
        return Promise.resolve({
          states: [
            { name: 'Draft', state_type: 'backlog' },
            { name: 'Parked', state_type: 'backlog' },
            { name: 'Blocked', state_type: 'backlog' },
            { name: 'Scheduled', state_type: 'backlog' },
            { name: 'Ready', state_type: 'backlog' },
            { name: 'Active', state_type: 'started' },
            { name: 'In Review', state_type: 'started' },
            { name: 'Approved', state_type: 'started' },
            { name: 'Landing', state_type: 'started' },
            { name: 'Done', state_type: 'completed' },
            { name: 'Cancelled', state_type: 'canceled' },
            { name: 'Superseded', state_type: 'canceled' },
            { name: 'Duplicate', state_type: 'canceled' },
          ],
        })
      case 'issue.list_milestones':
        return Promise.resolve({ milestones: [] })
      case 'issue.list_labels':
        return Promise.resolve({ labels: [] })
      case 'issue.get': {
        const { identifier } = request as { identifier: string }
        const number = Number(identifier.split('-').pop())
        const code = identifier.slice(0, identifier.lastIndexOf('-'))
        const project = code === edgeProject.code ? edgeProject : coreProject
        const found =
          tickets.find((entry) => entry.project_id === project.id && entry.number === number) ??
          tickets.find((entry) => entry.number === number)
        if (!found) {
          return Promise.reject({ code: 'not_found', message: identifier })
        }
        return Promise.resolve(issueOf(found, identifier))
      }
      case 'issue.list': {
        const { project_id, cursor, limit } = request as {
          project_id: number
          cursor?: string | null
          limit?: number
        }
        const code = project_id === edgeProject.id ? edgeProject.code : coreProject.code
        const listed = tickets
          .filter((entry) => entry.project_id === project_id)
          .sort((left, right) => right.id - left.id)
        const start = cursor ? listed.findIndex((entry) => String(entry.id) === cursor) + 1 : 0
        const size = limit || 50
        const page = listed.slice(start, start + size)
        return Promise.resolve({
          issues: page.map((entry) => issueOf(entry, `${code}-${entry.number}`)),
          next_cursor:
            start + size < listed.length ? String(page[page.length - 1]!.id) : null,
        })
      }
      case 'comment.list':
        return Promise.resolve({ comments: [] })
      case 'ticket.transitions': {
        const { ticket_id } = request as { ticket_id: number }
        const found = tickets.find((entry) => entry.id === ticket_id)
        if (!found) return Promise.reject({ code: 'not_found', message: `ticket ${ticket_id}` })
        // Only a Task answers a human drag; the readiness gate the
        // core also applies is not exercised by these fixtures.
        return Promise.resolve({
          ticket_id,
          state: found.state,
          targets: found.kind === 'task' ? LEGAL_TARGETS[found.state] : [],
        })
      }
      case 'criterion.bindings': {
        const { ticket_id } = request as { ticket_id: number }
        return Promise.resolve({ bindings: options.bindings?.[ticket_id] ?? [] })
      }
      case 'shell.preferences':
        return Promise.resolve({ ...preferences })
      default:
        return Promise.resolve({})
    }
  })
  const command = vi.fn((name: string, request: unknown): Promise<unknown> => {
    const body = request as Record<string, unknown>
    if (name === 'view.update') {
      const standing = views.find((view) => view.id === body.view_id)
      if (!standing) return Promise.reject({ code: 'not_found', message: 'view' })
      const updated = { ...standing, ...body, version: standing.version + 1 } as SavedViewRecord
      delete (updated as unknown as Record<string, unknown>).mutation
      delete (updated as unknown as Record<string, unknown>).view_id
      views.splice(views.indexOf(standing), 1, updated)
      return Promise.resolve(updated)
    }
    if (name === 'view.create') {
      const created = {
        id: 21,
        is_default: false,
        version: 1,
        ...body,
      } as unknown as SavedViewRecord
      delete (created as unknown as Record<string, unknown>).mutation
      views.push(created)
      return Promise.resolve(created)
    }
    if (name === 'shell.preferences.update') {
      const update = request as ShellPreferencesUpdateRequest
      if (update.mutation.optimistic_version !== preferences.version) {
        return Promise.reject({ code: 'stale_version', message: 'the arrangement moved on' })
      }
      preferences = {
        rail_open: update.rail_open,
        collapsed_columns: update.collapsed_columns ?? [],
        version: preferences.version + 1,
      }
      return Promise.resolve({ ...preferences })
    }
    if (name === 'ticket.create') {
      const created = ticket({
        id: 500 + tickets.length,
        number: 90 + tickets.length,
        project_id: (body.project_id as number) ?? 1,
        kind: (body.kind as TicketRecord['kind']) ?? 'bug',
        priority: (body.priority as TicketRecord['priority']) ?? 'normal',
        state: 'draft',
        title: (body.title as string | undefined) ?? null,
        slice: (body.slice as string | undefined) ?? null,
        criteria: (body.criteria as TicketRecord['criteria'] | undefined) ?? [],
        completion: (body.completion as string[] | undefined) ?? [],
        subtype: (body.subtype as TicketRecord['subtype']) ?? null,
        mode: (body.mode as TicketRecord['mode']) ?? null,
        version: 1,
      })
      // The core keeps what it minted, so a fresh read sees it.
      tickets.push(created)
      return Promise.resolve(created)
    }
    if (name === 'ticket.park' || name === 'ticket.unpark' || name === 'ticket.emergency.override') {
      const { ticket_id } = body as { ticket_id: number }
      const found = tickets.find((entry) => entry.id === ticket_id)
      if (!found) return Promise.reject({ code: 'not_found', message: `ticket ${ticket_id}` })
      const to =
        name === 'ticket.park'
          ? ('parked' as const)
          : name === 'ticket.unpark'
            ? ('ready' as const)
            : (body.to as TicketRecord['state'])
      const moved = { ...found, state: to, version: found.version + 1 }
      tickets.splice(tickets.indexOf(found), 1, moved)
      return Promise.resolve(moved)
    }
    if (name === 'review.human.submit') {
      return settle(() => reviews.humanSubmit(request as ReviewHumanSubmitRequest))
    }
    if (name === 'issue.save') {
      const projectId = body.project_id as number | undefined
      const title = body.title as string | undefined
      const expected = (body.mutation as { optimistic_version: number }).optimistic_version
      const stale = (current: number): Promise<never> =>
        Promise.reject({
          code: 'stale_version',
          message: `optimistic version ${expected} is stale; the aggregate is at version ${current}`,
          current_version: current,
        })
      if (!body.identifier && projectId != null && title) {
        if (expected !== 0) return stale(0)
        const code = projectId === edgeProject.id ? edgeProject.code : coreProject.code
        const number = 90 + tickets.length
        const created = ticket({
          id: 500 + tickets.length,
          number,
          project_id: projectId,
          title,
          state: 'draft',
        })
        tickets.push(created)
        const identifier = `${code}-${number}`
        return Promise.resolve({
          identifier,
          ticket_id: created.id,
          url: `kanban://issue/${identifier}`,
        })
      }
      const identifier = body.identifier as string
      const stateName = body.state as string
      const number = Number(identifier.split('-').pop())
      const code = identifier.slice(0, identifier.lastIndexOf('-'))
      const project = code === edgeProject.code ? edgeProject : coreProject
      const found =
        tickets.find((entry) => entry.project_id === project.id && entry.number === number) ??
        tickets.find((entry) => entry.number === number) ??
        tickets.find((entry) => entry.id === (body.ticket_id as number | undefined))
      if (found && expected !== found.version) return stale(found.version)
      const project_id = found?.project_id ?? project.id
      const legacy =
        stateName === 'Active'
          ? 'active'
          : stateName === 'Done'
            ? 'done'
            : stateName === 'Draft'
              ? 'draft'
              : stateName === 'Ready'
                ? 'ready'
                : stateName === 'Parked'
                  ? 'parked'
                  : found?.state ?? 'ready'
      const moved = found
        ? { ...found, state: legacy as TicketRecord['state'], version: found.version + 1 }
        : ticket({ number, project_id, state: legacy as TicketRecord['state'] })
      if (found) {
        tickets.splice(tickets.indexOf(found), 1, moved)
      } else {
        tickets.push(moved)
      }
      return Promise.resolve({ identifier, ticket_id: moved.id, url: `kanban://issue/${identifier}` })
    }
    if (name === 'ticket.transition') {
      const { ticket_id, to } = body as { ticket_id: number; to: TicketRecord['state'] }
      const found = tickets.find((entry) => entry.id === ticket_id) ?? ticket()
      const moved = { ...found, state: to, version: found.version + 1 }
      // The core keeps the move, so the next projection reads it.
      const position = tickets.indexOf(found)
      if (position >= 0) tickets.splice(position, 1, moved)
      return Promise.resolve(moved)
    }
    return Promise.resolve({})
  })
  const eventHandlers: Array<(event: KanbanLiveEvent) => void> = []
  const transport = {
    query,
    command,
    subscribe: (handler: (event: KanbanLiveEvent) => void) => {
      eventHandlers.push(handler)
      return () => {
        const index = eventHandlers.indexOf(handler)
        if (index >= 0) eventHandlers.splice(index, 1)
      }
    },
    onConnectionChange: (handler: (state: 'connected' | 'disconnected') => void) => {
      connectionHandlers.push(handler)
      return () => {
        const index = connectionHandlers.indexOf(handler)
        if (index >= 0) connectionHandlers.splice(index, 1)
      }
    },
  } as unknown as IShellTransport
  return {
    transport,
    query,
    command,
    views,
    tickets,
    preferences: () => ({ ...preferences }),
    connection: (state) => {
      for (const handler of [...connectionHandlers]) handler(state)
    },
    emit: (event) => {
      for (const handler of [...eventHandlers]) handler(event)
    },
    reviews,
  }
}
