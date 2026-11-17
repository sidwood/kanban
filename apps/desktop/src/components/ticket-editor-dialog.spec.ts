// KAN-T139-AC1 and KAN-T139-AC3: the one Ticket editor
// is a dialog, opened from New Ticket, from an uncovered Story, and
// from drawer Edit; create and edit both land through issue.save.
import { flushPromises, mount } from '@vue/test-utils'
import type { VueWrapper } from '@vue/test-utils'
import { createPinia, setActivePinia } from 'pinia'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import type { IssueMilestoneRecord, IssueRecord } from '@kanban/contracts'
import router from '../router'
import { kanbanTransportKey } from '../core/transport'
import type { ShellTransport } from '../core/transport'
import { accessibleName, roleOf } from '../test/accessible'
import { useIssueOverlayStore } from '../stores/issue-overlay'
import { useTicketDialogStore } from '../stores/ticket-dialog'
import {
  editorHarness,
  editorProject,
  editorSpec,
  implementationTicket,
  otherProject,
} from '../test/editor-harness'
import TicketEditorDialog from './TicketEditorDialog.vue'

const mounted: VueWrapper[] = []

function open(transport: ShellTransport) {
  const wrapper = mount(TicketEditorDialog, {
    global: {
      plugins: [createPinia(), router],
      provide: { [kanbanTransportKey as symbol]: transport },
    },
    attachTo: document.body,
  })
  mounted.push(wrapper)
  return wrapper
}

// Each Project lists only its own milestones: CORE (4) has Beta, EDGE
// (5) has Edge launch.
const coreMilestone: IssueMilestoneRecord = { id: 9, name: 'Beta', issues_done: 0, issues_total: 1 }
const edgeMilestone: IssueMilestoneRecord = {
  id: 31,
  name: 'Edge launch',
  issues_done: 0,
  issues_total: 2,
}

function pickerAnswer(name: string, request: unknown): unknown {
  const { project_id } = request as { project_id: number }
  return name === 'issue.list_labels'
    ? { labels: [] }
    : { milestones: [project_id === 4 ? coreMilestone : edgeMilestone] }
}

const isPicker = (name: string): boolean =>
  name === 'issue.list_labels' || name === 'issue.list_milestones'

const pickerProject = (request: unknown): number => (request as { project_id: number }).project_id

const edgeTicket = () =>
  implementationTicket({ id: 2, project_id: 5, number: 18, title: 'Edge issue' })

function milestoneChoices(wrapper: VueWrapper): string[] {
  return wrapper.findAll('[data-testid="ticket-milestone"] option').map((option) => option.text())
}

// The operator picks the last milestone the dialog offers and saves.
async function saveWithLastMilestone(wrapper: VueWrapper): Promise<void> {
  const offered = wrapper.findAll('[data-testid="ticket-milestone"] option')
  const last = offered[offered.length - 1]!.element as HTMLOptionElement
  await wrapper.find('[data-testid="ticket-milestone"]').setValue(last.value)
  await wrapper.find('[data-testid="ticket-save-issue"]').trigger('submit')
  await flushPromises()
}

beforeEach(() => {
  setActivePinia(createPinia())
})

afterEach(() => {
  for (const wrapper of mounted.splice(0)) wrapper.unmount()
  document.body.innerHTML = ''
})

describe('the Ticket editor dialog', () => {
  it('stays shut until an entry point opens it', async () => {
    const { transport } = editorHarness()
    const wrapper = open(transport)
    await flushPromises()

    expect(wrapper.find('[data-testid="ticket-dialog"]').exists()).toBe(false)
  })

  it('New Ticket opens the issue create form on the named Project', async () => {
    const { transport } = editorHarness({ projects: [editorProject, otherProject] })
    const wrapper = open(transport)
    useTicketDialogStore().openCreate({ projectId: 4 })
    await flushPromises()

    const dialog = wrapper.find('[data-testid="ticket-dialog"]')
    expect([roleOf(dialog.element), accessibleName(dialog.element)]).toEqual(['dialog', 'New issue'])
    expect(dialog.attributes('aria-modal')).toBe('true')
    const project = wrapper.find('[data-testid="ticket-project"]')
      .element as HTMLSelectElement
    expect(project.value).toBe('4')
    expect(wrapper.find('[data-testid="ticket-kind"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="ticket-subtype"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="ticket-mode"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="ticket-completion"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="ticket-create"]').text()).toContain('Create issue')
  })

  it('an uncovered Story opens create with the story noted in the description', async () => {
    const { transport } = editorHarness()
    const wrapper = open(transport)
    useTicketDialogStore().openForStory({ projectId: 4, specId: 7, story: 'CORE-S1-US1' })
    await flushPromises()

    expect(wrapper.find('[data-testid="ticket-kind"]').exists()).toBe(false)
    expect(
      (wrapper.find('[data-testid="ticket-description"]').element as HTMLTextAreaElement).value,
    ).toContain('CORE-S1-US1')
  })

  it('drawer Edit reads the issue record and shows the issue form', async () => {
    const { transport, operations } = editorHarness({ tickets: [implementationTicket()] })
    const wrapper = open(transport)
    useTicketDialogStore().openEdit({ projectId: 4, ticketId: 1 })
    await flushPromises()

    expect(operations.some((entry) => entry.name === 'ticket.get')).toBe(true)
    expect(operations.some((entry) => entry.name === 'issue.get')).toBe(true)
    expect(wrapper.find('[data-testid="ticket-kind"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="ticket-edit-key"]').text()).toContain('CORE-17')
    expect((wrapper.find('[data-testid="ticket-title"]').element as HTMLInputElement).value).toBe(
      'Spec authoring creates content versions end to end',
    )
    expect(wrapper.find('[data-testid="ticket-create"]').exists()).toBe(false)
    const save = wrapper.get('[data-testid="ticket-save-issue"]').element
    expect([roleOf(save), accessibleName(save)]).toEqual(['button', 'Save issue'])
  })

  it('drawer Edit waits for a free issue read while four are on the wire', async () => {
    const answers: Array<() => void> = []
    const { transport, requests } = editorHarness({
      tickets: [implementationTicket()],
      answer: (name, request) => {
        if (name === 'issue.list_milestones') return Promise.resolve({ milestones: [] })
        if (name !== 'issue.get') return undefined
        const { identifier } = request as { identifier: string }
        if (identifier === 'CORE-17') return undefined
        const number = Number(identifier.split('-')[1])
        return new Promise<IssueRecord>((resolve) =>
          answers.push(() =>
            resolve({
              identifier,
              url: `kanban://issue/${identifier}`,
              ticket_id: 200 + number,
              project_id: 4,
              title: `Issue ${number}`,
              description: '',
              state: 'Draft',
              state_type: 'unstarted',
              priority: 3,
              labels: [],
              relations: [],
              state_history: [],
              version: 1,
              created_at: '2026-01-01T00:00:00Z',
              updated_at: '2026-01-01T00:00:00Z',
            }),
          ),
        )
      },
    })
    const wrapper = open(transport)
    const board = useIssueOverlayStore().refreshIssues(
      transport,
      [1, 2, 3, 4].map((number) => ({
        ticketId: 200 + number,
        projectId: 4,
        projectCode: 'CORE',
        number,
      })),
    )
    await flushPromises()
    expect(requests('issue.get')).toHaveLength(4)

    useTicketDialogStore().openEdit({ projectId: 4, ticketId: 1 })
    await flushPromises()
    expect(requests('issue.get')).toHaveLength(4)
    expect((wrapper.find('[data-testid="ticket-title"]').element as HTMLInputElement).value).toBe('')

    answers.shift()!()
    await flushPromises()
    expect(requests('issue.get')).toContainEqual({ identifier: 'CORE-17' })
    expect((wrapper.find('[data-testid="ticket-title"]').element as HTMLInputElement).value).toBe(
      'Spec authoring creates content versions end to end',
    )

    while (answers.length > 0) {
      answers.shift()!()
      await flushPromises()
    }
    await board
  })

  it('the edit form exposes title and description, not legacy kind fields', async () => {
    const { transport } = editorHarness({ tickets: [implementationTicket()] })
    const wrapper = open(transport)
    useTicketDialogStore().openEdit({ projectId: 4, ticketId: 1 })
    await flushPromises()

    const fields = ['ticket-title', 'ticket-description'].map(
      (testid) => wrapper.get(`[data-testid="${testid}"]`).element,
    )
    expect(fields.map((field) => [roleOf(field), accessibleName(field)])).toEqual([
      ['textbox', 'Issue title'],
      ['textbox', 'Issue description'],
    ])
    expect(wrapper.find('[data-testid="ticket-slice"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="ticket-criteria-fact"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="ticket-completion"]').exists()).toBe(false)
  })

  it('creating an issue sends issue.save to the picked Project', async () => {
    const { transport, requests } = editorHarness()
    const wrapper = open(transport)
    useTicketDialogStore().openCreate({ projectId: 4 })
    await flushPromises()

    await wrapper.find('[data-testid="ticket-title"]').setValue('Register projects end to end')
    await wrapper.find('[data-testid="ticket-description"]').setValue('Covers registration.')
    await wrapper.find('[data-testid="ticket-priority"]').setValue('2')
    await wrapper.find('[data-testid="ticket-create"]').trigger('submit')
    await flushPromises()

    expect(requests('issue.save')[0]).toMatchObject({
      project_id: 4,
      title: 'Register projects end to end',
      description: 'Covers registration.',
      priority: 2,
      state: 'Draft',
    })
    expect(requests('ticket.create')).toHaveLength(0)
    expect(useTicketDialogStore().editorOpen).toBe(false)
  })

  it('a sub-issue placed in another Project keeps naming its parent by its own key', async () => {
    const { transport, requests } = editorHarness({
      projects: [editorProject, otherProject],
      tickets: [implementationTicket()],
    })
    const wrapper = open(transport)
    useTicketDialogStore().openSubIssue({ projectId: 4, parentTicketId: 1 })
    await flushPromises()

    expect(wrapper.find('[data-testid="ticket-parent"]').text()).toContain('CORE-17')
    await wrapper.find('[data-testid="ticket-project"]').setValue('5')
    await flushPromises()

    expect(wrapper.find('[data-testid="ticket-parent"]').text()).toContain('CORE-17')
    await wrapper.find('[data-testid="ticket-title"]').setValue('Edge half of the parent')
    await wrapper.find('[data-testid="ticket-create"]').trigger('submit')
    await flushPromises()

    expect(requests('issue.save')[0]).toMatchObject({
      project_id: 5,
      parent_id: '1',
      title: 'Edge half of the parent',
    })
  })


  it('a refused creation reports the core message and keeps the dialog open', async () => {
    const { transport } = editorHarness({
      answer: (name) =>
        name === 'issue.save'
          ? Promise.reject({
              code: 'invalid_request',
              message: 'the title cannot be empty',
            })
          : undefined,
    })
    const wrapper = open(transport)
    useTicketDialogStore().openCreate({ projectId: 4 })
    await flushPromises()

    await wrapper.find('[data-testid="ticket-title"]').setValue(' ')
    await wrapper.find('[data-testid="ticket-create"]').trigger('submit')
    await flushPromises()

    const refusal = wrapper.get('[data-testid="ticket-error"]').element
    expect([roleOf(refusal), accessibleName(refusal)]).toEqual(['alert', 'the title cannot be empty'])
    expect(roleOf(wrapper.get('[data-testid="ticket-dialog"]').element)).toBe('dialog')
  })

  it('editing an issue sends issue.save at the version the record was read at', async () => {
    const { transport, requests } = editorHarness({ tickets: [implementationTicket()] })
    const wrapper = open(transport)
    useTicketDialogStore().openEdit({ projectId: 4, ticketId: 1 })
    await flushPromises()

    await wrapper.find('[data-testid="ticket-title"]').setValue('A sharper title')
    await wrapper.find('[data-testid="ticket-description"]').setValue('A sharper slice')
    await wrapper.find('[data-testid="ticket-save-issue"]').trigger('submit')
    await flushPromises()

    expect(requests('issue.save')[0]).toMatchObject({
      mutation: { optimistic_version: 1, idempotency_key: expect.any(String) },
      identifier: 'CORE-17',
      title: 'A sharper title',
      description: 'A sharper slice',
    })
  })

  it('an edit opened under another Project offers no picker and saves to the record identifier', async () => {
    const { transport, requests } = editorHarness({
      projects: [editorProject, otherProject],
      tickets: [implementationTicket()],
    })
    const wrapper = open(transport)
    // CORE-17 opened from EDGE: the record names the issue, not the
    // entry point.
    useTicketDialogStore().openEdit({ projectId: 5, ticketId: 1 })
    await flushPromises()

    expect(wrapper.find('[data-testid="ticket-project"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="ticket-edit-key"]').text()).toBe('CORE-17')
    await wrapper.find('[data-testid="ticket-title"]').setValue('A sharper title')
    await wrapper.find('[data-testid="ticket-save-issue"]').trigger('submit')
    await flushPromises()

    expect(requests('issue.get')).toEqual([{ identifier: 'CORE-17' }])
    expect(requests('issue.save')).toEqual([
      expect.objectContaining({ identifier: 'CORE-17', title: 'A sharper title' }),
    ])
    expect(requests('issue.save')[0]).not.toHaveProperty('project_id')
    expect(useTicketDialogStore().editorOpen).toBe(false)
  })

  it('an edit opened under another Project offers only the issue Project milestones', async () => {
    const { transport, requests } = editorHarness({
      projects: [editorProject, otherProject],
      tickets: [implementationTicket()],
      answer: (name, request) =>
        isPicker(name) ? Promise.resolve(pickerAnswer(name, request)) : undefined,
    })
    const wrapper = open(transport)
    // CORE-17 opened from EDGE.
    useTicketDialogStore().openEdit({ projectId: 5, ticketId: 1 })
    await flushPromises()

    expect(milestoneChoices(wrapper)).toEqual(['None', 'Beta'])
    expect(requests('issue.list_milestones')).toEqual([{ project_id: 4 }])
    expect(requests('issue.list_labels')).toEqual([{ project_id: 4 }])
    await saveWithLastMilestone(wrapper)

    expect(requests('issue.save')).toEqual([
      expect.objectContaining({ identifier: 'CORE-17', milestone_id: 9 }),
    ])
  })

  it('a picker answer for a closed edit never reaches the next one', async () => {
    const delayed: Array<() => void> = []
    const { transport, requests } = editorHarness({
      projects: [editorProject, otherProject],
      tickets: [implementationTicket(), edgeTicket()],
      answer: (name, request) => {
        if (!isPicker(name)) return undefined
        const answer = pickerAnswer(name, request)
        if (pickerProject(request) !== 4) return Promise.resolve(answer)
        return new Promise((resolve) => delayed.push(() => resolve(answer)))
      },
    })
    const wrapper = open(transport)
    const dialog = useTicketDialogStore()
    dialog.openEdit({ projectId: 4, ticketId: 1 })
    await flushPromises()
    expect(delayed).toHaveLength(2)

    dialog.closeEditor()
    await flushPromises()
    dialog.openEdit({ projectId: 5, ticketId: 2 })
    await flushPromises()
    expect(milestoneChoices(wrapper)).toEqual(['None', 'Edge launch'])

    for (const release of delayed.splice(0)) release()
    await flushPromises()

    expect(milestoneChoices(wrapper)).toEqual(['None', 'Edge launch'])
    await saveWithLastMilestone(wrapper)
    expect(requests('issue.save')).toEqual([
      expect.objectContaining({ identifier: 'EDGE-18', milestone_id: 31 }),
    ])
  })

  it('a new edit offers no milestone from the last one while its own load', async () => {
    const delayed: Array<() => void> = []
    const { transport } = editorHarness({
      projects: [editorProject, otherProject],
      tickets: [implementationTicket(), edgeTicket()],
      answer: (name, request) => {
        if (!isPicker(name)) return undefined
        const answer = pickerAnswer(name, request)
        if (pickerProject(request) !== 5) return Promise.resolve(answer)
        return new Promise((resolve) => delayed.push(() => resolve(answer)))
      },
    })
    const wrapper = open(transport)
    const dialog = useTicketDialogStore()
    dialog.openEdit({ projectId: 4, ticketId: 1 })
    await flushPromises()
    expect(milestoneChoices(wrapper)).toEqual(['None', 'Beta'])

    dialog.closeEditor()
    await flushPromises()
    dialog.openEdit({ projectId: 5, ticketId: 2 })
    await flushPromises()
    expect(milestoneChoices(wrapper)).toEqual(['None'])

    for (const release of delayed.splice(0)) release()
    await flushPromises()
    expect(milestoneChoices(wrapper)).toEqual(['None', 'Edge launch'])
  })

  it('a title-only edit sends every other issue field as the record holds it', async () => {
    const { transport, requests } = editorHarness({
      tickets: [implementationTicket({ version: 3 })],
      answer: (name) => {
        if (name === 'issue.list_milestones') {
          return Promise.resolve({
            milestones: [{ id: 9, name: 'Beta', issues_done: 0, issues_total: 1 }],
          })
        }
        if (name !== 'issue.get') return undefined
        return Promise.resolve({
          identifier: 'CORE-17',
          url: 'kanban://issue/CORE-17',
          ticket_id: 1,
          project_id: 4,
          title: 'Spec authoring creates content versions end to end',
          description: 'Acceptance criteria and story links live in the description.',
          state: 'Draft',
          state_type: 'unstarted',
          priority: 2,
          due_date: '2026-12-01',
          milestone_id: 9,
          labels: [],
          relations: [],
          state_history: [],
          version: 3,
          created_at: '2026-01-01T00:00:00Z',
          updated_at: '2026-01-01T00:00:00Z',
        } satisfies IssueRecord)
      },
    })
    const wrapper = open(transport)
    useTicketDialogStore().openEdit({ projectId: 4, ticketId: 1 })
    await flushPromises()

    await wrapper.find('[data-testid="ticket-title"]').setValue('A sharper title')
    await wrapper.find('[data-testid="ticket-save-issue"]').trigger('submit')
    await flushPromises()

    expect(requests('issue.save')).toEqual([
      {
        mutation: { optimistic_version: 3, idempotency_key: expect.any(String) },
        identifier: 'CORE-17',
        title: 'A sharper title',
        description: 'Acceptance criteria and story links live in the description.',
        priority: 2,
        due_date: '2026-12-01',
        milestone_id: 9,
      },
    ])
  })

  it('a stale edit reports the core refusal rather than pretending it saved', async () => {
    const { transport } = editorHarness({
      tickets: [implementationTicket()],
      answer: (name) =>
        name === 'issue.save'
          ? Promise.reject({ code: 'stale_version', message: 'the Ticket moved on' })
          : undefined,
    })
    const wrapper = open(transport)
    useTicketDialogStore().openEdit({ projectId: 4, ticketId: 1 })
    await flushPromises()

    await wrapper.find('[data-testid="ticket-title"]').setValue('A sharper title')
    await wrapper.find('[data-testid="ticket-save-issue"]').trigger('submit')
    await flushPromises()

    expect(wrapper.find('[data-testid="ticket-error"]').text()).toBe('the Ticket moved on')
    expect(useTicketDialogStore().editorOpen).toBe(true)
  })

  it('sends nothing from the edit form until the issue record is read into it', async () => {
    let release: (() => void) | null = null
    const { transport, requests } = editorHarness({
      tickets: [implementationTicket()],
      answer: (name) =>
        name === 'issue.get'
          ? new Promise<IssueRecord>((resolve) => {
              release = () =>
                resolve({
                  identifier: 'CORE-17',
                  url: 'kanban://issue/CORE-17',
                  ticket_id: 1,
                  project_id: 4,
                  title: 'Spec authoring creates content versions end to end',
                  description: 'Acceptance criteria and story links live in the description.',
                  state: 'Draft',
                  state_type: 'unstarted',
                  priority: 2,
                  due_date: '2026-12-01',
                  milestone_id: 9,
                  labels: [],
                  relations: [],
                  state_history: [],
                  version: 1,
                  created_at: '2026-01-01T00:00:00Z',
                  updated_at: '2026-01-01T00:00:00Z',
                })
            })
          : undefined,
    })
    const wrapper = open(transport)
    useTicketDialogStore().openEdit({ projectId: 4, ticketId: 1 })
    await flushPromises()
    expect(release).not.toBeNull()

    const save = () => wrapper.find('[data-testid="ticket-save-issue"]')
    expect((save().element as HTMLButtonElement).disabled).toBe(true)
    await wrapper.find('[data-testid="ticket-title"]').setValue('A sharper title')
    await wrapper.find('[data-testid="ticket-edit-issue-form"]').trigger('submit')
    await flushPromises()
    expect(requests('issue.save')).toEqual([])

    release!()
    await flushPromises()

    expect((save().element as HTMLButtonElement).disabled).toBe(false)
    expect(
      (wrapper.find('[data-testid="ticket-description"]').element as HTMLTextAreaElement).value,
    ).toBe('Acceptance criteria and story links live in the description.')
  })

  it('editing only the title of an issue carrying a retired label sends no label change', async () => {
    const { transport, requests } = editorHarness({
      tickets: [implementationTicket()],
      answer: (name) =>
        name === 'issue.get'
          ? Promise.resolve({
              identifier: 'CORE-17',
              url: 'kanban://issue/CORE-17',
              ticket_id: 1,
              project_id: 4,
              title: 'Spec authoring creates content versions end to end',
              description: 'Acceptance criteria and story links live in the description.',
              state: 'Draft',
              state_type: 'unstarted',
              priority: 2,
              labels: ['Retired'],
              relations: [],
              state_history: [],
              version: 1,
              created_at: '2026-01-01T00:00:00Z',
              updated_at: '2026-01-01T00:00:00Z',
            } satisfies IssueRecord)
          : undefined,
    })
    const wrapper = open(transport)
    useTicketDialogStore().openEdit({ projectId: 4, ticketId: 1 })
    await flushPromises()

    await wrapper.find('[data-testid="ticket-title"]').setValue('A sharper title')
    await wrapper.find('[data-testid="ticket-save-issue"]').trigger('submit')
    await flushPromises()

    const sent = requests('issue.save')[0]
    expect(sent).toMatchObject({ identifier: 'CORE-17', title: 'A sharper title' })
    expect(sent).not.toHaveProperty('add_labels')
    expect(sent).not.toHaveProperty('remove_labels')
    expect(useTicketDialogStore().editorOpen).toBe(false)
  })

  it('a saved edit survives a reload because the next open reads the record', async () => {
    const state = editorHarness({ tickets: [implementationTicket()] })
    const first = open(state.transport)
    useTicketDialogStore().openEdit({ projectId: 4, ticketId: 1 })
    await flushPromises()
    await first.find('[data-testid="ticket-title"]').setValue('A sharper title')
    await first.find('[data-testid="ticket-description"]').setValue('A sharper slice')
    await first.find('[data-testid="ticket-save-issue"]').trigger('submit')
    await flushPromises()
    first.unmount()

    setActivePinia(createPinia())
    const second = open(state.transport)
    useTicketDialogStore().openEdit({ projectId: 4, ticketId: 1 })
    await flushPromises()

    expect((second.find('[data-testid="ticket-title"]').element as HTMLInputElement).value).toBe(
      'A sharper title',
    )
    expect(
      (second.find('[data-testid="ticket-description"]').element as HTMLTextAreaElement).value,
    ).toBe('A sharper slice')
  })

  it('shows a project-missing alert and does not send issue.save when no project exists', async () => {
    const { transport, operations } = editorHarness({ projects: [] })
    const wrapper = open(transport)
    useTicketDialogStore().openCreate({ projectId: null })
    await flushPromises()

    const missing = wrapper.get('[data-testid="ticket-project-missing"]').element
    expect(roleOf(missing)).toBe('alert')
    expect(accessibleName(missing)).toBe('Register a project before creating an issue. Register a project')
    await wrapper.find('form').trigger('submit')
    await flushPromises()

    expect(wrapper.find('[data-testid="ticket-error"]').text()).toContain(
      'Register a project before creating an issue.',
    )
    expect(operations.filter((entry) => entry.name === 'issue.save')).toHaveLength(0)
  })

  it('create mode never surfaces Bug qualification controls', async () => {
    const { transport, requests } = editorHarness({
      projects: [editorProject, otherProject],
      specs: [editorSpec],
    })
    const wrapper = open(transport)
    useTicketDialogStore().openCreate({ projectId: 4 })
    await flushPromises()

    expect(wrapper.find('[data-testid="bug-qualify"]').exists()).toBe(false)
    await wrapper.find('[data-testid="ticket-project"]').setValue('5')
    await flushPromises()
    expect(wrapper.find('[data-testid="bug-qualify"]').exists()).toBe(false)
    expect(requests('ticket.bug.qualify')).toHaveLength(0)
  })

  it('closing the dialog leaves the record untouched', async () => {
    const { transport, operations } = editorHarness({ tickets: [implementationTicket()] })
    const wrapper = open(transport)
    useTicketDialogStore().openEdit({ projectId: 4, ticketId: 1 })
    await flushPromises()

    await wrapper.find('[data-testid="ticket-title"]').setValue('Abandoned')
    await wrapper.find('[data-testid="ticket-dialog-close"]').trigger('click')
    await flushPromises()

    expect(wrapper.find('[data-testid="ticket-dialog"]').exists()).toBe(false)
    expect(operations.filter((entry) => entry.kind === 'command')).toEqual([])
  })
})
