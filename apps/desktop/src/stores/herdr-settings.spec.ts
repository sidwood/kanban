// cspell:words spinbutton
import { mount, flushPromises } from '@vue/test-utils'
import { createPinia } from 'pinia'
import { describe, expect, it, vi } from 'vitest'
import type {
  HerdrDefaultsGetResponse,
  HerdrSettingsGetResponse,
  ProjectListResponse,
  ProjectRecord,
} from '@kanban/contracts'
import router from '../router'
import { kanbanTransportKey } from '../core/transport'
import type { IShellTransport } from '../core/transport'
import { accessibleName, roleOf } from '../test/accessible'
import HerdrSettingsView from '../views/HerdrSettingsView.vue'
import { useHerdrSettingsStore } from './herdr-settings'

function project(overrides: Partial<ProjectRecord> = {}): ProjectRecord {
  return {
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
    ...overrides,
  }
}

function settingsResponse(overrides: Partial<HerdrSettingsGetResponse> = {}): HerdrSettingsGetResponse {
  return {
    project_id: 1,
    settings: {
      reconciliation_interval_secs: 300,
      polling_fallback_enabled: false,
      polling_fallback_interval_secs: 10,
      stall_deadline_secs: 3600,
      missing_result_deadline_secs: 7200,
      version: 1,
    },
    diagnostics: {
      session_name: 'kanban-main',
      product_workspace: '/workspaces/kanban.seed',
      herdr_workspace: 'kanban.seed',
      connected: true,
      last_snapshot_at: '2026-09-05T04:46:00Z',
      last_error: null,
    },
    ...overrides,
  }
}

function harness() {
  const command = vi.fn(() =>
    Promise.resolve({
      reconciliation_interval_secs: 600,
      polling_fallback_enabled: true,
      polling_fallback_interval_secs: 10,
      stall_deadline_secs: 1800,
      missing_result_deadline_secs: 3600,
      version: 2,
    }),
  )
  let currentSettings = settingsResponse()
  const queryWithUpdates = vi.fn((name: string) => {
    if (name === 'project.list') {
      return Promise.resolve({ projects: [project()] } satisfies ProjectListResponse)
    }
    if (name === 'herdr.defaults.get') {
      return Promise.resolve({
        defaults: {
          reconciliation_interval_secs: 300,
          stall_deadline_secs: 3600,
          missing_result_deadline_secs: 7200,
          version: 1,
        },
      } satisfies HerdrDefaultsGetResponse)
    }
    currentSettings = {
      ...currentSettings,
      settings: {
        reconciliation_interval_secs: 600,
        polling_fallback_enabled: true,
        polling_fallback_interval_secs: 10,
        stall_deadline_secs: 1800,
        missing_result_deadline_secs: 3600,
        version: 2,
      },
    }
    return Promise.resolve(currentSettings)
  })
  const transport = {
    query: queryWithUpdates,
    command,
    subscribe: () => () => undefined,
    onConnectionChange: () => () => undefined,
  } as unknown as IShellTransport
  return { transport, query: queryWithUpdates, command }
}

async function mounted() {
  const { transport, query, command } = harness()
  router.push('/settings/herdr')
  await router.isReady()
  const wrapper = mount(HerdrSettingsView, {
    global: {
      plugins: [createPinia(), router],
      provide: { [kanbanTransportKey as symbol]: transport },
    },
  })
  await flushPromises()
  return { wrapper, transport, query, command, store: useHerdrSettingsStore() }
}

describe('herdr-settings', () => {
  it('loads global defaults and project settings with diagnostics', async () => {
    const { wrapper, query } = await mounted()

    expect(query).toHaveBeenCalledWith('project.list', {})
    expect(query).toHaveBeenCalledWith('herdr.defaults.get', {})
    expect(query).toHaveBeenCalledWith('herdr.settings.get', { project_id: 1 })
    expect(
      ['defaults-reconciliation', 'settings-reconciliation'].map((testid) => {
        const { element } = wrapper.get(`[data-testid="${testid}"]`)
        return [roleOf(element), accessibleName(element)]
      }),
    ).toEqual([
      ['spinbutton', 'Reconciliation interval (seconds)'],
      ['spinbutton', 'Reconciliation interval (seconds)'],
    ])
    expect(wrapper.find('[data-testid="diagnostics-connected"]').text()).toBe('yes')
    expect(wrapper.find('[data-testid="diagnostics-session"]').text()).toBe('kanban-main')
  })

  it('saves updated project settings through the generated client', async () => {
    const { wrapper, command, store } = await mounted()
    store.settings = {
      reconciliation_interval_secs: 600,
      polling_fallback_enabled: true,
      polling_fallback_interval_secs: 10,
      stall_deadline_secs: 1800,
      missing_result_deadline_secs: 3600,
      version: 1,
    }

    await wrapper.find('[data-testid="save-project-settings"]').trigger('click')
    await flushPromises()

    expect(command).toHaveBeenCalledWith(
      'herdr.settings.update',
      expect.objectContaining({
        project_id: 1,
        reconciliation_interval_secs: 600,
        polling_fallback_enabled: true,
      }),
    )
    expect(store.settings?.version).toBe(2)
  })

  it('reports the default session and its target workspace when no session is named', async () => {
    const { wrapper, store } = await mounted()
    expect(wrapper.find('[data-testid="diagnostics-session"]').text()).toBe('kanban-main')
    expect(wrapper.find('[data-testid="diagnostics-herdr-workspace"]').text()).toBe('kanban.seed')

    store.diagnostics = store.diagnostics
      ? { ...store.diagnostics, session_name: null }
      : store.diagnostics
    await wrapper.vm.$nextTick()

    // An unnamed session renders the marker, not an empty field.
    expect(wrapper.find('[data-testid="diagnostics-session"]').text()).toBe('default session')
    expect(wrapper.find('[data-testid="diagnostics-herdr-workspace"]').text()).toBe('kanban.seed')
  })

  it('shows reconciliation, fallback polling, deadlines, and diagnostics fields', async () => {
    const { wrapper } = await mounted()

    expect(
      [
        'settings-polling-enabled',
        'settings-polling-interval',
        'settings-stall',
        'settings-missing-result',
      ].map((testid) => {
        const { element } = wrapper.get(`[data-testid="${testid}"]`)
        return [roleOf(element), accessibleName(element)]
      }),
    ).toEqual([
      ['checkbox', 'Enable polling fallback'],
      ['spinbutton', 'Polling fallback interval (seconds)'],
      ['spinbutton', 'Stall deadline (seconds)'],
      ['spinbutton', 'Missing-result deadline (seconds)'],
    ])
    expect(
      ['diagnostics-product-workspace', 'diagnostics-last-snapshot'].map((testid) => {
        const { element } = wrapper.get(`[data-testid="${testid}"]`)
        return [element.previousElementSibling?.textContent?.trim(), element.textContent?.trim()]
      }),
    ).toEqual([
      ['Product workspace', '/workspaces/kanban.seed'],
      ['Last snapshot', '2026-09-05T04:46:00Z'],
    ])
  })
})
