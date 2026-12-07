/**
 * AccountsMigrationNoMocks.spec.ts
 * [3.2] Wizard coverage: the transfer assistant must render only real backend
 * state (manual match, batch guard, start error, real progress + cancel).
 */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import MigrationView from '@/views/MigrationView.vue'
import { mockInvoke, resetMocks, emitMockEvent } from '../setup'
import type { MigrationJob } from '@/api/types'

const mockPush = vi.fn()
vi.mock('vue-router', () => ({
  useRouter: () => ({
    push: mockPush,
  }),
  useRoute: () => ({
    query: {},
    params: {},
  }),
}))

/**
 * [3.2] Wizard coverage: the transfer assistant must render only real backend
 * state. These tests fail if any of the removed mocks (fake progress numbers,
 * fixed match rows, fake active syncs, mock templates, dead buttons) reappear.
 */
describe('MigrationView wizard — real state only (post-audit 3.2)', () => {
  // Transitions/Teleports are stubbed so steps and modals render synchronously.
  const stubs = { transition: true, teleport: true }

  type Handler = (cmd: string, args?: Record<string, unknown>) => unknown

  /** The capability matrix the backend declares (M00): tracks everywhere,
   * playlists only where the engine can create and fill them. */
  const capabilities = ['qobuz', 'tidal', 'spotify', 'deezer', 'soundcloud'].map(service => ({
    service,
    collections: [
      { collection: 'tracks', supported: true },
      { collection: 'albums', supported: false },
      { collection: 'artists', supported: false },
      { collection: 'playlists', supported: service === 'qobuz' || service === 'tidal' },
    ],
  }))

  /** Service statuses the backend would report for a user with spotify/qobuz/tidal connected. */
  const connectedStatuses = [
    { name: 'spotify', connected: true, account_email: 'user@example.com', library_count: 10, favorites_count: 8, playlists_count: 2, last_synced: null, credentials_invalid: false },
    { name: 'qobuz', connected: true, account_email: 'user@example.com', library_count: 0, favorites_count: 0, playlists_count: 0, last_synced: null, credentials_invalid: false },
    { name: 'tidal', connected: true, account_email: 'user@example.com', library_count: 0, favorites_count: 0, playlists_count: 0, last_synced: null, credentials_invalid: false },
    { name: 'deezer', connected: false, account_email: null, library_count: 0, favorites_count: 0, playlists_count: 0, last_synced: null, credentials_invalid: false },
  ]

  const reviewJob: MigrationJob = {
    id: 'job-1',
    source_service: 'spotify',
    destination_service: 'qobuz',
    source_account_id: null,
    destination_account_id: null,
    source_playlist_ids: null,
    collections: null,
    options: '{}',
    status: 'completed',
    total_items: 1,
    completed_items: 0,
    failed_items: 0,
    skipped_items: 1,
    started_at: '2026-03-30T10:00:00Z',
    completed_at: '2026-03-30T10:05:00Z',
    error_message: null,
    created_at: '2026-03-30T10:00:00Z',
  }

  const reviewItem = {
    id: 7,
    job_id: 'job-1',
    source_track_id: 'src-1',
    source_track_title: 'Unknown Track',
    source_track_artist: 'Unknown Artist',
    source_track_album: null,
    source_playlist_id: null,
    source_playlist_name: null,
    destination_track_id: null,
    match_confidence: null,
    match_method: null,
    status: 'skipped',
    error_message: null,
    processed_at: null,
    created_at: '2026-03-30T10:00:00Z',
  }

  beforeEach(() => {
    resetMocks()
    vi.clearAllMocks()
  })

  /** Build a mockInvoke handler that records every command and answers from `overrides`. */
  function backend(overrides: Record<string, unknown>, calls?: Array<{ cmd: string; args?: Record<string, unknown> }>): Handler {
    mockInvoke((cmd, args) => {
      calls?.push({ cmd, args })
      if (cmd in overrides) return overrides[cmd]
      if (cmd === 'get_service_statuses') return connectedStatuses
      if (cmd === 'get_migration_destinations') return ['qobuz', 'tidal', 'spotify', 'deezer', 'soundcloud']
      if (cmd === 'get_migration_capabilities') return capabilities
      if (cmd === 'get_migration_history') return []
      if (cmd === 'get_migration_templates') return []
      return []
    })
    return (cmd) => (cmd in overrides ? overrides[cmd] : null)
  }

  async function clickButtonByText(wrapper: VueWrapper, text: string): Promise<void> {
    const button = wrapper.findAll('button').find(b => b.text().trim() === text)
    expect(button, `button "${text}" should exist`).toBeTruthy()
    await button!.trigger('click')
    await flushPromises()
  }

  async function clickNext(wrapper: VueWrapper): Promise<void> {
    const button = wrapper.findAll('button').find(b => b.text().includes('Next'))
    expect(button, 'button "Next" should exist').toBeTruthy()
    await button!.trigger('click')
    await flushPromises()
  }

  /** Drive the wizard: source=spotify (card 0), content, destinations (card indexes), preview. */
  async function goToPreviewStep(wrapper: VueWrapper, destinationIndexes: number[] = [1]): Promise<void> {
    await wrapper.findAll('.service-card')[0].trigger('click')
    await flushPromises()
    await clickNext(wrapper) // -> content
    await clickNext(wrapper) // -> destination (favorites preselected)
    const cards = wrapper.findAll('.service-card')
    for (const idx of destinationIndexes) {
      await cards[idx].trigger('click')
      await flushPromises()
    }
    await clickNext(wrapper) // -> preview (loads preview_migration)
    await flushPromises()
  }

  it('Search Manually opens a real modal wired to search_destination_track and manual_match_item (FE-2)', async () => {
    const calls: Array<{ cmd: string; args?: Record<string, unknown> }> = []
    backend(
      {
        get_accounts: [
          { id: 11, service_id: 1, service_name: 'spotify', is_active: true },
          { id: 20, service_id: 2, service_name: 'qobuz', is_active: true },
        ],
        get_migration_history: [{ ...reviewJob, source_account_id: 11, destination_account_id: 20 }],
        get_migration_items_by_status: [reviewItem],
        preview_migration: { total_tracks: 1, matched_tracks: 0, unmatched_tracks: 1, playlists: [] },
        search_destination_track: [
          { track_id: 'dest-1', title: 'Unknown Track (Deluxe)', artist: 'Unknown Artist', album: 'Deluxe Edition', duration_ms: 200000, quality: 'FLAC', confidence: 0.9 },
        ],
        manual_match_item: 'Item matched',
      },
      calls,
    )
    const wrapper = mount(MigrationView, { global: { stubs } })
    await flushPromises()
    await goToPreviewStep(wrapper)

    // Real review row from the last migration on this route
    const row = wrapper.find('[data-testid="review-item-row"]')
    expect(row.exists()).toBe(true)
    expect(row.text()).toContain('Unknown Track')

    await clickButtonByText(wrapper, 'Search Manually')
    const modal = wrapper.find('[data-testid="manual-match-modal"]')
    expect(modal.exists()).toBe(true)

    await wrapper.find('[data-testid="manual-match-search-input"]').setValue('Unknown Track Unknown Artist')
    await wrapper.find('[data-testid="manual-match-search-btn"]').trigger('click')
    await flushPromises()

    const searchCall = calls.find(c => c.cmd === 'search_destination_track')
    expect(searchCall).toBeTruthy()
    expect(searchCall!.args?.service).toBe('qobuz')
    expect(searchCall!.args?.query).toBe('Unknown Track Unknown Artist')

    const result = wrapper.find('[data-testid="manual-match-result"]')
    expect(result.exists()).toBe(true)
    expect(result.text()).toContain('Unknown Track (Deluxe)')

    await wrapper.find('[data-testid="manual-match-apply"]').trigger('click')
    await flushPromises()

    const matchCall = calls.find(c => c.cmd === 'manual_match_item')
    expect(matchCall).toBeTruthy()
    expect(matchCall!.args?.itemId).toBe(7)
    expect(matchCall!.args?.destinationTrackId).toBe('dest-1')

    // Modal closes after the match is saved
    expect(wrapper.find('[data-testid="manual-match-modal"]').exists()).toBe(false)
  })

  it('blocks batch writes when only the first selected destination has been previewed (FE-4)', async () => {
    const calls: Array<{ cmd: string; args?: Record<string, unknown> }> = []
    backend(
      {
        preview_migration: { total_tracks: 100, matched_tracks: 90, unmatched_tracks: 10, playlists: [] },
        start_migration: 'job-x',
      },
      calls,
    )
    const wrapper = mount(MigrationView, { global: { stubs } })
    await flushPromises()

    // Source
    await wrapper.findAll('.service-card')[0].trigger('click')
    await flushPromises()
    await clickNext(wrapper)
    // Content: favorites (preselected) + playlists
    await wrapper.findAll('.content-card')[1].trigger('click')
    await flushPromises()
    await clickNext(wrapper)
    // Destinations: qobuz (1) + tidal (2)
    const cards = wrapper.findAll('.service-card')
    await cards[1].trigger('click')
    await flushPromises()
    await cards[2].trigger('click')
    await flushPromises()
    await clickNext(wrapper) // -> preview
    await flushPromises()
    // Toggle skipNotFound on
    await wrapper.find('[data-testid="skip-not-found-toggle"]').trigger('click')
    await clickNext(wrapper) // -> transfer
    await flushPromises()

    await wrapper.find('[data-testid="start-transfer-btn"]').trigger('click')
    await flushPromises()

    const startCalls = calls.filter(c => c.cmd === 'start_migration')
    expect(startCalls).toHaveLength(0)
    expect(wrapper.find('[data-testid="batch-blocked"]').exists()).toBe(true)
    expect(wrapper.find('[data-testid="transfer-complete"]').exists()).toBe(false)
  })

  it('shows a real error and returns to the ready screen when the backend refuses to start (FE-4)', async () => {
    backend({
      preview_migration: { total_tracks: 100, matched_tracks: 90, unmatched_tracks: 10, playlists: [] },
      start_migration: null,
    })
    const wrapper = mount(MigrationView, { global: { stubs } })
    await flushPromises()
    await goToPreviewStep(wrapper)
    await clickNext(wrapper) // -> transfer
    await flushPromises()

    await wrapper.find('[data-testid="confirm-transfer"]').setValue(true)
    await wrapper.find('[data-testid="start-transfer-btn"]').trigger('click')
    await flushPromises()

    // Error surfaced, not a hung progress screen
    expect(wrapper.find('[data-testid="transfer-error"]').exists()).toBe(true)
    expect(wrapper.text()).toContain('Could not start the migration')
    expect(wrapper.text()).not.toContain('Transferring...')
    // Ready screen with the Start button available again
    expect(wrapper.find('[data-testid="start-transfer-btn"]').exists()).toBe(true)
  })

  it('renders real progress from migration-progress events and cancels the running job id (FE-1)', async () => {
    let resolveStart!: (value: unknown) => void
    mockInvoke((cmd) => {
      if (cmd === 'start_migration') {
        return new Promise((resolve) => { resolveStart = resolve })
      }
      if (cmd === 'get_service_statuses') return connectedStatuses
      if (cmd === 'get_migration_destinations') return ['qobuz', 'tidal', 'spotify', 'deezer', 'soundcloud']
      if (cmd === 'get_migration_capabilities') return capabilities
      if (cmd === 'preview_migration') return { total_tracks: 100, matched_tracks: 90, unmatched_tracks: 10, playlists: [] }
      return []
    })
    const wrapper = mount(MigrationView, { global: { stubs } })
    await flushPromises()
    await goToPreviewStep(wrapper)
    await clickNext(wrapper) // -> transfer
    await flushPromises()

    await wrapper.find('[data-testid="confirm-transfer"]').setValue(true)
    await wrapper.find('[data-testid="start-transfer-btn"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-testid="transfer-progress"]').exists()).toBe(true)

    emitMockEvent('migration-progress', {
      job_id: 'job-42',
      current_item: 37,
      total_items: 100,
      current_track: 'Real Song',
      status: 'running',
      completed_count: 34,
      failed_count: 2,
      skipped_count: 1,
      percent: 37,
      speed: 12.5,
      eta: '5 min 20 s',
      current_action: "Adding 'Real Song' to Qobuz favorites...",
    })
    await flushPromises()

    const text = wrapper.text()
    expect(text).toContain('37 / 100')
    expect(text).toContain('37%')
    expect(text).toContain("Adding 'Real Song' to Qobuz favorites...")
    expect(text).toContain('Failed: Real Song')
    expect(text).toContain('5 min 20 s')

    await clickButtonByText(wrapper, 'Cancel Transfer')
    await flushPromises()

    // Cancel uses the job id carried by the progress events (start has not resolved yet)
    // — regression for the useMigration.cancel fallback to progress.job_id.
    const cancelMock = (await import('@tauri-apps/api/core')).invoke as unknown as ReturnType<typeof vi.fn>
    const cancelArgs = cancelMock.mock.calls.find((c: unknown[]) => c[0] === 'cancel_migration')
    expect(cancelArgs).toBeTruthy()
    expect(cancelArgs![1]).toEqual({ jobId: 'job-42' })

    // Resolve the pending start; the cancelled status must not hang the screen
    resolveStart('job-42')
    await flushPromises()
    expect(wrapper.text()).toContain('Ready to transfer')
    expect(wrapper.find('[data-testid="transfer-progress"]').exists()).toBe(false)
  })
})
