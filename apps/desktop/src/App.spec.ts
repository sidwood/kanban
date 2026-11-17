import { flushPromises, mount } from '@vue/test-utils'
import type { VueWrapper } from '@vue/test-utils'
import { createPinia } from 'pinia'
import type { Pinia } from 'pinia'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import router from './router'
import { kanbanTransportKey } from './core/transport'
import { ATTENTION_POLL_MS, useShellStore } from './stores/shell'
import { accessibleName, namesOf, roleOf } from './test/accessible'
import { harness, ticket } from './test/shell-harness'
import App from './App.vue'

// Every mount is taken down again, so one test's shell never keeps
// reacting to the shared router under the next test's feet.
const mounted: VueWrapper[] = []
let pinia: Pinia

// What a screen reader gets from the primary rail.
const railNavigation = (wrapper: VueWrapper): [string | null, string] => {
  const rail = wrapper.get('[data-testid="app-rail"]').element
  return [roleOf(rail), accessibleName(rail)]
}

async function mountApp(transport: ReturnType<typeof harness>['transport'], path = '/') {
  await router.push(path)
  await router.isReady()
  pinia = createPinia()
  const wrapper = mount(App, {
    attachTo: document.body,
    global: {
      plugins: [pinia, router],
      provide: { [kanbanTransportKey as symbol]: transport },
    },
  })
  mounted.push(wrapper)
  await flushPromises()
  return wrapper
}

beforeEach(() => {
  localStorage.clear()
  document.documentElement.classList.remove('dark')
})

afterEach(() => {
  for (const wrapper of mounted.splice(0)) wrapper.unmount()
  document.body.innerHTML = ''
})

describe('the application shell', () => {
  it('opens on the board and wraps every route in the rail and top bar', async () => {
    const wrapper = await mountApp(harness({ tickets: [ticket()] }).transport)

    expect(router.currentRoute.value.path).toBe('/board')
    expect(railNavigation(wrapper)).toEqual(['navigation', 'Primary'])
    expect(
      namesOf(wrapper.get('[data-testid="app-top-bar"]').element.querySelectorAll('button, a')),
    ).toEqual([
      'Scope the board to a Project',
      'Search tickets, specs and views',
      'Service running. Open health.',
      'Switch to the night theme',
    ])
    expect(wrapper.find('[data-testid="brand"]').text()).toContain('Kanban')
    expect(
      namesOf(wrapper.element.querySelectorAll('section[data-testid^="kanban-column-"]')),
    ).toEqual([
      'Backlog column, 1 ticket',
      'Current column, 0 tickets',
      'Review column, 0 tickets',
      'Staged column, 0 tickets',
      'Done column, 0 tickets',
    ])

    await router.push('/attention')
    await flushPromises()
    expect(railNavigation(wrapper)).toEqual(['navigation', 'Primary'])
    expect(wrapper.find('h1').text()).toContain('Attention')
  })

  it('groups the rail as Pipeline, Execution, and Authoring and keeps every surface reachable', async () => {
    const wrapper = await mountApp(harness().transport)
    const rail = wrapper.get('[data-testid="app-rail"]')

    expect(
      [...rail.element.querySelectorAll('[data-testid^="rail-group-"]')].map((group) => ({
        heading: group.querySelector('p')?.textContent?.trim(),
        links: [...group.querySelectorAll('a')].map((link) => [
          accessibleName(link),
          link.getAttribute('href'),
        ]),
      })),
    ).toEqual([
      {
        heading: 'Pipeline',
        links: [
          ['Boards', '/board'],
          ['Attention inbox', '/attention'],
          ['Activity', '/activity'],
        ],
      },
      {
        heading: 'Execution',
        links: [
          ['Workspaces & Lanes', '/workspaces'],
          ['Execution profiles', '/settings/profiles'],
          ['Herdr settings', '/settings/herdr'],
          ['Capacity settings', '/settings/capacity'],
          ['Health', '/health'],
        ],
      },
      {
        heading: 'Authoring',
        links: [
          ['Planning', '/planning'],
          ['Projects', '/register'],
          ['Initiatives', '/initiatives'],
        ],
      },
    ])
  })

  it('carries none of the prototype scaffolding', async () => {
    const wrapper = await mountApp(harness().transport)
    const text = wrapper.text()

    expect(text).not.toContain('States gallery')
    expect(text).not.toContain('Ticket editors')
    expect(text).not.toContain('Prototype')
    expect(text).not.toContain('Sign out')
    // Authoring is a specified rail group; the editor destination it
    // held in the prototype is the excluded part.
    expect(wrapper.find('[data-testid="rail-link-editor"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="rail-operator"]').text()).toContain('Operator')
    // No lane fraction, no name: nothing the shell cannot vouch for.
    expect(wrapper.find('[data-testid="rail-operator"]').text()).not.toMatch(/\d of \d/)
  })

  it('marks the current surface in the rail', async () => {
    const wrapper = await mountApp(harness().transport, '/settings/profiles')

    expect(wrapper.get('[data-testid="rail-link-profiles"]').attributes('aria-current')).toBe('page')
    expect(wrapper.get('[data-testid="rail-link-boards"]').attributes('aria-current')).toBeUndefined()
  })

  it('collapses and expands the rail when the core is unreachable', async () => {
    const shell = harness()
    shell.command.mockImplementation((name: string) => {
      if (name === 'shell.preferences.update') {
        return Promise.reject({ code: 'unavailable', message: 'the core is unreachable' })
      }
      return Promise.resolve({})
    })
    const wrapper = await mountApp(shell.transport)
    expect(wrapper.get('[data-testid="app-shell"]').attributes('data-rail-open')).toBe('true')

    const toggle = () => wrapper.get('[data-testid="rail-toggle"]').element
    expect([roleOf(toggle()), accessibleName(toggle())]).toEqual(['button', 'Collapse sidebar'])

    await wrapper.get('[data-testid="rail-toggle"]').trigger('click')
    await flushPromises()

    expect(wrapper.get('[data-testid="app-shell"]').attributes('data-rail-open')).toBe('false')
    expect(wrapper.get('[data-testid="rail-toggle"]').attributes('aria-expanded')).toBe('false')
    expect([roleOf(toggle()), accessibleName(toggle())]).toEqual(['button', 'Expand sidebar'])

    await wrapper.get('[data-testid="rail-toggle"]').trigger('click')
    await flushPromises()

    expect(wrapper.get('[data-testid="app-shell"]').attributes('data-rail-open')).toBe('true')
  })

  it('collapses the rail through the core and keeps the choice across a reload', async () => {
    const shell = harness()
    const wrapper = await mountApp(shell.transport)
    expect(wrapper.get('[data-testid="app-shell"]').attributes('data-rail-open')).toBe('true')

    await wrapper.get('[data-testid="rail-toggle"]').trigger('click')
    await flushPromises()

    expect(wrapper.get('[data-testid="app-shell"]').attributes('data-rail-open')).toBe('false')
    expect(wrapper.get('[data-testid="rail-toggle"]').attributes('aria-expanded')).toBe('false')
    expect(shell.command).toHaveBeenCalledWith(
      'shell.preferences.update',
      expect.objectContaining({ rail_open: false }),
    )
    expect(shell.preferences().rail_open).toBe(false)
    // Nothing of the arrangement is kept in the browser.
    expect(localStorage.length).toBe(0)

    // A fresh mount over the same core is what a reload is.
    const again = await mountApp(shell.transport)
    expect(again.get('[data-testid="app-shell"]').attributes('data-rail-open')).toBe('false')
  })

  it('keeps the icon rail at narrow width and restores the labels when room returns', async () => {
    const wrapper = await mountApp(harness().transport)
    expect(wrapper.get('[data-testid="app-shell"]').attributes('data-narrow')).toBe('false')

    useShellStore(pinia).setNarrow(true)
    await flushPromises()
    expect(wrapper.get('[data-testid="app-shell"]').attributes('data-narrow')).toBe('true')
    expect(wrapper.get('[data-testid="app-shell"]').attributes('data-rail-open')).toBe('false')
    // Every destination is still there, icon-only, and still navigates.
    await wrapper.get('[data-testid="rail-link-planning"]').trigger('click')
    await flushPromises()
    expect(router.currentRoute.value.path).toBe('/planning')

    useShellStore(pinia).setNarrow(false)
    await flushPromises()
    expect(wrapper.get('[data-testid="app-shell"]').attributes('data-rail-open')).toBe('true')
  })

  it('re-reads the inbox count on the inbox\'s own cadence', async () => {
    vi.useFakeTimers()
    try {
      const shell = harness()
      const wrapper = await mountApp(shell.transport)
      const before = shell.query.mock.calls.filter(([name]) => name === 'attention.list').length

      await vi.advanceTimersByTimeAsync(ATTENTION_POLL_MS)

      expect(shell.query.mock.calls.filter(([name]) => name === 'attention.list').length).toBe(
        before + 1,
      )
      expect(railNavigation(wrapper)).toEqual(['navigation', 'Primary'])
    } finally {
      vi.useRealTimers()
    }
  })

  it('counts the attention items waiting on the operator', async () => {
    const wrapper = await mountApp(
      harness({
        attention: [
          {
            id: 'a1',
            kind: 'blocker',
            project_id: 1,
            subject_kind: 'ticket',
            subject_id: '7',
            summary: 'blocked',
            detail: {},
            active: true,
            first_seen_at: '2026-09-13T10:00:00Z',
            last_seen_at: '2026-09-13T10:00:00Z',
            acknowledged_at: null,
            acknowledged_by: null,
            version: 1,
          },
          {
            id: 'a2',
            kind: 'stale_run',
            project_id: 1,
            subject_kind: 'run',
            subject_id: '3',
            summary: 'stale',
            detail: {},
            active: true,
            first_seen_at: '2026-09-13T10:00:00Z',
            last_seen_at: '2026-09-13T10:00:00Z',
            acknowledged_at: '2026-09-13T11:00:00Z',
            acknowledged_by: 'sid',
            version: 1,
          },
        ],
      }).transport,
    )

    const badge = wrapper.get('[data-testid="rail-attention-count"]')
    expect([badge.text(), accessibleName(badge.element)]).toEqual(['1', '1 waiting'])
  })

  it('scopes the board to one Project or every Project from the top bar', async () => {
    const wrapper = await mountApp(harness().transport)
    expect(wrapper.get('[data-testid="scope-menu"]').text()).toContain('All projects')

    await wrapper.get('[data-testid="scope-menu"]').trigger('click')
    const menu = wrapper.get('[role="menu"][aria-label="Board scope"]')
    const options = [...menu.element.querySelectorAll('[role^="menuitem"]')]
    expect(
      options.map((option) => [accessibleName(option), option.getAttribute('aria-checked')]),
    ).toEqual([
      ['ALLAll projectsEvery Project', 'true'],
      ['COREControl plane/repositories/kanban', 'false'],
      ['EDGEEdge tooling/repositories/kanban', 'false'],
    ])
    await menu.get('[data-testid="scope-option-2"]').trigger('click')
    await flushPromises()

    expect(router.currentRoute.value.path).toBe('/projects/2/board')
    expect(wrapper.get('[data-testid="scope-menu"]').text()).toContain('EDGE')
    expect(wrapper.find('[role="menu"]').exists()).toBe(false)
    // The scoped Workspaces surface follows the scope.
    expect(wrapper.get('[data-testid="rail-link-workspaces"]').attributes('href')).toBe(
      '/projects/2/workspaces',
    )

    await wrapper.get('[data-testid="scope-menu"]').trigger('click')
    await wrapper.get('[data-testid="scope-option-all"]').trigger('click')
    await flushPromises()
    expect(router.currentRoute.value.path).toBe('/board')
    expect(wrapper.get('[data-testid="rail-link-workspaces"]').attributes('href')).toBe('/workspaces')
  })

  it('adopts the scope a board link arrives on', async () => {
    const wrapper = await mountApp(harness().transport, '/projects/1/board')

    expect(wrapper.get('[data-testid="scope-menu"]').text()).toContain('CORE')
  })

  it('opens the command palette from the search control', async () => {
    const wrapper = await mountApp(harness().transport)
    expect(wrapper.find('[data-testid="command-palette"]').exists()).toBe(false)

    await wrapper.get('[data-testid="open-search"]').trigger('click')

    const dialog = wrapper.get('[data-testid="command-palette"] [role="dialog"]').element
    expect([roleOf(dialog), accessibleName(dialog)]).toEqual(['dialog', 'Command palette'])
  })

  it('shows the observed connection and never toggles it', async () => {
    const shell = harness()
    const wrapper = await mountApp(shell.transport)
    const chip = wrapper.get('[data-testid="connection-chip"]')
    expect(chip.text()).toContain('Service running')
    expect(chip.attributes('data-phase')).toBe('connected')
    expect(chip.attributes('href')).toBe('/health')

    await chip.trigger('click')
    await flushPromises()
    expect(shell.command).not.toHaveBeenCalled()
    expect(wrapper.get('[data-testid="connection-chip"]').attributes('data-phase')).toBe(
      'connected',
    )

    // The shell's announcement re-verifies through the same query.
    shell.query.mockImplementation((name: string) =>
      name === 'health.get'
        ? Promise.reject({ code: 'unavailable', message: 'offline' })
        : Promise.resolve({}),
    )
    shell.connection('disconnected')
    await flushPromises()
    expect(wrapper.get('[data-testid="connection-chip"]').attributes('data-phase')).toBe(
      'disconnected',
    )
    expect(wrapper.get('[data-testid="connection-chip"]').text()).toContain('Core unreachable')
  })

  it('switches the theme from the top bar and keeps it', async () => {
    const wrapper = await mountApp(harness().transport)

    const toggle = () => wrapper.get('[data-testid="theme-toggle"]').element
    expect([roleOf(toggle()), accessibleName(toggle())]).toEqual([
      'button',
      'Switch to the night theme',
    ])

    await wrapper.get('[data-testid="theme-toggle"]').trigger('click')
    expect(document.documentElement.classList.contains('dark')).toBe(true)
    expect(localStorage.getItem('kanban.theme.v1')).toBe('dark')
    expect(toggle().getAttribute('aria-pressed')).toBe('true')
    expect(accessibleName(toggle())).toBe('Switch to the daylight theme')

    await wrapper.get('[data-testid="theme-toggle"]').trigger('click')
    expect(document.documentElement.classList.contains('dark')).toBe(false)
  })

  // The editor has no destination at all: New Ticket opens the dialog
  // in place, and the rail offers nothing (KAN-T139-AC1).
  it('reaches the ticket editor from the board as a dialog, not from the rail', async () => {
    const wrapper = await mountApp(harness({ tickets: [ticket()] }).transport)
    expect(wrapper.find('[data-testid="rail-link-tickets"]').exists()).toBe(false)

    const button = wrapper.get('[data-testid="new-ticket"]')
    expect(button.attributes('href')).toBeUndefined()
    expect(wrapper.find('[data-testid="ticket-dialog"]').exists()).toBe(false)
    await button.trigger('click')
    await flushPromises()
    const dialog = wrapper.get('[data-testid="ticket-dialog"]').element
    expect([roleOf(dialog), accessibleName(dialog)]).toEqual(['dialog', 'New issue'])
  })

  it('refreshes the project register when the core announces a project change', async () => {
    const shell = harness({ tickets: [ticket()] })
    await mountApp(shell.transport)
    const before = shell.query.mock.calls.filter(([name]) => name === 'project.list').length

    shell.emit({ event_type: 'project.registered', project_id: 99 } as never)
    await flushPromises()

    expect(shell.query.mock.calls.filter(([name]) => name === 'project.list').length).toBe(
      before + 1,
    )
  })
})
