/**
 * MigrationPaginatedPreview.spec.ts
 * M03b (#424): the migration view shows the paginated preview with counts by
 * collection and destination, navigates pages, cancels the load, and treats a
 * failed preflight as a blocking reason before the job can start.
 */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import MigrationView from '@/views/MigrationView.vue'
import MigrationPreviewPanel from '@/components/MigrationPreviewPanel.vue'
import { mockInvoke, resetMocks } from '../setup'

const stubs = { transition: true, teleport: true }

type Handler = (cmd: string, args?: Record<string, unknown>) => unknown
type Calls = Array<{ cmd: string; args?: Record<string, unknown> }>

const statuses = [
  { name: 'spotify', connected: true, account_email: 'user@example.com', library_count: 5, favorites_count: 5, playlists_count: 0, last_synced: null, credentials_invalid: false },
  { name: 'qobuz', connected: true, account_email: 'user@example.com', library_count: 0, favorites_count: 0, playlists_count: 0, last_synced: null, credentials_invalid: false },
]

const accounts = [
  { id: 11, service_id: 1, service_name: 'spotify', display_name: 'Source', email: null, is_active: true, last_synced: null, created_at: '2026-01-01T00:00:00Z' },
  { id: 20, service_id: 2, service_name: 'qobuz', display_name: 'Destination', email: null, is_active: true, last_synced: null, created_at: '2026-01-01T00:00:00Z' },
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

/** Walk the unified Single-source wizard to its preview step (one destination). */
async function openPreview(wrapper: VueWrapper): Promise<void> {
  await wrapper.find('[data-service-id="spotify"]').trigger('click')
  await flushPromises()
  await clickNext(wrapper) // source -> destination & inline content
  await wrapper.find('[data-service-id="qobuz"]').trigger('click')
  await flushPromises()
  await clickNext(wrapper) // destination -> preview
  expect(wrapper.find('[data-testid="preview-description"]').exists()).toBe(true)
}

async function mountView(): Promise<VueWrapper> {
  const wrapper = mount(MigrationView, { global: { stubs } })
  await flushPromises()
  return wrapper
}

const defaultOptions = {
  match_threshold: 0.8,
  skip_unmatched: true,
  create_playlists: true,
  merge_existing: false,
  download_matched: true,
}

async function mountPreviewPanel(): Promise<VueWrapper> {
  const wrapper = mount(MigrationPreviewPanel, {
    props: {
      sourceService: 'spotify',
      sourceAccountId: 11,
      destinations: [{ service: 'qobuz', accountId: 20 }],
      collections: ['tracks'],
      options: defaultOptions,
      accounts,
    },
    global: { stubs },
  })
  await flushPromises()
  return wrapper
}

describe('paginated, cancellable migration preview (M03b #424) & unified Step 3 inline preflight', () => {
  beforeEach(() => {
    resetMocks()
    vi.clearAllMocks()
  })

  it('MigrationPreviewPanel shows counts by collection and destination and navigates pages without another round trip when already loaded', async () => {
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
    const wrapper = await mountPreviewPanel()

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

  it('MigrationPreviewPanel cancel stops the load and never asks for another page', async () => {
    const calls: Calls = []
    let resolvePending: ((value: unknown) => void) | null = null
    const pending = new Promise(resolve => { resolvePending = resolve })
    backend({
      preflight_migration: readyReport,
      preview_migration_page: () => pending,
    }, calls)
    const wrapper = await mountPreviewPanel()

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

  it('Step 3 runs preflight_migration and preview_migration without preview_migration_page, renders one cancel button while loading, and shows non-track collection badges', async () => {
    const calls: Calls = []
    let resolvePreview: ((value: unknown) => void) | null = null
    const pendingPreview = new Promise(resolve => { resolvePreview = resolve })
    backend({
      get_migration_capabilities: [
        { service: 'qobuz', collections: [
          { collection: 'tracks', supported: true },
          { collection: 'albums', supported: true },
          { collection: 'artists', supported: true },
          { collection: 'playlists', supported: true },
        ] },
      ],
      preflight_migration: readyReport,
      preview_migration: () => pendingPreview,
    }, calls)
    const wrapper = await mountView()
    await openPreview(wrapper)

    // While loading: at most one cancel button and zero pagination buttons
    const cancelButtons = wrapper.findAll('[data-testid="preview-step"] button').filter(b => /cancel/i.test(b.text()))
    expect(cancelButtons).toHaveLength(1)
    expect(wrapper.find('[data-testid="cancel-comparison"]').exists()).toBe(true)
    expect(wrapper.find('[data-testid="preview-cancel"]').exists()).toBe(false)

    resolvePreview!({
      total_tracks: 5,
      matched_tracks: 4,
      unmatched_tracks: 1,
      playlists: [
        { id: 'pl-1', name: 'Late Night Synth', track_count: 10, matched_count: 9 },
      ],
    })
    await flushPromises()

    expect(calls.filter(c => c.cmd === 'preflight_migration')).toHaveLength(1)
    expect(calls.filter(c => c.cmd === 'preview_migration')).toHaveLength(1)
    expect(calls.some(c => c.cmd === 'preview_migration_page')).toBe(false)
    expect(wrapper.find('[data-testid="preview-preflight-ready"]').exists()).toBe(true)
    expect(wrapper.find('[data-testid="preview-previous-page"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="preview-next-page"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="preview-collection-badge-playlists"]').text()).toMatch(/1 Playlist included/)
    expect(wrapper.find('[data-testid="preview-collection-badge-albums"]').exists()).toBe(true)
    expect(wrapper.find('[data-testid="preview-collection-badge-artists"]').exists()).toBe(true)
    expect(wrapper.text()).not.toMatch(/Earlier page|Later page/)
    expect(wrapper.text()).not.toMatch(/Track-level matches are computed and reviewed once the transfer starts\./)
    wrapper.unmount()
  })

  it.each([
    {
      label: 'preflight de destino',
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
      open: openPreview,
      reason: "qobuz capability: does not support the 'albums' collection",
      expectCounts: true,
      expectPreflightArgs: undefined,
      staysOn: 'preview-description',
      absentTestId: 'start-transfer-btn',
      noStartCommand: 'start_migration',
    },
    {
      label: 'preflight de origen',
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
      open: openPreview,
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
    expect(wrapper.find('[data-testid="preview-retry-preflight"]').exists()).toBe(true)
    expect(calls.some(call => call.cmd === 'preview_migration_page')).toBe(false)
    if (c.expectCounts) {
      // The preview itself still shows its counts: only executing is blocked.
      expect(wrapper.find('[data-testid="preview-total"]').exists()).toBe(true)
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
