/**
 * MigrationReview.spec.ts
 * M04 (#169): la vista muestra los dudosos antes de empezar, acepta el match
 * sugerido o uno buscado a mano, y permite omitir el ítem. La cola solo trae
 * lo que el backend marca como dudoso; el resto no aparece.
 */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import MigrationView from '@/views/MigrationView.vue'
import { useToast } from '@/composables/useToast'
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

  it('surfaces persistent retryable toast and inline banner when schema audit or review items fail', async () => {
    const errorSpy = vi.spyOn(console, 'error').mockImplementation(() => {})
    const { clearAllHistory, toasts, dismiss } = useToast()
    clearAllHistory()
    toasts.value.forEach(t => dismiss(t.id))

    let auditAttempts = 0
    let itemAttempts = 0
    backend({
      run_migration_audit: () => {
        auditAttempts++
        if (auditAttempts === 1) throw new Error('Audit table unreadable')
        return { schema_ok: true, schema_version: 12, missing_tables: [], legacy_services_detected: [] }
      },
      get_migration_history: [{
        id: 'job-prev-1',
        source_service: 'spotify',
        destination_service: 'qobuz',
        source_account_id: 11,
        destination_account_id: 20,
        status: 'completed',
        total_items: 1,
        completed_items: 1,
        failed_items: 0,
        skipped_items: 0,
        created_at: '2026-12-20 10:00:00',
      }],
      review_migration_candidates: reviewQueue,
      get_migration_item_summary: () => ({
        total: 1,
        matched: 1,
        failed: 0,
        skipped: 0,
        manual_matched: 0,
        transferred_by_kind: { track: 1 },
      }),
      get_migration_items_page: () => {
        itemAttempts++
        if (itemAttempts === 1) throw new Error('Failed reading items')
        return {
          items: [{
            id: 1,
            job_id: 'job-prev-1',
            source_track_title: 'Recovered Track',
            source_track_artist: 'Recovered Artist',
            destination_track_id: 'qb-1',
            match_confidence: 0.98,
            match_method: 'isrc',
            status: 'transferred',
            kind: 'track',
          }],
          total: 1,
          has_more: false,
        }
      },
    })

    const wrapper = await mountView()

    // 1) Schema audit failure shows inline error + persistent retryable toast
    await wrapper.find('[data-testid="schema-audit-btn"]').trigger('click')
    await flushPromises()
    expect(auditAttempts).toBe(1)
    expect(wrapper.find('[data-testid="schema-audit-error"]').exists()).toBe(true)
    expect(toasts.value[0].type).toBe('error')
    expect(toasts.value[0].autoDismiss).toBe(false)
    expect(toasts.value[0].actions?.[0]?.kind).toBe('retry')

    // Retry from inline error button recovers
    await wrapper.find('[data-testid="retry-schema-audit"]').trigger('click')
    await flushPromises()
    expect(auditAttempts).toBe(2)
    expect(wrapper.find('[data-testid="schema-audit-error"]').exists()).toBe(false)

    // 2) Review items read failure shows inline error instead of empty state
    await openServiceReview(wrapper)
    expect(itemAttempts).toBe(1)
    expect(wrapper.find('[data-testid="svc-review-items-error"]').exists()).toBe(true)
    expect(wrapper.findAll('[data-testid="svc-review-item-row"]')).toHaveLength(0)

    // Retry from inline banner loads review items and clears error
    await wrapper.find('[data-testid="retry-svc-review-items"]').trigger('click')
    await flushPromises()
    expect(itemAttempts).toBe(2)
    expect(wrapper.find('[data-testid="svc-review-items-error"]').exists()).toBe(false)
    expect(wrapper.findAll('[data-testid="svc-review-item-row"]')).toHaveLength(1)

    // Switching assistant mode resets review state without leaving stale errors
    await wrapper.find('[data-testid="mode-transfer"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-testid="review-items-error"]').exists()).toBe(false)

    errorSpy.mockRestore()
    wrapper.unmount()
  })
})
