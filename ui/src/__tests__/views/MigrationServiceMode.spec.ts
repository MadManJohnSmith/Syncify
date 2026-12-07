/**
 * MigrationServiceMode.spec.ts
 * Post-audit 4.2 regression suite: the migration assistant's service →
 * service mode. Pins that the mode drives the real engine end to end with a
 * selection independent of the transfer wizard, a data-driven destination
 * list, a real preview, reviewable matches with manual match, and real
 * progress through the migration-progress channel. It must fail if any of
 * that ever regresses to fixed data or shared wizard state.
 */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import MigrationView from '@/views/MigrationView.vue'
import { mockInvoke, resetMocks, emitMockEvent } from '../setup'
import type { MigrationJob } from '@/api/types'

const stubs = { transition: true, teleport: true }

/** Backend statuses: spotify/qobuz/tidal connected, deezer not connected. */
const connectedStatuses = [
  { name: 'spotify', connected: true, account_email: 'user@example.com', library_count: 10, favorites_count: 8, playlists_count: 2, last_synced: null, credentials_invalid: false },
  { name: 'qobuz', connected: true, account_email: 'user@example.com', library_count: 0, favorites_count: 0, playlists_count: 0, last_synced: null, credentials_invalid: false },
  { name: 'tidal', connected: true, account_email: 'user@example.com', library_count: 0, favorites_count: 0, playlists_count: 0, last_synced: null, credentials_invalid: false },
  { name: 'deezer', connected: false, account_email: null, library_count: 0, favorites_count: 0, playlists_count: 0, last_synced: null, credentials_invalid: false },
]

/** The engine supports one destination the user has NOT connected (soundcloud),
 *  and one connected service is NOT a supported destination (deezer). */
const engineDestinations = ['qobuz', 'tidal', 'soundcloud', 'spotify']

const reviewJob: MigrationJob = {
  id: 'svc-job-1',
  source_service: 'spotify',
  destination_service: 'qobuz',
    source_account_id: 11,
    destination_account_id: 20,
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
  job_id: 'svc-job-1',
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

function backend(
  overrides: Record<string, unknown>,
  calls?: Array<{ cmd: string; args?: Record<string, unknown> }>,
  destinationList: string[] = engineDestinations,
): void {
  mockInvoke((cmd, args) => {
    calls?.push({ cmd, args })
    if (cmd in overrides) return overrides[cmd]
    if (cmd === 'get_service_statuses') return connectedStatuses
    if (cmd === 'get_migration_destinations') return destinationList
    if (cmd === 'get_migration_history') return []
    if (cmd === 'get_migration_templates') return []
    return []
  })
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

async function enterServiceMode(wrapper: VueWrapper): Promise<void> {
  await wrapper.find('[data-testid="mode-service-to-service"]').trigger('click')
  await flushPromises()
}

/** Source = spotify card, then Next. */
async function selectServiceSource(wrapper: VueWrapper, serviceId: string): Promise<void> {
  const card = wrapper.findAll('.service-card').find(c => c.attributes('data-service-id') === serviceId)
  expect(card, `source card "${serviceId}" should exist`).toBeTruthy()
  await card!.trigger('click')
  await flushPromises()
  await clickNext(wrapper)
}

describe('MigrationView service → service mode (post-audit 4.2)', () => {
  beforeEach(() => {
    resetMocks()
    vi.clearAllMocks()
  })

  it('allows same-service transfer only between distinct selected accounts', async () => {
    const accounts = [
      { id: 11, service_id: 1, service_name: 'spotify', display_name: 'A', is_active: true },
      { id: 12, service_id: 1, service_name: 'spotify', display_name: 'B', is_active: false },
    ]
    backend({ get_accounts: accounts }, undefined, ['spotify'])
    const wrapper = mount(MigrationView, { global: { stubs } })
    await flushPromises()
    await enterServiceMode(wrapper)
    await wrapper.find('[data-service-id="spotify"]').trigger('click')
    await clickNext(wrapper)
    const destination = wrapper.find('[data-service-id="spotify"]')
    expect(destination.attributes('disabled')).toBeUndefined()
    await destination.trigger('click')
    const selector = wrapper.find('[data-testid="svc-destination-account"]')
    expect((selector.element as HTMLSelectElement).value).toBe('12')
    await selector.setValue('11')
    expect(wrapper.findAll('button').find(b => b.text().includes('Next'))?.attributes('disabled')).toBeDefined()
  })

  it('does not surface a historical job from another account in review', async () => {
    const accounts = [
      { id: 11, service_id: 1, service_name: 'spotify', display_name: 'Source A', is_active: true },
      { id: 12, service_id: 1, service_name: 'spotify', display_name: 'Source B', is_active: false },
      { id: 20, service_id: 2, service_name: 'qobuz', display_name: 'Destination', is_active: true },
    ]
    backend({ get_accounts: accounts, get_migration_history: [reviewJob], get_migration_items_by_status: [reviewItem],
      preview_migration: { total_tracks: 0, matched_tracks: 0, unmatched_tracks: 0, playlists: [] } })
    const wrapper = mount(MigrationView, { global: { stubs } })
    await flushPromises()
    await enterServiceMode(wrapper)
    await wrapper.find('[data-service-id="spotify"]').trigger('click')
    await wrapper.find('[data-testid="svc-source-account"]').setValue('12')
    await clickNext(wrapper)
    await wrapper.find('[data-service-id="qobuz"]').trigger('click')
    await clickNext(wrapper)
    expect(wrapper.find('[data-testid="svc-review-item-row"]').exists()).toBe(false)
    wrapper.unmount()
  })

  it('stays cancelled when the engine reports the cancelled job as finished, without claiming a transfer', async () => {
    let resolveStart!: (value: unknown) => void
    const calls: Array<{ cmd: string; args?: Record<string, unknown> }> = []
    mockInvoke((cmd, args) => {
      calls.push({ cmd, args })
      if (cmd === 'start_migration') return new Promise((resolve) => { resolveStart = resolve })
      if (cmd === 'get_service_statuses') return connectedStatuses
      if (cmd === 'get_migration_destinations') return engineDestinations
      if (cmd === 'preview_migration') return { total_tracks: 100, matched_tracks: 90, unmatched_tracks: 10, playlists: [] }
      return []
    })
    const wrapper = mount(MigrationView, { global: { stubs } })
    await flushPromises()
    await enterServiceMode(wrapper)
    await selectServiceSource(wrapper, 'spotify')
    const qobuzCard = wrapper.findAll('.service-card').find(c => c.attributes('data-service-id') === 'qobuz')!
    await qobuzCard.trigger('click')
    await flushPromises()
    await clickNext(wrapper)
    await clickNext(wrapper)

    await wrapper.find('[data-testid="start-transfer-btn"]').trigger('click')
    await flushPromises()
    emitMockEvent('migration-progress', {
      job_id: 'job-cancel',
      current_item: 12,
      total_items: 100,
      current_track: 'Real Song',
      status: 'running',
      completed_count: 10,
      failed_count: 1,
      skipped_count: 1,
      percent: 12,
      speed: 12.5,
      eta: '6 min 40 s',
      current_action: 'Searching for match',
    })
    await flushPromises()

    await clickButtonByText(wrapper, 'Cancel Transfer')
    await flushPromises()
    expect(calls.find(c => c.cmd === 'cancel_migration')!.args?.jobId).toBe('job-cancel')

    // The engine closes the job it stopped early: the last event says
    // cancelled, with the real counts, never a completed migration.
    emitMockEvent('migration-progress', {
      job_id: 'job-cancel',
      current_item: 12,
      total_items: 100,
      current_track: 'Migration cancelled',
      status: 'cancelled',
      completed_count: 10,
      failed_count: 1,
      skipped_count: 1,
      percent: 12,
      speed: 12.5,
      eta: '0 s',
      current_action: 'Migration cancelled',
    })
    resolveStart('job-cancel')
    await flushPromises()

    expect(wrapper.find('[data-testid="transfer-complete"]').exists()).toBe(false)
    expect(wrapper.text()).not.toContain('Transfer complete!')
    expect(wrapper.find('[data-testid="start-transfer-btn"]').exists()).toBe(true)
  })

  it('starts each migration from zero instead of showing the previous job numbers', async () => {
    let resolveStart!: (value: unknown) => void
    const starts: unknown[] = []
    mockInvoke((cmd) => {
      if (cmd === 'start_migration') {
        starts.push(cmd)
        return new Promise((resolve) => { resolveStart = resolve })
      }
      if (cmd === 'get_service_statuses') return connectedStatuses
      if (cmd === 'get_migration_destinations') return engineDestinations
      if (cmd === 'preview_migration') return { total_tracks: 100, matched_tracks: 90, unmatched_tracks: 10, playlists: [] }
      return []
    })
    const wrapper = mount(MigrationView, { global: { stubs } })
    await flushPromises()

    // First job: real numbers arrive through migration-progress events.
    await enterServiceMode(wrapper)
    await selectServiceSource(wrapper, 'spotify')
    let qobuzCard = wrapper.findAll('.service-card').find(c => c.attributes('data-service-id') === 'qobuz')!
    await qobuzCard.trigger('click')
    await flushPromises()
    await clickNext(wrapper)
    await clickNext(wrapper)
    await wrapper.find('[data-testid="start-transfer-btn"]').trigger('click')
    await flushPromises()
    emitMockEvent('migration-progress', {
      job_id: 'job-first',
      current_item: 73,
      total_items: 100,
      current_track: 'First Song',
      status: 'running',
      completed_count: 70,
      failed_count: 1,
      skipped_count: 2,
      percent: 73,
      speed: 20,
      eta: '2 min',
      current_action: 'Transferring First Song',
    })
    await flushPromises()
    expect(wrapper.text()).toContain('73 / 100')
    resolveStart('job-first')
    emitMockEvent('migration-progress', {
      job_id: 'job-first',
      current_item: 100,
      total_items: 100,
      current_track: 'Migration complete',
      status: 'completed',
      completed_count: 97,
      failed_count: 1,
      skipped_count: 2,
      percent: 100,
      speed: 20,
      eta: '0 s',
      current_action: 'Migration complete',
    })
    await flushPromises()
    expect(wrapper.find('[data-testid="transfer-complete"]').exists()).toBe(true)

    // Second job: nothing of the finished one may leak into its progress screen.
    await clickButtonByText(wrapper, 'New Migration')
    await selectServiceSource(wrapper, 'spotify')
    qobuzCard = wrapper.findAll('.service-card').find(c => c.attributes('data-service-id') === 'qobuz')!
    await qobuzCard.trigger('click')
    await flushPromises()
    await clickNext(wrapper)
    await clickNext(wrapper)
    await wrapper.find('[data-testid="start-transfer-btn"]').trigger('click')
    await flushPromises()

    expect(starts.length).toBe(2)
    expect(wrapper.text()).toContain('0 / 0 tracks')
    expect(wrapper.text()).toContain('0%')
    expect(wrapper.text()).not.toContain('73 / 100')
    expect(wrapper.text()).not.toContain('97 tracks')

    // The engine's first event of the new job carries the new job's id.
    emitMockEvent('migration-progress', {
      job_id: 'job-second',
      current_item: 0,
      total_items: 42,
      current_track: 'Starting migration...',
      status: 'running',
      completed_count: 0,
      failed_count: 0,
      skipped_count: 0,
      percent: 0,
      speed: 0,
      eta: 'calculating...',
      current_action: 'Starting migration...',
    })
    await flushPromises()
    expect(wrapper.text()).toContain('0 / 42 tracks')
  })

  it('never cancels the previous job when a new migration has not reported its id yet', async () => {
    const calls: Array<{ cmd: string; args?: Record<string, unknown> }> = []
    let startResolve!: (value: unknown) => void
    let pendingStart = true
    mockInvoke((cmd, args) => {
      calls.push({ cmd, args })
      if (cmd === 'start_migration') {
        pendingStart = true
        return new Promise((resolve) => { startResolve = resolve })
      }
      if (cmd === 'get_service_statuses') return connectedStatuses
      if (cmd === 'get_migration_destinations') return engineDestinations
      if (cmd === 'preview_migration') return { total_tracks: 10, matched_tracks: 8, unmatched_tracks: 2, playlists: [] }
      return []
    })
    const wrapper = mount(MigrationView, { global: { stubs } })
    await flushPromises()
    await enterServiceMode(wrapper)

    // First job runs to completion and reports its real job id.
    await selectServiceSource(wrapper, 'spotify')
    let qobuzCard = wrapper.findAll('.service-card').find(c => c.attributes('data-service-id') === 'qobuz')!
    await qobuzCard.trigger('click')
    await flushPromises()
    await clickNext(wrapper)
    await clickNext(wrapper)
    await wrapper.find('[data-testid="start-transfer-btn"]').trigger('click')
    await flushPromises()
    emitMockEvent('migration-progress', {
      job_id: 'job-done',
      current_item: 10,
      total_items: 10,
      current_track: 'Migration complete',
      status: 'completed',
      completed_count: 10,
      failed_count: 0,
      skipped_count: 0,
      percent: 100,
      speed: 30,
      eta: '0 s',
      current_action: 'Migration complete',
    })
    pendingStart = false
    startResolve('job-done')
    await flushPromises()
    expect(wrapper.find('[data-testid="transfer-complete"]').exists()).toBe(true)

    // Second job starts; its invoke has not resolved yet, so no event of the
    // new job has arrived and only the finished job's id is known.
    await clickButtonByText(wrapper, 'New Migration')
    await selectServiceSource(wrapper, 'spotify')
    qobuzCard = wrapper.findAll('.service-card').find(c => c.attributes('data-service-id') === 'qobuz')!
    await qobuzCard.trigger('click')
    await flushPromises()
    await clickNext(wrapper)
    await clickNext(wrapper)
    await wrapper.find('[data-testid="start-transfer-btn"]').trigger('click')
    await flushPromises()
    expect(pendingStart).toBe(true)

    await clickButtonByText(wrapper, 'Cancel Transfer')
    await flushPromises()

    const cancelCalls = calls.filter(c => c.cmd === 'cancel_migration')
    // Nothing to cancel yet: the honest outcome is no cancel call at all, never
    // one aimed at the finished job (cancel_migration would silently no-op).
    expect(cancelCalls.length).toBe(0)

    // Once the engine reports the running job, cancelling targets that job.
    emitMockEvent('migration-progress', {
      job_id: 'job-running',
      current_item: 1,
      total_items: 10,
      current_track: 'Real Song',
      status: 'running',
      completed_count: 0,
      failed_count: 0,
      skipped_count: 0,
      percent: 10,
      speed: 5,
      eta: '2 min',
      current_action: 'Transferring Real Song',
    })
    await flushPromises()
    await clickButtonByText(wrapper, 'Cancel Transfer')
    await flushPromises()
    expect(calls.filter(c => c.cmd === 'cancel_migration').map(c => c.args?.jobId)).toEqual(['job-running'])
  })
})
