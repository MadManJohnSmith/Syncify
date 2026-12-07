/**
 * MigrationPaginatedPreview.spec.ts
 * M03b (#424): the migration view shows the paginated preview with counts by
 * collection and destination, navigates pages, cancels the load, and treats a
 * failed preflight as a blocking reason before the job can start.
 */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import MigrationView from '@/views/MigrationView.vue'
import { mockInvoke, resetMocks } from '../setup'

const stubs = { transition: true, teleport: true }

type Handler = (cmd: string, args?: Record<string, unknown>) => unknown
type Calls = Array<{ cmd: string; args?: Record<string, unknown> }>

const statuses = [
  { name: 'spotify', connected: true, account_email: 'user@example.com', library_count: 5, favorites_count: 5, playlists_count: 0, last_synced: null, credentials_invalid: false },
  { name: 'qobuz', connected: true, account_email: 'user@example.com', library_count: 0, favorites_count: 0, playlists_count: 0, last_synced: null, credentials_invalid: false },
]

const accounts = [
  { id: 11, service_id: 1, service_name: 'spotify', display_name: 'Source', is_active: true },
  { id: 20, service_id: 2, service_name: 'qobuz', display_name: 'Destination', is_active: true },
]

const readyReport = {
  schema_version: 113,
  ready: true,
  schema_issues: [],
  source_issues: [],
  destinations: [{ destination_service: 'qobuz', destination_account_id: 20, ready: true, issues: [] }],
}

const firstPage = {
  items: [
    { collection: 'tracks', external_id: 't1', title: 'First track', subtitle: 'Artist', playlist_id: null, playlist_name: null },
    { collection: 'tracks', external_id: 't2', title: 'Second track', subtitle: 'Artist', playlist_id: null, playlist_name: null },
  ],
  next_cursor: 'cursor-2',
  cancelled: false,
  counts: [
    { collection: 'tracks', total: 5 },
    { collection: 'albums', total: 2 },
    { collection: 'artists', total: 1 },
    { collection: 'playlists', total: 0 },
  ],
  destinations: [
    {
      destination_service: 'qobuz',
      destination_account_id: 20,
      total: 5,
      collections: [{ collection: 'tracks', total: 5, supported: true, requested: true, reason: null }],
    },
  ],
}

function backend(overrides: Record<string, unknown>, calls?: Calls): void {
  mockInvoke((cmd, args) => {
    calls?.push({ cmd, args })
    if (cmd in overrides) {
      const value = overrides[cmd]
      return typeof value === 'function' ? (value as Handler)(cmd, args) : value
    }
    if (cmd === 'get_service_statuses') return statuses
    if (cmd === 'get_accounts') return accounts
    if (cmd === 'get_migration_destinations') return ['qobuz']
    if (cmd === 'get_migration_history') return []
    if (cmd === 'get_migration_templates') return []
    if (cmd === 'preview_migration') return { total_tracks: 5, matched_tracks: 4, unmatched_tracks: 1, playlists: [] }
    return []
  })
}

async function clickNext(wrapper: VueWrapper): Promise<void> {
  const button = wrapper.findAll('button').find(b => b.text().includes('Next'))
  expect(button, 'button "Next" should exist').toBeTruthy()
  await button!.trigger('click')
  await flushPromises()
}

/** Walk the service → service flow up to the review step (one destination). */
async function openServiceReview(wrapper: VueWrapper): Promise<void> {
  await wrapper.find('[data-testid="mode-service-to-service"]').trigger('click')
  await flushPromises()
  await wrapper.find('[data-service-id="spotify"]').trigger('click')
  await flushPromises()
  await clickNext(wrapper) // source -> destination
  await wrapper.find('[data-service-id="qobuz"]').trigger('click')
  await flushPromises()
  await clickNext(wrapper) // destination -> review
  expect(wrapper.find('[data-testid="svc-review-step"]').exists()).toBe(true)
}

async function mountView(): Promise<VueWrapper> {
  const wrapper = mount(MigrationView, { global: { stubs } })
  await flushPromises()
  return wrapper
}

/** Walk the transfer wizard to its preview step (one destination). */
async function openWizardPreview(wrapper: VueWrapper): Promise<void> {
  await wrapper.find('[data-service-id="spotify"]').trigger('click')
  await flushPromises()
  await clickNext(wrapper) // source -> content (favorites selected by default)
  await clickNext(wrapper) // content -> destination
  await wrapper.find('[data-service-id="qobuz"]').trigger('click')
  await flushPromises()
  await clickNext(wrapper) // destination -> preview
  expect(wrapper.find('[data-testid="preview-description"]').exists()).toBe(true)
}

describe('paginated, cancellable migration preview (M03b #424)', () => {
  beforeEach(() => {
    resetMocks()
    vi.clearAllMocks()
  })

  it('shows counts by collection and destination and navigates pages without another round trip when already loaded', async () => {
    const calls: Calls = []
    let page = 0
    backend({
      preflight_migration: readyReport,
      preview_migration_page: () => {
        page += 1
        if (page === 1) return firstPage
        return {
          items: [{ collection: 'tracks', external_id: 't3', title: 'Third track', subtitle: null, playlist_id: null, playlist_name: null }],
          next_cursor: null,
          cancelled: false,
          counts: [],
          destinations: [],
        }
      },
    }, calls)
    const wrapper = await mountView()
    await openServiceReview(wrapper)

    // First page carries the counts by collection...
    expect(wrapper.find('[data-testid="preview-collection-count-tracks"]').text()).toContain('5')
    expect(wrapper.find('[data-testid="preview-collection-count-albums"]').text()).toContain('2')
    expect(wrapper.find('[data-testid="preview-collection-count-playlists"]').text()).toContain('0')
    // ...and by destination, with its total.
    expect(wrapper.find('[data-testid="preview-destination-qobuz"]').text()).toContain('5 items')
    expect(wrapper.find('[data-testid="preview-destination-qobuz-tracks"]').text()).toContain('included')
    expect(wrapper.findAll('[data-testid="preview-page-item"]').length).toBe(2)

    const firstCall = calls.find(c => c.cmd === 'preview_migration_page')
    expect(firstCall?.args).toMatchObject({ sourceService: 'spotify', sourceAccountId: 11, cursor: null })
    expect((firstCall?.args?.destinations as Array<Record<string, unknown>>)[0]).toMatchObject({ service: 'qobuz', accountId: 20 })

    // Later page loads from the stable cursor.
    await wrapper.find('[data-testid="preview-next-page"]').trigger('click')
    await flushPromises()
    expect(wrapper.findAll('[data-testid="preview-page-item"]').length).toBe(1)
    expect(wrapper.text()).toContain('Third track')
    const secondCall = calls.filter(c => c.cmd === 'preview_migration_page')[1]
    expect(secondCall?.args).toMatchObject({ cursor: 'cursor-2' })

    // Going back reuses the already loaded page: no extra IPC call.
    const callsBeforeBack = calls.filter(c => c.cmd === 'preview_migration_page').length
    await wrapper.find('[data-testid="preview-previous-page"]').trigger('click')
    await flushPromises()
    expect(wrapper.findAll('[data-testid="preview-page-item"]').length).toBe(2)
    expect(calls.filter(c => c.cmd === 'preview_migration_page').length).toBe(callsBeforeBack)
    wrapper.unmount()
  })

  it('cancel stops the load and never asks for another page', async () => {
    const calls: Calls = []
    let resolvePending: ((value: unknown) => void) | null = null
    const pending = new Promise(resolve => { resolvePending = resolve })
    backend({
      preflight_migration: readyReport,
      preview_migration_page: () => pending,
    }, calls)
    const wrapper = await mountView()
    await openServiceReview(wrapper)

    // The page is still loading: the cancel control is available.
    const cancel = wrapper.find('[data-testid="preview-cancel"]')
    expect(cancel.exists()).toBe(true)
    expect(cancel.attributes('disabled')).toBeUndefined()
    await cancel.trigger('click')
    await flushPromises()

    const cancelCall = calls.find(c => c.cmd === 'cancel_migration_preview')
    expect(cancelCall, 'cancel_migration_preview should be invoked').toBeTruthy()
    expect(typeof cancelCall!.args?.previewId).toBe('string')
    expect(String(cancelCall!.args?.previewId).length).toBeGreaterThan(0)
    expect(wrapper.find('[data-testid="preview-cancelled"]').exists()).toBe(true)
    expect(wrapper.find('[data-testid="preview-next-page"]').exists()).toBe(false)

    // A late page cannot repopulate the cancelled view nor trigger another call.
    resolvePending!({ items: [], next_cursor: 'cursor-2', cancelled: false, counts: [], destinations: [] })
    await flushPromises()
    expect(wrapper.find('[data-testid="preview-cancelled"]').exists()).toBe(true)
    expect(calls.filter(c => c.cmd === 'preview_migration_page').length).toBe(1)
    wrapper.unmount()
  })

  it.each([
    {
      label: 'review de servicio',
      overrides: {
        preflight_migration: {
          schema_version: 113,
          ready: false,
          schema_issues: [],
          source_issues: [],
          destinations: [{
            destination_service: 'qobuz',
            destination_account_id: 20,
            ready: false,
            issues: [{ check: 'capability', message: "does not support the 'albums' collection" }],
          }],
        },
        preview_migration_page: firstPage,
      },
      open: openServiceReview,
      reason: "qobuz capability: does not support the 'albums' collection",
      expectCounts: true,
      expectPreflightArgs: undefined,
      staysOn: 'svc-review-step',
      absentTestId: undefined,
      noStartCommand: 'start_migration',
    },
    {
      label: 'preview del wizard',
      overrides: {
        get_migration_capabilities: [
          { service: 'qobuz', collections: [
            { collection: 'tracks', supported: true },
            { collection: 'albums', supported: false },
            { collection: 'artists', supported: false },
            { collection: 'playlists', supported: false },
          ] },
        ],
        preflight_migration: {
          schema_version: 113,
          ready: false,
          schema_issues: [],
          source_issues: [{ check: 'credentials', message: 'spotify has no stored credentials' }],
          destinations: [],
        },
        preview_migration_page: firstPage,
      },
      open: openWizardPreview,
      reason: 'credentials: spotify has no stored credentials',
      expectCounts: false,
      expectPreflightArgs: {
        sourceService: 'spotify',
        sourceAccountId: 11,
        collections: ['tracks'],
        destinations: [{ service: 'qobuz', accountId: 20 }],
      },
      staysOn: 'preview-description',
      absentTestId: 'start-transfer-btn',
      noStartCommand: undefined,
    },
  ])('$label: a failed preflight blocks advancing and sends the selected collections', async (c) => {
    const calls: Calls = []
    backend(c.overrides, calls)
    const wrapper = await mountView()
    await c.open(wrapper)

    const blocked = wrapper.find('[data-testid="preview-preflight-blocked"]')
    expect(blocked.exists()).toBe(true)
    expect(blocked.text()).toContain('Migration blocked by preflight')
    expect(wrapper.find('[data-testid="preview-preflight-reason"]').text()).toContain(c.reason)
    if (c.expectCounts) {
      // The preview itself still shows its counts: only executing is blocked.
      expect(wrapper.find('[data-testid="preview-collection-count-tracks"]').exists()).toBe(true)
    }
    if (c.expectPreflightArgs) {
      const preflightCall = calls.find(call => call.cmd === 'preflight_migration')
      expect(preflightCall?.args).toMatchObject(c.expectPreflightArgs)
    }

    const next = wrapper.findAll('button').find(b => b.text().includes('Next'))
    expect(next?.attributes('disabled')).toBeDefined()
    await next!.trigger('click')
    await flushPromises()
    // Still on the same step: the wizard cannot advance to the job.
    expect(wrapper.find(`[data-testid="${c.staysOn}"]`).exists()).toBe(true)
    if (c.absentTestId) {
      expect(wrapper.find(`[data-testid="${c.absentTestId}"]`).exists()).toBe(false)
    }
    if (c.noStartCommand) {
      expect(calls.some(call => call.cmd === c.noStartCommand)).toBe(false)
    }
    wrapper.unmount()
  })
})
