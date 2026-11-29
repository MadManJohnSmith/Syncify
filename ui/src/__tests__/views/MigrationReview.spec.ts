/**
 * MigrationReview.spec.ts
 * M04 (#169): la vista muestra los dudosos antes de empezar, acepta el match
 * sugerido o uno buscado a mano, y permite omitir el ítem. La cola solo trae
 * lo que el backend marca como dudoso; el resto no aparece.
 */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import MigrationView from '@/views/MigrationView.vue'
import { mockInvoke, resetMocks } from '../setup'

const stubs = { transition: true, teleport: true }

type Handler = (cmd: string, args?: Record<string, unknown>) => unknown
type Calls = Array<{ cmd: string; args?: Record<string, unknown> }>

const statuses = [
  { name: 'spotify', connected: true, account_email: 'user@example.com', library_count: 3, favorites_count: 3, playlists_count: 0, last_synced: null, credentials_invalid: false },
  { name: 'qobuz', connected: true, account_email: 'user@example.com', library_count: 0, favorites_count: 0, playlists_count: 0, last_synced: null, credentials_invalid: false },
]

const accounts = [
  { id: 11, service_id: 1, service_name: 'spotify', display_name: 'Source', is_active: true },
  { id: 20, service_id: 2, service_name: 'qobuz', display_name: 'Destination', is_active: true },
]

const reviewQueue = {
  items: [
    {
      source_external_id: 'sp-2',
      title: 'Doubtful Track',
      artist: 'Fixture Artist',
      album: 'Fixture Album',
      playlist_id: null,
      playlist_name: null,
      match_confidence: 0.4,
      match_method: 'metadata',
      suggested_destination_track_id: 'qb-suggest',
      decision_action: null,
      decision_destination_track_id: null,
    },
    {
      source_external_id: 'sp-3',
      title: 'Unmatched Track',
      artist: 'Fixture Artist',
      album: null,
      playlist_id: null,
      playlist_name: null,
      match_confidence: 0,
      match_method: 'none',
      suggested_destination_track_id: null,
      decision_action: null,
      decision_destination_track_id: null,
    },
  ],
  scanned: 3,
  total: 3,
  threshold: 0.8,
  next_offset: null,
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
    if (cmd === 'get_migration_capabilities') return [{ service: 'qobuz', collections: [{ collection: 'tracks', supported: true }] }]
    if (cmd === 'get_migration_history') return []
    if (cmd === 'get_migration_templates') return []
    if (cmd === 'preview_migration') return { total_tracks: 3, matched_tracks: 1, unmatched_tracks: 2, playlists: [] }
    return []
  })
}

async function clickNext(wrapper: VueWrapper): Promise<void> {
  const button = wrapper.findAll('button').find(b => b.text().includes('Next'))
  expect(button, 'button "Next" should exist').toBeTruthy()
  await button!.trigger('click')
  await flushPromises()
}

async function openServiceReview(wrapper: VueWrapper): Promise<void> {
  await wrapper.find('[data-testid="mode-service-to-service"]').trigger('click')
  await flushPromises()
  await wrapper.find('[data-service-id="spotify"]').trigger('click')
  await flushPromises()
  await clickNext(wrapper) // source -> destination
  await wrapper.find('[data-service-id="qobuz"]').trigger('click')
  await flushPromises()
  await clickNext(wrapper) // destination -> review (loads preview + queue)
  expect(wrapper.find('[data-testid="svc-review-step"]').exists()).toBe(true)
  await flushPromises()
}

async function mountView(): Promise<VueWrapper> {
  const wrapper = mount(MigrationView, { global: { stubs } })
  await flushPromises()
  return wrapper
}

describe('doubtful match review before starting (M04 #169)', () => {
  beforeEach(() => {
    resetMocks()
    vi.clearAllMocks()
  })

  it('shows only the doubtful items and accepts the suggested destination or skips one', async () => {
    const calls: Calls = []
    backend({
      review_migration_candidates: reviewQueue,
      decide_migration_review_item: (cmd: string, args?: Record<string, unknown>) => ({
        source_external_id: args?.sourceExternalId,
        action: args?.action,
        destination_track_id: args?.destinationTrackId ?? null,
      }),
    }, calls)
    const wrapper = await mountView()
    await openServiceReview(wrapper)

    const panel = wrapper.find('[data-testid="migration-review-panel"]')
    expect(panel.exists()).toBe(true)
    expect(wrapper.findAll('[data-testid="review-panel-item"]')).toHaveLength(2)
    expect(wrapper.text()).toContain('Doubtful Track')
    expect(wrapper.text()).not.toContain('Automatic Match')
    expect(wrapper.find('[data-testid="review-progress"]').text()).toContain('Scanned 3 of 3')

    const reviewCall = calls.find(call => call.cmd === 'review_migration_candidates')
    expect(reviewCall?.args).toMatchObject({
      sourceService: 'spotify', sourceAccountId: 11,
      destinationService: 'qobuz', destinationAccountId: 20,
      offset: 0, limit: 50,
    })

    // Aceptar el candidato sugerido fija el destino del ítem.
    const first = wrapper.findAll('[data-testid="review-panel-item"]')[0]
    expect(first.find('[data-testid="review-confidence"]').text()).toContain('40%')
    await first.find('[data-testid="review-use-suggestion"]').trigger('click')
    await flushPromises()
    const accepted = calls.filter(call => call.cmd === 'decide_migration_review_item').slice(-1)[0]
    expect(accepted?.args).toMatchObject({
      sourceExternalId: 'sp-2',
      action: 'match',
      destinationTrackId: 'qb-suggest',
      sourceService: 'spotify',
      destinationService: 'qobuz',
    })
    expect(wrapper.findAll('[data-testid="review-panel-item"]')[0].find('[data-testid="review-decision"]').text()).toBe('Accepted')

    // Omitir el otro ítem no inventa un destino.
    const second = wrapper.findAll('[data-testid="review-panel-item"]')[1]
    expect(second.find('[data-testid="review-confidence"]').text()).toBe('No match')
    await second.find('[data-testid="review-skip"]').trigger('click')
    await flushPromises()
    const skipped = calls.filter(call => call.cmd === 'decide_migration_review_item').slice(-1)[0]
    expect(skipped?.args).toMatchObject({ sourceExternalId: 'sp-3', action: 'skip', destinationTrackId: null })
    expect(wrapper.findAll('[data-testid="review-panel-item"]')[1].find('[data-testid="review-decision"]').text()).toBe('Skipped')
    wrapper.unmount()
  })

  it('matches an item manually from a destination search', async () => {
    const calls: Calls = []
    backend({
      review_migration_candidates: {
        ...reviewQueue,
        items: [reviewQueue.items[1]],
        scanned: 1,
        total: 3,
        next_offset: 1,
      },
      search_destination_track: [
        { track_id: 'qb-manual', title: 'Manual Result', artist: 'Other Artist', album: 'Other Album', duration_ms: 180000, quality: 'FLAC', confidence: 0.9 },
      ],
      decide_migration_review_item: (cmd: string, args?: Record<string, unknown>) => ({
        source_external_id: args?.sourceExternalId,
        action: args?.action,
        destination_track_id: args?.destinationTrackId ?? null,
      }),
    }, calls)
    const wrapper = await mountView()
    await openServiceReview(wrapper)

    const item = wrapper.find('[data-testid="review-panel-item"]')
    expect(item.exists()).toBe(true)
    await item.find('[data-testid="review-search-toggle"]').trigger('click')
    await flushPromises()
    const input = item.find('[data-testid="review-search-input"]')
    expect((input.element as HTMLInputElement).value).toContain('Unmatched Track')
    await input.setValue('unmatched query')
    await item.find('[data-testid="review-search-submit"]').trigger('click')
    await flushPromises()

    const searchCall = calls.find(call => call.cmd === 'search_destination_track')
    expect(searchCall?.args).toMatchObject({ service: 'qobuz', query: 'unmatched query', accountId: 20 })
    const results = wrapper.findAll('[data-testid="review-search-result"]')
    expect(results).toHaveLength(1)
    expect(results[0].text()).toContain('Manual Result')

    await results[0].trigger('click')
    await flushPromises()
    const decided = calls.filter(call => call.cmd === 'decide_migration_review_item').slice(-1)[0]
    expect(decided?.args).toMatchObject({
      sourceExternalId: 'sp-3',
      action: 'match',
      destinationTrackId: 'qb-manual',
    })
    expect(wrapper.find('[data-testid="review-decision"]').text()).toBe('Accepted')

    // La siguiente página se pide por offset, sin repetir la primera.
    await wrapper.find('[data-testid="review-scan-more"]').trigger('click')
    await flushPromises()
    const pageCalls = calls.filter(call => call.cmd === 'review_migration_candidates')
    expect(pageCalls[pageCalls.length - 1]?.args).toMatchObject({ offset: 1 })
    wrapper.unmount()
  })
})
