/**
 * QA WP-13 / X-14: manual match, banner units and route, navigation during a
 * run, preflight gate, defaults, copy and history paging in Migrate.
 */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import MigrationView from '@/views/MigrationView.vue'
import { useToast } from '@/composables/useToast'
import { mockInvoke, resetMocks, emitMockEvent } from '../setup'

const confirmMock = vi.hoisted(() => vi.fn<(...args: unknown[]) => Promise<boolean>>())
vi.mock('@/composables/useToast', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/composables/useToast')>()
  return { ...actual, confirm: confirmMock }
})

const stubs = { transition: true, teleport: true }

const statuses = ['spotify', 'qobuz'].map(name => ({
  name, connected: true, account_email: 'user@example.com', library_count: 3,
  favorites_count: 3, playlists_count: 0, last_synced: null, credentials_invalid: false,
}))
const accounts = [
  { id: 11, service_id: 1, service_name: 'spotify', display_name: 'Source', is_active: true },
  { id: 20, service_id: 2, service_name: 'qobuz', display_name: 'Destination', is_active: true },
]

const job = (overrides: Record<string, unknown> = {}) => ({
  id: 'job-1', source_service: 'spotify', destination_service: 'qobuz', source_playlist_ids: null,
  collections: null, options: '{}', status: 'completed', total_items: 1, completed_items: 0,
  failed_items: 0, skipped_items: 1, started_at: null, completed_at: null, error_message: null,
  created_at: '2026-01-01 00:00:00', source_account_id: 11, destination_account_id: 20,
  ...overrides,
})

const skippedItem = {
  id: 7, job_id: 'job-1', kind: 'track', source_track_id: 'sp-1', source_track_title: 'Lost Song',
  source_track_artist: 'Someone', destination_track_id: null, status: 'skipped',
  match_confidence: 0, match_method: 'none', error_message: null,
}

const readyReport = { schema_version: 1, ready: true, schema_issues: [], source_issues: [], destinations: [] }

type Calls = Array<{ cmd: string; args?: Record<string, unknown> }>

function backend(overrides: Record<string, (args?: Record<string, unknown>) => unknown> = {}, calls: Calls = []) {
  mockInvoke((cmd, args) => {
    calls.push({ cmd, args })
    if (cmd in overrides) return overrides[cmd](args)
    if (cmd === 'get_service_statuses') return statuses
    if (cmd === 'get_accounts') return accounts
    if (cmd === 'get_migration_destinations') return ['qobuz']
    if (cmd === 'get_migration_capabilities') return [{ service: 'qobuz', collections: [{ collection: 'tracks', supported: true }] }]
    if (cmd === 'preflight_migration') return readyReport
    if (cmd === 'preview_migration') return { total_tracks: 3, matched_tracks: 2, unmatched_tracks: 1, playlists: [] }
    return []
  })
  return calls
}

async function mountView(): Promise<VueWrapper> {
  const wrapper = mount(MigrationView, { global: { stubs } })
  await flushPromises()
  return wrapper
}

const byTestId = (wrapper: VueWrapper, id: string) => wrapper.find(`[data-testid="${id}"]`)

async function click(wrapper: VueWrapper, text: string) {
  const button = wrapper.findAll('button').find(b => b.text().includes(text))
  expect(button, `button "${text}"`).toBeTruthy()
  await button!.trigger('click')
  await flushPromises()
}

async function openManualMatch(wrapper: VueWrapper) {
  await click(wrapper, 'Details')
  await click(wrapper, 'Skipped Tracks')
  await click(wrapper, 'Search Manually')
}

/** Wizard: source, content, destination, then the preview step. */
async function openPreviewStep(wrapper: VueWrapper) {
  await wrapper.find('[data-service-id="spotify"]').trigger('click')
  await click(wrapper, 'Next')
  await click(wrapper, 'Next')
  await wrapper.find('[data-service-id="qobuz"]').trigger('click')
  await click(wrapper, 'Next')
}

describe('Migrate WP-13', () => {
  beforeEach(() => {
    resetMocks()
    vi.clearAllMocks()
  })

  it('X-14: a failed manual search drops the old results and shows the reason', async () => {
    let fail = false
    backend({
      get_migration_history: () => [job()],
      get_migration_details: () => job(),
      get_migration_item_summary: () => ({
        total: 1, matched: 0, failed: 0, skipped: 1, manual_matched: 0, transferred_by_kind: {},
      }),
      get_migration_items_page: () => ({ items: [skippedItem], total: 1, has_more: false }),
      search_destination_track: () => {
        if (fail) throw new Error('Qobuz search failed: 401')
        return [{ track_id: 'qb-1', title: 'Old Result', artist: 'Someone', duration_ms: 1, confidence: 0.9 }]
      },
    })
    const wrapper = await mountView()
    await openManualMatch(wrapper)
    await byTestId(wrapper, 'manual-match-search-btn').trigger('click')
    await flushPromises()
    expect(wrapper.findAll('[data-testid="manual-match-result"]')).toHaveLength(1)

    fail = true
    await byTestId(wrapper, 'manual-match-search-btn').trigger('click')
    await flushPromises()

    expect(wrapper.findAll('[data-testid="manual-match-result"]')).toHaveLength(0)
    expect(byTestId(wrapper, 'manual-match-search-error').text()).toMatch(/Qobuz search failed: 401/)
    expect(byTestId(wrapper, 'manual-match-no-results').exists()).toBe(false)
  })

  it('M-21: a manual match says nothing was written and offers Retry now', async () => {
    const calls = backend({
      get_migration_history: () => [job()],
      get_migration_details: () => job(),
      get_migration_item_summary: () => ({
        total: 1, matched: 0, failed: 0, skipped: 1, manual_matched: 0, transferred_by_kind: {},
      }),
      get_migration_items_page: () => ({ items: [skippedItem], total: 1, has_more: false }),
      search_destination_track: () => [{ track_id: 'qb-1', title: 'Found', artist: 'Someone', duration_ms: 1, confidence: 0.9 }],
      manual_match_item: () => 'Item matched',
    })
    const wrapper = await mountView()
    await openManualMatch(wrapper)
    await byTestId(wrapper, 'manual-match-search-btn').trigger('click')
    await flushPromises()
    await byTestId(wrapper, 'manual-match-apply').trigger('click')
    await flushPromises()

    const toast = useToast().toasts.value.find(t => t.batchKey === 'migration:manual-match:7')
    expect(toast?.type).toBe('info')
    expect(toast?.actions).toHaveLength(1)
    // Saving a match writes nothing on the destination by itself.
    expect(calls.some(c => c.cmd === 'retry_failed_items' || c.cmd === 'start_migration')).toBe(false)
  })

  it('M-18: the banner takes the route from the job row and counts items per minute', async () => {
    let jobs: unknown[] = []
    backend({ get_migration_history: () => jobs })
    const wrapper = await mountView()

    jobs = [job({ id: 'job-9', status: 'running', source_service: 'tidal' })]
    emitMockEvent('migration-progress', {
      job_id: 'job-9', current_item: 4, total_items: 10, current_track: '', status: 'running',
      completed_count: 4, failed_count: 0, skipped_count: 0, percent: 40, speed: 12, eta: '30 s', current_action: '',
    })
    await flushPromises()

    const banner = byTestId(wrapper, 'in-flight-migration-banner').text()
    expect(banner).toMatch(/Tidal → Qobuz/)
    expect(banner).toMatch(/4 \/ 10 items/)
    expect(banner).toMatch(/12\.0 items\/min/)
  })

  it('formats service slugs such as apple_music as display names in recent dropdown, banner, and history table', async () => {
    backend({
      get_migration_history: () => [
        job({ id: 'job-am-run', status: 'running', source_service: 'spotify', destination_service: 'apple_music' }),
        job({ id: 'job-am-done', status: 'completed', source_service: 'apple_music', destination_service: 'qobuz' }),
      ],
    })
    const wrapper = await mountView()

    // In-flight banner formats apple_music as Apple Music
    const bannerText = byTestId(wrapper, 'in-flight-migration-banner').text()
    expect(bannerText).toMatch(/Spotify → Apple Music/)
    expect(bannerText).not.toMatch(/apple_music/)

    // Migration History table formats apple_music as Apple Music
    const historyText = wrapper.find('.migration-history').text()
    expect(historyText).toMatch(/Spotify → Apple Music/)
    expect(historyText).toMatch(/Apple Music → Qobuz/)
    expect(historyText).not.toMatch(/apple_music/)

    // Recent migrations dropdown formats apple_music as Apple Music
    await click(wrapper, 'Recent migrations')
    const pageTopText = wrapper.find('.page-top').text()
    expect(pageTopText).toMatch(/Spotify → Apple Music/)
    expect(pageTopText).toMatch(/Apple Music → Qobuz/)
    expect(pageTopText).not.toMatch(/apple_music/)
  })

  it('M-20: presets and navigation are locked while a job writes', async () => {
    backend({
      get_migration_history: () => [job({ status: 'running' })],
      get_migration_templates: () => [{
        id: 1, name: 'Preset', description: null, source_service: 'spotify',
        destination_service: 'qobuz', options: '{}', created_at: '', updated_at: '2026-01-01 00:00:00',
      }],
    })
    const wrapper = await mountView()

    expect(byTestId(wrapper, 'template-apply').attributes('disabled')).toBeDefined()
    expect(byTestId(wrapper, 'wizard-back').attributes('disabled')).toBeDefined()
  })

  it('M-20: a History retry locks navigation until it finishes', async () => {
    let finish: (count: number) => void = () => {}
    backend({
      get_migration_history: () => [job({ failed_items: 1 })],
      get_migration_templates: () => [{
        id: 1, name: 'Preset', description: null, source_service: 'spotify',
        destination_service: 'qobuz', options: '{}', created_at: '', updated_at: '2026-01-01 00:00:00',
      }],
      retry_failed_items: () => new Promise(resolve => { finish = resolve }),
    })
    const wrapper = await mountView()
    const locked = () => ['template-apply', 'mode-multi-source']
      .map(id => byTestId(wrapper, id).attributes('disabled') !== undefined)
    expect(locked()).toEqual([false, false])

    confirmMock.mockResolvedValueOnce(true)
    await click(wrapper, 'Retry failed')
    expect(locked()).toEqual([true, true])

    finish(1)
    await flushPromises()
    expect(locked()).toEqual([false, false])
  })

  it('M-28: Show more counts only the lists that are open', async () => {
    const skipped = Array.from({ length: 101 }, (_, n) => ({ ...skippedItem, id: n + 1 }))
    backend({
      get_migration_history: () => [job({ skipped_items: 101 })],
      get_migration_details: () => job({ skipped_items: 101 }),
      get_migration_item_summary: () => ({
        total: 101, matched: 0, failed: 0, skipped: 101, manual_matched: 0, transferred_by_kind: {},
      }),
      get_migration_items_page: (args) => {
        const limit = Number(args?.limit ?? 100)
        const offset = Number(args?.offset ?? 0)
        const slice = skipped.slice(offset, offset + limit)
        return { items: slice, total: skipped.length, has_more: offset + slice.length < skipped.length }
      },
    })
    const wrapper = await mountView()
    await click(wrapper, 'Details')
    expect(byTestId(wrapper, 'details-show-more').exists()).toBe(false)
    await click(wrapper, 'Skipped Tracks')
    expect(byTestId(wrapper, 'details-show-more').exists()).toBe(true)
  })

  it('M-24: Next waits for inline preflight and a blocked preflight can be re-checked', async () => {
    let answer: (report: unknown) => void = () => {}
    const calls = backend({ preflight_migration: () => new Promise(resolve => { answer = resolve }) })
    const wrapper = await mountView()
    await openPreviewStep(wrapper)
    const next = () => wrapper.findAll('button').find(b => b.text().includes('Next'))!

    expect(byTestId(wrapper, 'preview-preflight-checking').exists()).toBe(true)
    expect(next().attributes('disabled')).toBeDefined()

    answer({
      schema_version: 113,
      ready: false,
      schema_issues: [],
      source_issues: [{ check: 'credentials', message: 'token expired' }],
      destinations: [],
    })
    await flushPromises()
    expect(byTestId(wrapper, 'preview-preflight-blocked').exists()).toBe(true)
    expect(next().attributes('disabled')).toBeDefined()

    await byTestId(wrapper, 'preview-retry-preflight').trigger('click')
    await flushPromises()
    answer(readyReport)
    await flushPromises()
    expect(byTestId(wrapper, 'preview-preflight-ready').exists()).toBe(true)
    expect(next().attributes('disabled')).toBeUndefined()
    expect(calls.filter(c => c.cmd === 'preflight_migration')).toHaveLength(2)
    expect(calls.some(c => c.cmd === 'preview_migration_page')).toBe(false)
  })

  it('M-15: Cancel comparison cancels the dry run that is in flight', async () => {
    let reject: (reason: unknown) => void = () => {}
    const calls = backend({ preview_migration: () => new Promise((_resolve, r) => { reject = r }) })
    const wrapper = await mountView()
    await openPreviewStep(wrapper)

    await byTestId(wrapper, 'cancel-comparison').trigger('click')
    await flushPromises()
    const started = calls.find(c => c.cmd === 'preview_migration')!
    const cancel = calls.find(c => c.cmd === 'cancel_migration_preview')!
    expect(cancel.args?.previewId).toBe(started.args?.previewId)

    reject('Preview cancelled')
    await flushPromises()
    expect(byTestId(wrapper, 'preview-error').exists()).toBe(true)
    expect(byTestId(wrapper, 'retry-preview').exists()).toBe(true)
    expect(byTestId(wrapper, 'cancel-comparison').exists()).toBe(false)
  })

  it('M-27: unmatched tracks are skipped by default, as in multi-source', async () => {
    backend()
    const wrapper = await mountView()
    await openPreviewStep(wrapper)

    const toggle = byTestId(wrapper, 'skip-not-found-toggle')
    expect(toggle.find('.material-symbols-outlined').exists()).toBe(true)
  })

  it('M-26: the help no longer promises a scheduled migration', async () => {
    backend()
    const wrapper = await mountView()
    await click(wrapper, 'How migration works')

    expect(byTestId(wrapper, 'info-item-one-time-transfer').exists()).toBe(true)
    expect(byTestId(wrapper, 'info-item-scheduled-sync').exists()).toBe(false)
  })

  it('M-28: jobs beyond the first page can be loaded', async () => {
    const page = Array.from({ length: 50 }, (_, n) => job({ id: `job-${n}` }))
    const calls = backend({
      // 51 jobs on disk.
      get_migration_history: args => (args?.offset
        ? [job({ id: 'job-old' })]
        : [...page, job({ id: 'job-old' })].slice(0, args?.limit as number)),
    })
    const wrapper = await mountView()
    while (byTestId(wrapper, 'history-load-more').exists()) {
      await byTestId(wrapper, 'history-load-more').trigger('click')
    }

    await byTestId(wrapper, 'history-load-older').trigger('click')
    await flushPromises()

    expect(calls.some(c => c.cmd === 'get_migration_history' && c.args?.offset === 50)).toBe(true)
    expect(wrapper.findAll('[data-testid="migration-status"]')).toHaveLength(51)
    expect(byTestId(wrapper, 'history-load-older').exists()).toBe(false)

    // A refresh with every job already loaded must not offer the button again.
    emitMockEvent('migration-progress', {
      job_id: 'job-0', current_item: 1, total_items: 1, current_track: '', status: 'completed',
      completed_count: 1, failed_count: 0, skipped_count: 0, percent: 100, speed: 0, eta: '', current_action: '',
    })
    await flushPromises()
    expect(calls.some(c => c.cmd === 'get_migration_history' && c.args?.limit === 52)).toBe(true)
    expect(byTestId(wrapper, 'history-load-older').exists()).toBe(false)
  })

  it('M-22: a failed decision stays on its item and keeps the queue', async () => {
    backend({
      review_migration_candidates: () => ({
        items: ['First', 'Second'].map(title => ({
          source_external_id: title, title, artist: 'Someone', match_confidence: 0, match_method: 'none',
        })),
        scanned: 2, total: 2, threshold: 0.8, next_offset: null,
      }),
      decide_migration_review_item: () => { throw new Error('database is locked') },
    })
    const wrapper = await mountView()
    await openPreviewStep(wrapper)

    await wrapper.find('[data-testid="review-skip"]').trigger('click')
    await flushPromises()

    expect(wrapper.findAll('[data-testid="review-panel-item"]')).toHaveLength(2)
    expect(wrapper.findAll('[data-testid="review-item-error"]')).toHaveLength(1)
    expect(byTestId(wrapper, 'review-item-error').text()).toMatch(/database is locked/)
  })

  it('M-23: a selection without tracks does not claim the library is empty', async () => {
    backend({
      get_migration_capabilities: () => [{ service: 'qobuz', collections: [
        { collection: 'tracks', supported: true }, { collection: 'albums', supported: true },
      ] }],
      preview_migration: () => ({ total_tracks: 0, matched_tracks: 0, unmatched_tracks: 0, playlists: [] }),
    })
    const wrapper = await mountView()
    await wrapper.find('[data-service-id="spotify"]').trigger('click')
    await click(wrapper, 'Next') // -> destination & inline content
    await wrapper.find('[data-service-id="qobuz"]').trigger('click')
    await flushPromises()
    await wrapper.find('[data-content-id="favorites"]').trigger('click')
    await flushPromises()
    await click(wrapper, 'Next') // -> preview

    expect(byTestId(wrapper, 'no-tracks-selected').exists()).toBe(true)
    expect(byTestId(wrapper, 'no-tracks-found').exists()).toBe(false)
  })

  it('Details modal loads summary counts first, fetches skipped rows lazily on expand, and paginates in 100-row pages', async () => {
    const skipped = Array.from({ length: 120 }, (_, n) => ({
      ...skippedItem,
      id: n + 1,
      source_track_title: `Skipped ${n + 1}`,
    }))
    const calls = backend({
      get_migration_history: () => [job({ total_items: 500, completed_items: 380, skipped_items: 120 })],
      get_migration_details: () => job({ total_items: 500, completed_items: 380, skipped_items: 120 }),
      get_migration_item_summary: () => ({
        total: 500, matched: 380, failed: 0, skipped: 120, manual_matched: 0, transferred_by_kind: { track: 380 },
      }),
      get_migration_items_page: (args) => {
        const limit = Number(args?.limit ?? 100)
        const offset = Number(args?.offset ?? 0)
        const slice = skipped.slice(offset, offset + limit)
        return { items: slice, total: skipped.length, has_more: offset + slice.length < skipped.length }
      },
    })
    const wrapper = await mountView()
    await click(wrapper, 'Details')

    // Opening details fetches summary only; no unbounded item query and no skipped page yet
    expect(calls.some(c => c.cmd === 'get_migration_items_by_status')).toBe(false)
    expect(calls.filter(c => c.cmd === 'get_migration_item_summary')).toHaveLength(1)
    expect(calls.filter(c => c.cmd === 'get_migration_items_page')).toHaveLength(0)

    // Expanding Skipped Tracks lazily loads page 1 (100 rows)
    await click(wrapper, 'Skipped Tracks (120)')
    const pageCalls1 = calls.filter(c => c.cmd === 'get_migration_items_page')
    expect(pageCalls1).toHaveLength(1)
    expect(pageCalls1[0].args).toMatchObject({ jobId: 'job-1', filter: 'skipped', limit: 100, offset: 0 })
    expect(byTestId(wrapper, 'details-show-more').text()).toMatch(/Show more \(20 remaining\)/)

    // Clicking Show more loads page 2 (remaining 20 rows)
    await byTestId(wrapper, 'details-show-more').trigger('click')
    await flushPromises()
    const pageCalls2 = calls.filter(c => c.cmd === 'get_migration_items_page')
    expect(pageCalls2).toHaveLength(2)
    expect(pageCalls2[1].args).toMatchObject({ jobId: 'job-1', filter: 'skipped', limit: 100, offset: 100 })
    expect(byTestId(wrapper, 'details-show-more').exists()).toBe(false)
  })

  it('Repeat route links to the last run details modal instead of rendering historical rows inline in Step 3', async () => {
    const allItems = Array.from({ length: 30 }, (_, n) => ({
      ...skippedItem,
      id: n + 1,
      source_track_title: `Track ${n + 1}`,
      status: n < 2 ? 'failed' : n < 5 ? 'skipped' : 'transferred',
      destination_track_id: n >= 5 ? `qb-${n + 1}` : null,
      match_method: n >= 5 ? 'isrc' : 'none',
    }))
    let matchedManually = false
    const calls = backend({
      get_migration_history: () => [job({ total_items: 30, completed_items: 25, failed_items: 2, skipped_items: 3 })],
      get_migration_details: () => job({ total_items: 30, completed_items: 25, failed_items: 2, skipped_items: 3 }),
      get_migration_item_summary: () => ({
        total: 30,
        matched: matchedManually ? 26 : 25,
        failed: 2,
        skipped: matchedManually ? 2 : 3,
        manual_matched: matchedManually ? 1 : 0,
        transferred_by_kind: { track: 25 },
      }),
      get_migration_items_page: (args) => {
        const filter = String(args?.filter ?? 'all')
        const limit = Number(args?.limit ?? 100)
        const offset = Number(args?.offset ?? 0)
        const current = allItems.map(item =>
          matchedManually && item.id === 3
            ? { ...item, status: 'matched', match_method: 'manual', destination_track_id: 'qb-manual' }
            : item
        )
        const filtered = filter === 'matched'
          ? current.filter(i => !!i.destination_track_id || i.status === 'transferred' || i.status === 'matched')
          : filter === 'failed'
            ? current.filter(i => i.status === 'failed')
            : filter === 'skipped'
              ? current.filter(i => i.status === 'skipped')
              : current
        const slice = filtered.slice(offset, offset + limit)
        return { items: slice, total: filtered.length, has_more: offset + slice.length < filtered.length }
      },
      search_destination_track: () => [{ track_id: 'qb-manual', title: 'Manual Hit', artist: 'Someone', duration_ms: 1, confidence: 0.95 }],
      manual_match_item: () => {
        matchedManually = true
        return 'Item matched'
      },
    })

    const wrapper = await mountView()
    await openPreviewStep(wrapper)

    // Step 3 never embeds historical review rows inline
    expect(wrapper.findAll('[data-testid="review-item-row"]')).toHaveLength(0)
    expect(calls.some(c => c.cmd === 'get_migration_items_page')).toBe(false)
    expect(calls.some(c => c.cmd === 'get_migration_items_by_status')).toBe(false)

    // Clicking "View last run" opens the existing history details modal
    await byTestId(wrapper, 'view-last-run-link').trigger('click')
    await flushPromises()
    expect(calls.filter(c => c.cmd === 'get_migration_item_summary')).toHaveLength(1)

    await click(wrapper, 'Skipped Tracks (3)')
    expect(calls.some(c => c.cmd === 'get_migration_items_page' && c.args?.filter === 'skipped')).toBe(true)

    await click(wrapper, 'Search Manually')
    await byTestId(wrapper, 'manual-match-search-btn').trigger('click')
    await flushPromises()
    await byTestId(wrapper, 'manual-match-apply').trigger('click')
    await flushPromises()

    expect(calls.some(c => c.cmd === 'get_migration_items_by_status')).toBe(false)
    expect(wrapper.text()).toMatch(/Skipped Tracks \(2\)/)
  })
})
