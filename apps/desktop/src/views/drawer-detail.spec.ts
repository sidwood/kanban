// Issue drawer detail: authoritative issue.get, not legacy ticket
// sections.
import { flushPromises, mount } from '@vue/test-utils'
import type { VueWrapper } from '@vue/test-utils'
import { createPinia } from 'pinia'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import type {
  FindingRecord,
  IssueRecord,
  ProfileSnapshotRecord,
  ReviewExecutionRecord,
  TicketRecord,
} from '@kanban/contracts'
import router from '../router'
import { kanbanTransportKey } from '../core/transport'
import { useTicketDetailStore } from '../stores/ticket-detail'
import { accessibleName, namesOf, roleOf } from '../test/accessible'
import { harness, ticket } from '../test/shell-harness'
import type { IHarnessOptions } from '../test/shell-harness'
import BoardView from './BoardView.vue'

const implementation = (overrides: Partial<TicketRecord> = {}): TicketRecord =>
  ticket({
    id: 8,
    number: 13,
    kind: 'implementation',
    state: 'in_review',
    title: null,
    slice: 'Serve the lifecycle command surface',
    version: 5,
    ...overrides,
  })

const snapshot = (name: string): ProfileSnapshotRecord => ({
  name,
  harness: 'claude-code',
  model: 'opus',
  effort: 'high',
  usage_pool: 'operator',
})

const review: ReviewExecutionRecord = {
  id: 55,
  project_id: 1,
  ticket_id: 8,
  submission_id: 9,
  configuration_version: 2,
  tip: 'f00dcafe',
  status: 'in_progress',
  version: 6,
  bounce: null,
  stages: [
    {
      index: 0,
      status: 'waiting',
      slots: [
        {
          id: 71,
          occupant: { kind: 'profile', name: 'sol-reviewer' },
          requirement: 'required',
          requested: snapshot('sol-reviewer'),
          effective: snapshot('sol-reviewer'),
          fallback_path: [],
          dispatch_request_id: 12,
          verdict: {
            approve: false,
            counts_for_resolution: true,
            summary: 'The landing path is unguarded.',
            tip: 'f00dcafe',
            submission_id: 9,
            findings: [],
          },
        },
        {
          id: 72,
          occupant: { kind: 'human' },
          requirement: 'required',
          requested: null,
          effective: null,
          fallback_path: [],
          dispatch_request_id: null,
          verdict: null,
        },
      ],
    },
  ],
}

const expired: ReviewExecutionRecord = {
  ...review,
  id: 54,
  status: 'expired',
  version: 3,
  stages: [{ index: 0, status: 'waiting', slots: [] }],
}

const finding: FindingRecord = {
  id: 'f-1',
  project_id: 1,
  ticket_id: 8,
  review_id: 55,
  slot_id: 71,
  submission_id: 9,
  tip: 'f00dcafe',
  blocking: true,
  counts_for_resolution: true,
  promotion: null,
  finding: {
    severity: 'p1',
    in_scope: true,
    summary: 'Landing drops the integration branch.',
    evidence: 'The landing log names the drop.',
    location: 'crates/kanban-app/src/landing.rs:88',
    proposed_resolution: 'Guard the branch before the merge.',
  },
}

const mountedBoards: VueWrapper[] = []

async function openDrawer(
  tickets: TicketRecord[],
  ticketId: number,
  options: Partial<IHarnessOptions> = {},
) {
  const shell = harness({ tickets, ...options })
  await router.push('/projects/1/board')
  await router.isReady()
  const wrapper = mount(BoardView, {
    global: {
      plugins: [createPinia(), router],
      provide: { [kanbanTransportKey as symbol]: shell.transport },
    },
    attachTo: document.body,
  })
  mountedBoards.push(wrapper)
  await flushPromises()
  await wrapper.find(`[data-testid="open-ticket-${ticketId}"]`).trigger('click')
  await flushPromises()
  return { wrapper, query: shell.query }
}

const text = (testid: string): string =>
  document.querySelector(`[data-testid="${testid}"]`)?.textContent?.replace(/\s+/g, ' ').trim() ?? ''

beforeEach(() => {
  localStorage.clear()
})

afterEach(() => {
  for (const wrapper of mountedBoards.splice(0)) wrapper.unmount()
  document.body.innerHTML = ''
})

describe('the issue drawer detail', () => {
  it('loads issue.get and shows the issue panel, not legacy criteria', async () => {
    const held = ticket({
      id: 8,
      number: 13,
      kind: 'implementation',
      state: 'active',
      title: 'Serve the lifecycle command surface',
      slice: 'Serve the lifecycle command surface',
    })
    const { query } = await openDrawer([held], 8)

    expect(query).toHaveBeenCalledWith('issue.get', { identifier: 'CORE-13' })
    expect(
      namesOf(document.querySelectorAll('[data-testid="issue-detail-panel"] h3')),
    ).toEqual(['Description', 'Relations', 'State history', 'Comments'])
    expect(document.querySelector('[data-testid="drawer-criteria"]')).toBeFalsy()
    expect(document.querySelector('[data-testid="drawer-timeline"]')).toBeFalsy()
  })

  it('shows state history from the issue record', async () => {
    await openDrawer([ticket({ id: 7, number: 12, state: 'ready' })], 7)
    const history = document.querySelector('[data-testid="issue-state-history"]')
    expect(history?.querySelector('h3')?.textContent?.trim()).toBe('State history')
    expect(namesOf(history?.querySelectorAll('th') ?? [])).toEqual(['State', 'Started', 'Ended'])
  })

  it('reads the review stages, their verdicts, and the revalidation the core flags', async () => {
    const { query } = await openDrawer([implementation()], 8, { reviews: [expired, review] })

    expect(query).toHaveBeenCalledWith('review.history', { ticket_id: 8 })
    expect(query).toHaveBeenCalledWith('review.latest', { ticket_id: 8 })
    expect(text('drawer-review-stage-0')).toContain('Stage 1 · waiting')
    expect(text('drawer-review-slot-71')).toContain('sol-reviewer · required')
    expect(text('drawer-review-slot-71')).toContain('rejected')
    expect(text('drawer-review-slot-72')).toContain('Human · required')
    expect(text('drawer-review-slot-72')).toContain('no verdict')
    expect(text('drawer-review-attempt-1')).toContain('expired')
    expect(text('drawer-review-attempt-1')).toContain('gate expired')
    expect(text('drawer-review-revalidation')).toContain('revalidation')
    const decision = document.querySelector('[data-testid="drawer-review-decision"]')
    expect(decision && [roleOf(decision), accessibleName(decision)]).toEqual([
      'button',
      'Record review decision',
    ])
  })

  it('lists the findings the core holds for the Ticket with their full structure', async () => {
    const { query } = await openDrawer([implementation()], 8, { findings: [finding] })

    expect(query).toHaveBeenCalledWith('finding.list', { project_id: 1 })
    const shown = text('drawer-finding-f-1')
    expect(shown).toContain('p1')
    expect(shown).toContain('in scope')
    expect(shown).toContain('· blocking')
    expect(shown).toContain('Landing drops the integration branch.')
    expect(shown).toContain('crates/kanban-app/src/landing.rs:88')
    expect(shown).toContain('Evidence — The landing log names the drop.')
    expect(shown).toContain('Proposed — Guard the branch before the merge.')
  })

  it('says a finding that does not block is not blocking and out of scope', async () => {
    await openDrawer([implementation()], 8, {
      findings: [
        {
          ...finding,
          id: 'f-3',
          blocking: false,
          finding: { ...finding.finding, in_scope: false, severity: 'p3' },
        },
      ],
    })

    expect(text('drawer-finding-f-3')).toContain('p3 · out of scope · not blocking')
  })

  it('says no review has run when the core holds none', async () => {
    await openDrawer([implementation()], 8)

    expect(text('drawer-reviews')).toContain('No review has run on this Ticket.')
    expect(document.querySelector('[data-testid^="drawer-review-stage-"]')).toBeNull()
    expect(document.querySelector('[data-testid^="drawer-review-attempt-"]')).toBeNull()
    expect(document.querySelector('[data-testid="drawer-reviews-unreadable"]')).toBeNull()
  })

  it('leaves out findings recorded against another Ticket', async () => {
    await openDrawer([implementation()], 8, {
      findings: [{ ...finding, id: 'f-2', ticket_id: 99 }],
    })

    expect(document.querySelector('[data-testid="drawer-finding-f-2"]')).toBeNull()
    expect(text('drawer-findings')).toContain('No findings recorded')
  })

  it('keeps findings when the review cannot be read, and does not claim no review ran', async () => {
    await openDrawer([implementation()], 8, {
      reviews: [review],
      findings: [finding],
      override: (name) =>
        name === 'review.latest' || name === 'review.history'
          ? Promise.reject({ code: 'unavailable', message: 'the review could not be read' })
          : undefined,
    })

    expect(text('drawer-reviews-unreadable')).toContain('could not be read')
    expect(text('drawer-reviews')).not.toContain('No review has run')
    expect(document.querySelector('[data-testid="drawer-review-decision"]')).toBeNull()
    expect(text('drawer-finding-f-1')).toContain('Landing drops the integration branch.')
    expect(text('drawer-findings')).not.toContain('No findings recorded')
  })

  it('keeps the open review when findings cannot be read, and does not claim none exist', async () => {
    await openDrawer([implementation()], 8, {
      reviews: [review],
      findings: [finding],
      override: (name) =>
        name === 'finding.list'
          ? Promise.reject({ code: 'unavailable', message: 'the findings could not be read' })
          : undefined,
    })

    expect(text('drawer-findings-unreadable')).toContain('could not be read')
    expect(text('drawer-findings')).not.toContain('No findings recorded')
    expect(text('drawer-review-slot-71')).toContain('sol-reviewer')
    expect(text('drawer-review-slot-71')).toContain('rejected')
    expect(text('drawer-reviews')).not.toContain('No review has run')
  })

  it('never writes one Ticket\'s findings over another: a superseded read renders nowhere', async () => {
    const releases: Array<() => void> = []
    let findingsHeld = false
    const { wrapper } = await openDrawer([implementation(), implementation({ id: 9, number: 14 })], 8, {
      override: (name) => {
        if (name === 'finding.list' && !findingsHeld) {
          findingsHeld = true
          return new Promise((resolve) => releases.push(() => resolve({ findings: [finding] })))
        }
        return undefined
      },
    })

    await wrapper.find('[data-testid="open-ticket-9"]').trigger('click')
    await flushPromises()
    for (const release of releases) release()
    await flushPromises()

    expect(document.querySelector('[data-testid="drawer-finding-f-1"]')).toBeNull()
    expect(text('drawer-findings')).toContain('No findings recorded against this Ticket.')
    expect(text('drawer-reviews')).toContain('No review has run on this Ticket.')
  })

  it('never writes one Ticket\'s review over another: a superseded read renders nowhere', async () => {
    const releases: Array<() => void> = []
    const { wrapper } = await openDrawer([implementation(), implementation({ id: 9, number: 14 })], 8, {
      override: (name, request) =>
        name === 'review.latest' && (request as { ticket_id: number }).ticket_id === 8
          ? new Promise((resolve) => releases.push(() => resolve({ review })))
          : undefined,
    })

    await wrapper.find('[data-testid="open-ticket-9"]').trigger('click')
    await flushPromises()
    for (const release of releases) release()
    await flushPromises()

    expect(document.querySelector('[data-testid="drawer-review-slot-71"]')).toBeNull()
    expect(text('drawer-reviews')).toContain('No review has run on this Ticket.')
    expect(document.querySelector('[data-testid="drawer-review-decision"]')).toBeNull()
  })

  it('keeps showing the newer cached issue when the drawer read answers after it', async () => {
    const record = (overrides: Partial<IssueRecord>): IssueRecord => ({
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
    })
    const answers: Array<(issue: IssueRecord) => void> = []
    const shell = harness({
      tickets: [ticket({ id: 7, number: 12, state: 'ready' })],
      override: (name) => {
        if (name === 'issue.list') {
          return Promise.resolve({ issues: [record({ labels: ['Queued'] })], next_cursor: null })
        }
        if (name !== 'issue.get') return undefined
        return new Promise<IssueRecord>((resolve) => answers.push(resolve))
      },
    })
    await router.push('/projects/1/board')
    await router.isReady()
    const wrapper = mount(BoardView, {
      global: {
        plugins: [createPinia(), router],
        provide: { [kanbanTransportKey as symbol]: shell.transport },
      },
      attachTo: document.body,
    })
    mountedBoards.push(wrapper)
    await flushPromises()

    await wrapper.find('[data-testid="open-ticket-7"]').trigger('click')
    await flushPromises()
    shell.emit({ sequence: 4, event_type: 'ticket.edited', payload: shell.tickets[0] })
    await flushPromises()
    expect(answers).toHaveLength(2)

    answers[1](record({ version: 5, labels: ['Shipped'] }))
    await flushPromises()
    answers[0](record({ version: 4, labels: ['Stale'] }))
    await flushPromises()

    expect(
      document.querySelector('[data-testid="issue-detail-labels"]')?.textContent?.trim(),
    ).toBe('Shipped')
  })

  it('waits its turn behind the board refresh reads, keeping four issue reads on the wire', async () => {
    const answers: Array<() => void> = []
    let onWire = 0
    let most = 0
    const shell = harness({
      tickets: [7, 8, 9, 10, 11].map((id) =>
        ticket({ id, number: id + 5, state: 'ready', title: `Issue ${id + 5}` }),
      ),
      override: (name, request) => {
        if (name !== 'issue.get') return undefined
        const { identifier } = request as { identifier: string }
        const number = Number(identifier.split('-')[1])
        onWire += 1
        most = Math.max(most, onWire)
        return new Promise<IssueRecord>((resolve) =>
          answers.push(() => {
            onWire -= 1
            resolve({
              identifier,
              url: `kanban://issue/${identifier}`,
              ticket_id: number - 5,
              project_id: 1,
              title: `Issue ${number}`,
              description: '',
              state: 'Ready',
              state_type: 'backlog',
              priority: 3,
              labels: [identifier],
              relations: [],
              state_history: [],
              version: 4,
              created_at: '2026-01-01T00:00:00Z',
              updated_at: '2026-01-01T00:00:00Z',
            })
          }),
        )
      },
    })
    await router.push('/projects/1/board')
    await router.isReady()
    const wrapper = mount(BoardView, {
      global: {
        plugins: [createPinia(), router],
        provide: { [kanbanTransportKey as symbol]: shell.transport },
      },
      attachTo: document.body,
    })
    mountedBoards.push(wrapper)
    await flushPromises()

    for (const [index, held] of shell.tickets.slice(0, 4).entries()) {
      shell.emit({ sequence: 4 + index, event_type: 'ticket.edited', payload: held })
    }
    await flushPromises()
    expect(answers).toHaveLength(4)

    await wrapper.find('[data-testid="open-ticket-11"]').trigger('click')
    await flushPromises()
    expect(answers).toHaveLength(4)

    while (answers.length > 0) {
      answers.shift()!()
      await flushPromises()
    }

    expect(most).toBe(4)
    expect(shell.query).toHaveBeenCalledWith('issue.get', { identifier: 'CORE-16' })
    expect(
      document.querySelector('[data-testid="issue-detail-labels"]')?.textContent?.trim(),
    ).toBe('CORE-16')
  })

  it.each([
    ['answers', true],
    ['fails', false],
  ])('keeps a late issue read that %s for the Ticket the operator left off the Ticket now on show', async (_outcome, answers) => {
    const left = ticket({
      id: 8,
      number: 13,
      kind: 'implementation',
      state: 'in_review',
      title: null,
      slice: 'Serve the lifecycle command surface',
      version: 5,
    })
    const shown = ticket({ id: 9, number: 14, title: 'Clone guard misses a dirty tree' })
    const waiting: ReviewExecutionRecord = {
      id: 55,
      project_id: 1,
      ticket_id: 8,
      submission_id: 9,
      configuration_version: 2,
      tip: 'f00dcafe',
      status: 'in_progress',
      version: 6,
      bounce: null,
      stages: [
        {
          index: 0,
          status: 'waiting',
          slots: [
            {
              id: 72,
              occupant: { kind: 'human' },
              requirement: 'required',
              requested: null,
              effective: null,
              fallback_path: [],
              dispatch_request_id: null,
              verdict: null,
            },
          ],
        },
      ],
    }
    let holding = false
    let releaseLeft: (() => void) | null = null
    const shell = harness({
      tickets: [left, shown],
      reviews: [waiting],
      override: (name, request) => {
        if (name !== 'issue.get' || !holding) return undefined
        if ((request as { identifier: string }).identifier !== 'CORE-13') return undefined
        return new Promise<IssueRecord>((resolve, reject) => {
          releaseLeft = () =>
            answers
              ? resolve({
                  identifier: 'CORE-13',
                  url: 'kanban://issue/CORE-13',
                  ticket_id: 8,
                  project_id: 1,
                  title: 'Serve the lifecycle command surface',
                  description: 'Serve the lifecycle command surface',
                  state: 'In Review',
                  state_type: 'started',
                  priority: 3,
                  labels: [],
                  relations: [],
                  state_history: [],
                  version: 5,
                  created_at: '2026-01-01T00:00:00Z',
                  updated_at: '2026-01-01T00:00:00Z',
                })
              : reject({ code: 'unavailable', message: 'the issue read failed' })
        })
      },
    })
    const pinia = createPinia()
    await router.push('/projects/1/board')
    await router.isReady()
    const wrapper = mount(BoardView, {
      global: {
        plugins: [pinia, router],
        provide: { [kanbanTransportKey as symbol]: shell.transport },
      },
      attachTo: document.body,
    })
    mountedBoards.push(wrapper)
    await flushPromises()

    holding = true
    await wrapper.find('[data-testid="open-ticket-8"]').trigger('click')
    await flushPromises()
    expect(releaseLeft).not.toBeNull()
    await wrapper.find('[data-testid="open-ticket-9"]').trigger('click')
    await flushPromises()
    releaseLeft!()
    await flushPromises()

    expect(document.querySelector('[role="dialog"] h2')?.textContent).toContain('CORE-14')
    expect(
      document.querySelector('[data-testid="issue-description-body"]')?.textContent?.trim(),
    ).toBe('Clone guard misses a dirty tree')
    expect(useTicketDetailStore(pinia).ticketId).toBe(9)
    expect(useTicketDetailStore(pinia).review).toBeNull()
    expect(document.querySelector('[data-testid="drawer-review-decision"]')).toBeNull()
  })
})
