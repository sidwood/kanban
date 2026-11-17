// The card regions and their chips, rendered from real Tickets: every
// card shows number, kind, title, Project code, priority, and
// progress, and each kind adds its own chips from the closed
// vocabulary (KAN-T26-AC1, KAN-T26-AC2, KAN-T26-AC3). The Spec and
// Lane chips wear what the board projection resolved beside the
// Ticket; the reviewers chip wears the slots configured on an
// Implementation.
import { mount, flushPromises } from '@vue/test-utils'
import type { VueWrapper } from '@vue/test-utils'
import { createPinia } from 'pinia'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import type { IssueMilestoneRecord, IssueRecord, TicketRecord } from '@kanban/contracts'
import router from '../router'
import { kanbanTransportKey } from '../core/transport'
import { accessibleName, namesOf, roleOf } from '../test/accessible'
import { harness, ticket } from '../test/shell-harness'
import type { HarnessOptions } from '../test/shell-harness'
import BoardView from './BoardView.vue'

// One card per kind, each carrying the facts its chips resolve.
function boardTickets(): TicketRecord[] {
  return [
    ticket({
      id: 7,
      number: 12,
      state: 'ready',
      priority: 'high',
      scheduled_for: '2026-09-12T09:00:00Z',
    }),
    ticket({
      id: 8,
      number: 13,
      kind: 'implementation',
      state: 'active',
      priority: 'urgent',
      title: null,
      slice: 'Serve the lifecycle command surface',
      spec_id: 4,
      criteria: [
        { outcome: 'The commands are served.', stories: ['CORE-S4-US2'] },
        { outcome: 'The client drives them.', stories: ['CORE-S4-US2'] },
        { outcome: 'The core refuses misuse.', stories: ['CORE-S4-US3'] },
      ],
      subtype: null,
      mode: null,
      completion: [],
      profile: 'glm-implementer',
      version: 5,
    }),
    ticket({
      id: 9,
      number: 14,
      kind: 'bug',
      state: 'approved',
      title: 'Clone guard misses a dirty tree',
      criteria: [],
      bug: {
        actual_behaviour: 'The guard lands a dirty tree.',
        evidence_ids: [],
        external_references: [],
        occurrence_snapshots: [],
        qualification: {
          affected_scope: 'The clone guard',
          criteria: [
            { outcome: 'A dirty tree is refused.', stories: ['CORE-S6-US2'] },
            { outcome: 'The refusal is recorded.', stories: ['CORE-S6-US2'] },
          ],
          environment: 'macOS 15',
          expected_behaviour: 'A dirty tree is refused.',
          frequency: 'Intermittent',
          reproduction: 'Claim a dirty clone.',
          risk: 'Landing over uncommitted work.',
          severity: 'high',
          verification_steps: [{ command: 'git status' }],
        },
        reporter_evidence: 'A landing run failed',
      },
      subtype: null,
      mode: null,
      completion: [],
      profile: 'glm-triage',
      version: 2,
    }),
  ]
}

// What the projection resolved beside the Implementation: Spec 4 is
// this Project's ninth, and Lane 3 holds the Ticket.
const boardExtras: HarnessOptions['extras'] = { 8: { spec_number: 9, lane_id: 3 } }

const mountedBoards: VueWrapper[] = []

async function mounted(options: HarnessOptions = {}) {
  const shell = harness({ tickets: boardTickets(), extras: boardExtras, ...options })
  await router.push('/projects/1/board')
  await router.isReady()
  const wrapper = mount(BoardView, {
    attachTo: document.body,
    global: {
      plugins: [createPinia(), router],
      provide: { [kanbanTransportKey as symbol]: shell.transport },
    },
  })
  mountedBoards.push(wrapper)
  await flushPromises()
  return { wrapper, ...shell }
}

beforeEach(() => {
  localStorage.clear()
  document.documentElement.classList.remove('dark')
})

afterEach(() => {
  for (const wrapper of mountedBoards.splice(0)) wrapper.unmount()
  document.body.innerHTML = ''
})

const chip = (wrapper: VueWrapper, kind: string, ticketId: number) =>
  wrapper.find(`[data-testid="card-chip-${kind}-${ticketId}"]`)

// What one card's chip list says, chip by chip in rendered order.
const chipsOf = (wrapper: VueWrapper, ticketId: number): string[] =>
  namesOf(wrapper.element.querySelectorAll(`[data-testid="card-chips-${ticketId}"] li`))

// The cards the board renders, named as a screen reader names them,
// in rendered order.
const cardNames = (wrapper: VueWrapper): string[] =>
  namesOf(wrapper.element.querySelectorAll('[data-testid^="kanban-card-"]'))

describe('board cards', () => {
  it('gives every card the fixed regions: number and title without kind badges', async () => {
    const { wrapper } = await mounted()

    const cards = [...wrapper.element.querySelectorAll('[data-testid^="kanban-card-"]')]
    expect(
      cards.map((card) => card.querySelector('[data-testid^="card-number-"]')?.textContent?.trim()),
    ).toEqual(['CORE-12', 'CORE-13', 'CORE-14'])
    const openers = [...wrapper.element.querySelectorAll('[data-testid^="open-ticket-"]')]
    expect(openers.map((opener) => [roleOf(opener), accessibleName(opener)])).toEqual([
      ['button', 'Archive the old exports'],
      ['button', 'Serve the lifecycle command surface'],
      ['button', 'Clone guard misses a dirty tree'],
    ])
    expect(wrapper.find('[data-testid^="card-kind-"]').exists()).toBe(false)
  })

  it('names each card by its title, adding the state where its column holds several', async () => {
    const { wrapper } = await mounted()

    const cards = [...wrapper.element.querySelectorAll('[data-testid^="kanban-card-"]')]
    expect(cards.map((card) => [roleOf(card), accessibleName(card)])).toEqual([
      ['article', 'Archive the old exports, Ready'],
      ['article', 'Serve the lifecycle command surface'],
      ['article', 'Clone guard misses a dirty tree, Approved'],
    ])
  })

  it('shows Linear priority chips on every card', async () => {
    const { wrapper } = await mounted()

    expect(chip(wrapper, 'priority', 7).text()).toBe('PriorityHigh')
    expect(chip(wrapper, 'priority', 8).text()).toBe('PriorityUrgent')
    expect(chip(wrapper, 'severity', 9).exists()).toBe(false)
  })
})

const legacyDue = ticket({ id: 7, number: 12, due: '2026-09-20T00:00:00Z' })

function issueRecord(overrides: Partial<IssueRecord> = {}): IssueRecord {
  return {
    identifier: 'CORE-12',
    url: 'kanban://issue/CORE-12',
    ticket_id: 7,
    project_id: 1,
    title: 'Archive the old exports',
    description: '',
    state: 'Ready',
    state_type: 'backlog',
    priority: 3,
    labels: [],
    relations: [],
    state_history: [],
    version: 3,
    created_at: '2026-01-01T00:00:00Z',
    updated_at: '2026-01-01T00:00:00Z',
    ...overrides,
  }
}

function answeringIssue(answer: () => Promise<unknown>): HarnessOptions['override'] {
  return (name) => {
    if (name === 'issue.get') return answer()
    if (name === 'issue.list') {
      return answer().then((record) => ({ issues: [record], next_cursor: null }))
    }
    return undefined
  }
}

describe('board card due dates', () => {
  it('shows no due date once the loaded issue has cleared it, whatever the legacy column holds', async () => {
    const { wrapper } = await mounted({
      tickets: [legacyDue],
      override: answeringIssue(() => Promise.resolve(issueRecord({ due_date: null }))),
    })

    expect(cardNames(wrapper)).toEqual(['Archive the old exports, Ready'])
    expect(chip(wrapper, 'schedule', 7).exists()).toBe(false)
  })

  it('shows the loaded issue due date over the legacy column', async () => {
    const { wrapper } = await mounted({
      tickets: [legacyDue],
      override: answeringIssue(() => Promise.resolve(issueRecord({ due_date: '2026-10-01' }))),
    })

    expect(chip(wrapper, 'schedule', 7).text()).toBe('Due2026-10-01')
  })

  it('falls back to the legacy due date while no issue record has loaded', async () => {
    const { wrapper } = await mounted({
      tickets: [legacyDue],
      override: answeringIssue(() => Promise.reject({ code: 'not_found', message: 'CORE-12' })),
    })

    expect(chip(wrapper, 'schedule', 7).text()).toBe('Due2026-09-20')
  })
})

describe('board card assignee', () => {
  it('shows the assignee an issue was given outside the board', async () => {
    const { wrapper } = await mounted({
      tickets: [legacyDue],
      override: answeringIssue(() => Promise.resolve(issueRecord({ assignee: 'Morgan' }))),
    })

    expect(chip(wrapper, 'executor', 7).text()).toBe('AssigneeMorgan')
  })
})

const beta: IssueMilestoneRecord = { id: 9, name: 'Beta', issues_done: 0, issues_total: 1 }

// The issue record the card reads, beside the milestones its Project
// lists.
function answeringIssueIn(
  record: IssueRecord,
  milestones: readonly IssueMilestoneRecord[],
): HarnessOptions['override'] {
  const issue = answeringIssue(() => Promise.resolve(record))
  return (name, request) =>
    name === 'issue.list_milestones'
      ? Promise.resolve({ milestones: [...milestones] })
      : issue?.(name, request)
}

describe('board card priority and milestone chips', () => {
  it('wears the issue priority, not the legacy ticket priority', async () => {
    const { wrapper } = await mounted({
      tickets: [ticket({ id: 7, number: 12, priority: 'high' })],
      override: answeringIssue(() => Promise.resolve(issueRecord({ priority: 4 }))),
    })

    expect(chip(wrapper, 'priority', 7).text()).toBe('PriorityLow')
  })

  it('names the milestone the issue sits in when its Project lists it', async () => {
    const { wrapper } = await mounted({
      tickets: [ticket({ id: 7, number: 12 })],
      override: answeringIssueIn(issueRecord({ milestone_id: 9 }), [beta]),
    })

    expect(chip(wrapper, 'spec', 7).text()).toBe('MilestoneBeta')
  })

  it('wears no milestone chip when the milestone does not resolve', async () => {
    const { wrapper } = await mounted({
      tickets: [ticket({ id: 7, number: 12 })],
      override: answeringIssueIn(issueRecord({ milestone_id: 11 }), [beta]),
    })

    expect(chipsOf(wrapper, 7)).toEqual(['PriorityMedium', 'StateReady'])
    expect(chip(wrapper, 'spec', 7).exists()).toBe(false)
    expect(wrapper.get('[data-testid="kanban-card-7"]').text()).not.toContain('Milestone')
  })
})

describe('board card labels', () => {
  it('lists the labels in the order the issue gives them', async () => {
    const { wrapper } = await mounted({
      tickets: [ticket({ id: 7, number: 12 })],
      override: answeringIssue(() =>
        Promise.resolve(issueRecord({ labels: ['Queued', 'Alpha', 'Urgent fix'] })),
      ),
    })

    expect(chipsOf(wrapper, 7)).toEqual([
      'PriorityMedium',
      'StateReady',
      'LabelQueued',
      'LabelAlpha',
      'LabelUrgent fix',
    ])
  })
})

describe('board card chips across overlapping refreshes', () => {
  it('keeps the newer issue chips when an earlier refresh answers last', async () => {
    let loaded = false
    const answers: Array<(record: IssueRecord) => void> = []
    const { wrapper, emit, tickets } = await mounted({
      tickets: [legacyDue],
      override: answeringIssue(() => {
        if (!loaded) {
          loaded = true
          return Promise.resolve(issueRecord({ labels: ['Queued'] }))
        }
        return new Promise<IssueRecord>((resolve) => answers.push(resolve))
      }),
    })
    const labels = () =>
      wrapper
        .findAll('[data-testid="card-chip-subtype-7"]')
        .map((label) => label.text())
    expect(labels()).toEqual(['LabelQueued'])

    emit({ sequence: 4, event_type: 'ticket.edited', payload: tickets[0] })
    await flushPromises()
    emit({ sequence: 5, event_type: 'ticket.edited', payload: tickets[0] })
    await flushPromises()
    expect(answers).toHaveLength(2)

    answers[1](issueRecord({ version: 5, labels: ['Shipped'] }))
    await flushPromises()
    answers[0](issueRecord({ version: 4, labels: ['In flight'] }))
    await flushPromises()

    expect(labels()).toEqual(['LabelShipped'])
  })

  it('keeps the sub-issue progress the drawer read when an earlier refresh answers last', async () => {
    let loaded = false
    const answers: Array<(record: IssueRecord) => void> = []
    const { wrapper, emit, tickets } = await mounted({
      tickets: [legacyDue],
      override: answeringIssue(() => {
        if (!loaded) {
          loaded = true
          return Promise.resolve(issueRecord({ version: 4, sub_issues: { done: 0, total: 3 } }))
        }
        return new Promise<IssueRecord>((resolve) => answers.push(resolve))
      }),
    })
    expect(chip(wrapper, 'progress', 7).text()).toBe('Sub-issues0/3 done')

    emit({ sequence: 4, event_type: 'ticket.edited', payload: tickets[0] })
    await flushPromises()
    await wrapper.find('[data-testid="open-ticket-7"]').trigger('click')
    await flushPromises()
    expect(answers).toHaveLength(2)

    answers[1](issueRecord({ version: 4, sub_issues: { done: 2, total: 3 } }))
    await flushPromises()
    expect(chip(wrapper, 'progress', 7).text()).toBe('Sub-issues2/3 done')
    answers[0](issueRecord({ version: 4, sub_issues: { done: 1, total: 3 } }))
    await flushPromises()

    expect(chip(wrapper, 'progress', 7).text()).toBe('Sub-issues2/3 done')
  })
})

describe('board issue reads', () => {
  const issueReads = (query: ReturnType<typeof harness>['query'], name: string) =>
    query.mock.calls.filter(([called]) => called === name).map(([, request]) => request)

  it('reads a twelve-card board once per project, never once per card', async () => {
    const cards = Array.from({ length: 12 }, (_, index) =>
      ticket({ id: 101 + index, number: 1 + index, project_id: index < 7 ? 1 : 2 }),
    )
    const shell = harness({ tickets: cards })
    await router.push('/board')
    await router.isReady()
    const wrapper = mount(BoardView, {
      attachTo: document.body,
      global: {
        plugins: [createPinia(), router],
        provide: { [kanbanTransportKey as symbol]: shell.transport },
      },
    })
    mountedBoards.push(wrapper)
    await flushPromises()

    expect(
      [...wrapper.element.querySelectorAll('[data-testid^="card-number-"]')].map((number) =>
        number.textContent?.trim(),
      ),
    ).toEqual([
      'CORE-1', 'CORE-2', 'CORE-3', 'CORE-4', 'CORE-5', 'CORE-6', 'CORE-7',
      'EDGE-8', 'EDGE-9', 'EDGE-10', 'EDGE-11', 'EDGE-12',
    ])
    expect(issueReads(shell.query, 'issue.get')).toEqual([])
    expect(issueReads(shell.query, 'issue.list')).toEqual([
      { project_id: 1, limit: 100 },
      { project_id: 2, limit: 100 },
    ])
    expect(chip(wrapper, 'lane', 101).text()).toBe('StateReady')
    expect(chip(wrapper, 'lane', 112).text()).toBe('StateReady')
  })

  it('reads only the issue a live event names', async () => {
    const { emit, query, tickets } = await mounted()
    query.mockClear()

    emit({ sequence: 4, event_type: 'ticket.edited', payload: tickets[0]! })
    await flushPromises()

    expect(issueReads(query, 'issue.get')).toEqual([{ identifier: 'CORE-12' }])
    expect(issueReads(query, 'issue.list')).toEqual([])
  })

  it('reads only the issue a lane assignment names', async () => {
    const { emit, query } = await mounted()
    query.mockClear()

    emit({
      sequence: 4,
      event_type: 'lane.ticket.assigned',
      payload: { id: 3, project_id: 1, ticket_id: 7, version: 2 },
    })
    await flushPromises()

    expect(issueReads(query, 'issue.get')).toEqual([{ identifier: 'CORE-12' }])
    expect(issueReads(query, 'issue.list')).toEqual([])
  })
})
