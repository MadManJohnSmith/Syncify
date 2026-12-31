/**
 * MigrationSingleSourceConsolidation.spec.ts
 * Verifies the unified 4-step Single-source migration wizard alongside Multi-source:
 * - Two mode tabs (Single-source, Multi-source) and four steps (Source, Destination, Preview, Transfer)
 * - Single-destination enforcement and inline content selection in Step 2
 * - Preset creation/application bound to unified single-source state & disabled in Multi-source
 * - Legacy multi-destination preset compatibility (clamps to first destination)
 * - Human-readable service names, account labels, and plain preflight copy
 */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import MigrationView from '@/views/MigrationView.vue'
import { mockInvoke, resetMocks } from '../setup'

vi.mock('vue-router', () => ({
  useRouter: () => ({ push: vi.fn() }),
  useRoute: () => ({ query: {}, params: {} }),
}))

const stubs = { transition: true, teleport: true }

const statuses = [
  { name: 'spotify', connected: true, account_email: 'ana@spotify.com', library_count: 10, favorites_count: 8, playlists_count: 2, last_synced: null, credentials_invalid: false },
  { name: 'qobuz', connected: true, account_email: 'ana@qobuz.com', library_count: 5, favorites_count: 5, playlists_count: 1, last_synced: null, credentials_invalid: false },
  { name: 'tidal', connected: true, account_email: 'ana@tidal.com', library_count: 2, favorites_count: 2, playlists_count: 0, last_synced: null, credentials_invalid: false },
  { name: 'soundcloud', connected: true, account_email: 'ana@soundcloud.com', library_count: 1, favorites_count: 1, playlists_count: 0, last_synced: null, credentials_invalid: false },
]

const accounts = [
  { id: 11, service_id: 1, service_name: 'spotify', display_name: 'Ana Spotify', email: 'ana@spotify.com', is_active: true },
  { id: 21, service_id: 2, service_name: 'qobuz', display_name: 'Ana Qobuz', email: 'ana@qobuz.com', is_active: true },
  { id: 31, service_id: 3, service_name: 'tidal', display_name: 'Ana Tidal', email: 'ana@tidal.com', is_active: true },
  { id: 41, service_id: 4, service_name: 'soundcloud', display_name: 'Ana SoundCloud', email: 'ana@soundcloud.com', is_active: true },
]

const capabilities = [
  {
    service: 'qobuz',
    collections: [
      { collection: 'tracks', supported: true },
      { collection: 'albums', supported: true },
      { collection: 'artists', supported: true },
      { collection: 'playlists', supported: true },
    ],
  },
  {
    service: 'tidal',
    collections: [
      { collection: 'tracks', supported: true },
      { collection: 'albums', supported: true },
      { collection: 'artists', supported: false },
      { collection: 'playlists', supported: true },
    ],
  },
  {
    service: 'soundcloud',
    collections: [
      { collection: 'tracks', supported: true },
      { collection: 'albums', supported: false },
      { collection: 'artists', supported: false },
      { collection: 'playlists', supported: false },
    ],
  },
]

const readyPreflight = {
  schema_version: 113,
  ready: true,
  schema_issues: [],
  source_issues: [],
  destinations: [{ destination_service: 'qobuz', destination_account_id: 21, ready: true, issues: [] }],
}

const previewPage = {
  items: [
    { collection: 'tracks', external_id: 't1', title: 'Track One', subtitle: 'Artist One', playlist_id: null, playlist_name: null },
  ],
  next_cursor: null,
  cancelled: false,
  counts: [
    { collection: 'tracks', total: 8 },
    { collection: 'albums', total: 2 },
    { collection: 'artists', total: 1 },
    { collection: 'playlists', total: 1 },
  ],
  destinations: [
    {
      destination_service: 'qobuz',
      destination_account_id: 21,
      total: 12,
      collections: [
        { collection: 'tracks', total: 8, supported: true, requested: true, reason: null },
        { collection: 'playlists', total: 1, supported: true, requested: true, reason: null },
      ],
    },
  ],
}

type Calls = Array<{ cmd: string; args?: Record<string, unknown> }>

function setupBackend(overrides: Record<string, unknown> = {}, calls?: Calls): void {
  mockInvoke((cmd, args) => {
    calls?.push({ cmd, args })
    if (cmd in overrides) {
      const value = overrides[cmd]
      return typeof value === 'function' ? (value as (a?: Record<string, unknown>) => unknown)(args) : value
    }
    if (cmd === 'get_service_statuses') return statuses
    if (cmd === 'get_accounts') return accounts
    if (cmd === 'get_migration_destinations') return ['qobuz', 'tidal', 'soundcloud']
    if (cmd === 'get_migration_capabilities') return capabilities
    if (cmd === 'get_migration_history') return []
    if (cmd === 'get_migration_templates') return []
    if (cmd === 'preflight_migration') return readyPreflight
    if (cmd === 'preview_migration_page') return previewPage
    if (cmd === 'preview_migration') return { total_tracks: 8, matched_tracks: 7, unmatched_tracks: 1, playlists: [] }
    if (cmd === 'save_migration_template') return 99
    return []
  })
}

async function clickNext(wrapper: VueWrapper): Promise<void> {
  const btn = wrapper.findAll('button').find(b => b.text().includes('Next'))
  expect(btn, 'Next button should exist').toBeTruthy()
  await btn!.trigger('click')
  await flushPromises()
}

describe('Single-source migration wizard consolidation', () => {
  beforeEach(() => {
    resetMocks()
    vi.clearAllMocks()
  })

  it('renders exactly two mode tabs (Single-source, Multi-source) and a 4-step progress bar', async () => {
    setupBackend()
    const wrapper = mount(MigrationView, { global: { stubs } })
    await flushPromises()

    const tabs = wrapper.findAll('[role="tab"]')
    expect(tabs).toHaveLength(2)
    expect(tabs[0].attributes('data-testid')).toBe('mode-single-source')
    expect(tabs[0].text()).toMatch(/Single-source/)
    expect(tabs[0].attributes('aria-selected')).toBe('true')
    expect(tabs[1].attributes('data-testid')).toBe('mode-multi-source')
    expect(tabs[1].text()).toMatch(/Multi-source/)
    expect(wrapper.find('[data-testid="mode-service-to-service"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="mode-transfer"]').exists()).toBe(false)

    const stepProgress = wrapper.find('.step-progress')
    expect(stepProgress.classes()).not.toContain('overflow-x-auto')
    const stepList = stepProgress.find('ol')
    expect(stepList.classes()).toContain('grid-cols-1')
    expect(stepList.classes()).not.toContain('min-w-[420px]')

    const steps = wrapper.findAll('.step-progress [data-testid^="wizard-step-"]')
    expect(steps.map(s => s.attributes('data-testid'))).toEqual([
      'wizard-step-source',
      'wizard-step-destination',
      'wizard-step-preview',
      'wizard-step-transfer',
    ])
    wrapper.unmount()
  })

  it('enforces single-destination selection and inline content gating in Step 2', async () => {
    setupBackend()
    const wrapper = mount(MigrationView, { global: { stubs } })
    await flushPromises()

    await wrapper.find('[data-service-id="spotify"]').trigger('click')
    await clickNext(wrapper) // -> Step 2: Destination & inline content

    expect(wrapper.find('[data-testid="destination-step"]').exists()).toBe(true)
    expect(wrapper.find('[data-testid="one-destination-note"]').text()).toMatch(/one destination at a time/i)

    // Pick Qobuz: all 4 collections supported and selected by default
    await wrapper.find('[data-service-id="qobuz"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-testid="inline-content-selection"]').exists()).toBe(true)
    expect(wrapper.find('[data-content-id="favorites"]').attributes('aria-pressed')).toBe('true')
    expect(wrapper.find('[data-content-id="albums"]').attributes('aria-pressed')).toBe('true')
    expect(wrapper.find('[data-content-id="artists"]').attributes('aria-pressed')).toBe('true')
    expect(wrapper.find('[data-content-id="playlists"]').attributes('aria-pressed')).toBe('true')

    // Pick Tidal: replaces Qobuz (single destination) and immediately disables unsupported Artists
    await wrapper.find('[data-service-id="tidal"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-service-id="qobuz"]').attributes('aria-pressed')).toBe('false')
    expect(wrapper.find('[data-service-id="tidal"]').attributes('aria-pressed')).toBe('true')
    expect(wrapper.find('[data-content-id="artists"]').attributes('disabled')).toBeDefined()
    expect(wrapper.find('[data-content-id="artists"]').attributes('aria-pressed')).toBe('false')
    expect(wrapper.find('[data-content-id="favorites"]').attributes('aria-pressed')).toBe('true')
    expect(wrapper.find('[data-content-id="albums"]').attributes('aria-pressed')).toBe('true')
    expect(wrapper.find('[data-content-id="playlists"]').attributes('aria-pressed')).toBe('true')

    wrapper.unmount()
  })

  it('disables Create Preset in Multi-source mode, saves from Single-source, and clamps legacy multi-destination presets', async () => {
    const calls: Calls = []
    const legacyPreset = {
      id: 7,
      name: 'Legacy Dual Dest',
      description: 'Legacy preset',
      source_service: 'spotify',
      destination_service: 'qobuz',
      options: JSON.stringify({
        source_account_id: 11,
        destinations: ['qobuz', 'tidal'],
        destination_accounts: { qobuz: 21, tidal: 31 },
        content: ['favorites', 'playlists'],
      }),
      created_at: '2026-01-01T00:00:00Z',
    }
    setupBackend({ get_migration_templates: [legacyPreset] }, calls)
    const wrapper = mount(MigrationView, { global: { stubs } })
    await flushPromises()

    // In Multi-source mode, Create Preset is disabled with a plain explanation
    await wrapper.find('[data-testid="mode-multi-source"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-testid="create-preset-btn"]').attributes('disabled')).toBeDefined()
    expect(wrapper.find('[data-testid="presets-single-source-note"]').text()).toMatch(/single-source/i)

    // Applying a legacy multi-destination preset switches to Single-source and keeps only the first destination
    const usePresetBtn = wrapper.find('[data-testid="template-apply"]')
    expect(usePresetBtn.exists()).toBe(true)
    await usePresetBtn.trigger('click')
    await flushPromises()

    expect(wrapper.find('[data-testid="mode-single-source"]').attributes('aria-selected')).toBe('true')
    expect(wrapper.find('[data-testid="create-preset-btn"]').attributes('disabled')).toBeUndefined()

    const state = (wrapper.vm as unknown as { $: { setupState: Record<string, unknown> } }).$.setupState
    expect(state.destinationServices).toEqual(['qobuz'])

    // Opening Save as Preset shows readable service & account summary
    await wrapper.find('[data-testid="create-preset-btn"]').trigger('click')
    await flushPromises()
    const summaryText = wrapper.find('[data-testid="save-preset-summary"]').text()
    expect(summaryText).toMatch(/Spotify/)
    expect(summaryText).toMatch(/Qobuz/)
    expect(summaryText).toMatch(/Ana Spotify/)
    expect(summaryText).toMatch(/Ana Qobuz/)

    wrapper.unmount()
  })

  it('renders human-readable service/account labels and plain preflight copy in Preview and Transfer steps', async () => {
    setupBackend()
    const wrapper = mount(MigrationView, { global: { stubs } })
    await flushPromises()

    await wrapper.find('[data-service-id="spotify"]').trigger('click')
    await clickNext(wrapper) // -> Step 2
    await wrapper.find('[data-service-id="qobuz"]').trigger('click')
    await flushPromises()
    await clickNext(wrapper) // -> Step 3: Preview

    const preflightOk = wrapper.find('[data-testid="preview-preflight-ready"]')
    expect(preflightOk.exists()).toBe(true)
    expect(preflightOk.text()).toMatch(/Preflight checks passed\. Ready to review and start\./)
    expect(preflightOk.text()).not.toMatch(/schema v/i)

    const previewPanel = wrapper.find('[data-testid="migration-preview-panel"]')
    expect(previewPanel.text()).toMatch(/Spotify/)
    expect(previewPanel.text()).toMatch(/Qobuz/)
    expect(previewPanel.text()).toMatch(/Ana Qobuz/)
    expect(previewPanel.text()).not.toMatch(/#11|#21|account 11|account 21/)

    await clickNext(wrapper) // -> Step 4: Transfer
    const safetyReview = wrapper.find('[data-testid="transfer-safety-review"]')
    expect(safetyReview.text()).toMatch(/Spotify/)
    expect(safetyReview.text()).toMatch(/Qobuz/)
    expect(safetyReview.text()).toMatch(/Ana Spotify/)
    expect(safetyReview.text()).toMatch(/Ana Qobuz/)
    expect(safetyReview.text()).not.toMatch(/#11|#21|account 11|account 21/)
    expect(wrapper.find('[data-testid="batch-blocked"]').exists()).toBe(false)

    wrapper.unmount()
  })
})
