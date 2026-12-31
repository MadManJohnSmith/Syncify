/**
 * MigrationMultiSourcePanel (Stitch 07). Contrato:
 *  - el destino nunca es también origen y el manifiesto cuenta cada servicio una vez;
 *  - no se lanza nada sin preflight, dry run de CADA origen y confirmación explícita;
 *  - al lanzar, un trabajo por origen, en serie, con su par de cuentas y colecciones;
 *  - un preflight bloqueado impide el dry run y muestra su motivo.
 */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { routerKey } from 'vue-router'
import MigrationMultiSourcePanel from '@/components/MigrationMultiSourcePanel.vue'
import { useMigration } from '@/composables/useMigration'
import { mockInvoke, resetMocks } from '../setup'
import type { Account, MigrationDestinationCapability, ServiceStatus } from '@/api/types'

const account = (id: number, service: string, email: string, overrides: Partial<Account> = {}): Account => ({
  id,
  service_id: id,
  service_name: service,
  display_name: null,
  email,
  is_active: true,
  state: 'enabled',
  last_synced: null,
  created_at: null,
  credentials_invalid: false,
  invalid_reason: null,
  last_auth_error: null,
  ...overrides,
})

const ACCOUNTS = [
  account(1, 'spotify', 'one@spotify.example'),
  account(2, 'spotify', 'two@spotify.example'),
  account(3, 'qobuz', 'dest@qobuz.example'),
]

const status = (name: string, library: number, playlists: number, favorites: number): ServiceStatus => ({
  name,
  connected: true,
  account_email: null,
  library_count: library,
  favorites_count: favorites,
  playlists_count: playlists,
  last_synced: null,
  credentials_invalid: false,
  invalid_reason: null,
  last_auth_error: null,
})
const STATUSES = [status('spotify', 100, 4, 30), status('qobuz', 7, 1, 2)]

interface Call { cmd: string; args: Record<string, unknown> }

function readyReport(): Record<string, unknown> {
  return {
    schema_version: 1,
    ready: true,
    schema_issues: [],
    source_issues: [],
    destinations: [{ destination_service: 'qobuz', destination_account_id: 3, ready: true, issues: [] }],
  }
}

function install(calls: Call[], preflight: () => Record<string, unknown> = readyReport) {
  mockInvoke((cmd, args) => {
    calls.push({ cmd, args: (args ?? {}) as Record<string, unknown> })
    if (cmd === 'preflight_migration') return preflight()
    if (cmd === 'preview_migration') return { total_tracks: 10, matched_tracks: 8, unmatched_tracks: 2, playlists: [] }
    if (cmd === 'start_migration') return `job-${calls.filter(c => c.cmd === 'start_migration').length}`
    return []
  })
}

function mountPanel(options?: {
  accounts?: Account[]
  statuses?: ServiceStatus[]
  supportedDestinations?: string[]
  capabilities?: MigrationDestinationCapability[]
  routerPush?: ReturnType<typeof vi.fn>
}) {
  const migration = useMigration()
  migration.capabilities.value = options?.capabilities ?? [
    {
      service: 'qobuz',
      collections: [
        { collection: 'tracks', supported: true },
        { collection: 'playlists', supported: true },
        { collection: 'albums', supported: false },
        { collection: 'artists', supported: false },
      ],
    },
  ]
  const wrapper = mount(MigrationMultiSourcePanel, {
    props: {
      accounts: options?.accounts ?? ACCOUNTS,
      statuses: options?.statuses ?? STATUSES,
      migration,
      supportedDestinations: options?.supportedDestinations ?? ['qobuz'],
    },
    global: options?.routerPush
      ? { provide: { [routerKey as symbol]: { push: options.routerPush } } }
      : undefined,
  })
  return { wrapper, migration }
}

const set = async (w: ReturnType<typeof mountPanel>['wrapper'], testid: string, checked = true) => {
  await w.find(`[data-testid="${testid}"]`).setValue(checked)
  await flushPromises()
}

describe('MigrationMultiSourcePanel (Stitch 07)', () => {
  beforeEach(() => {
    resetMocks()
    vi.clearAllMocks()
    document.body.innerHTML = ''
  })

  it('el destino no es origen y el manifiesto cuenta cada servicio una sola vez', async () => {
    install([])
    const { wrapper } = mountPanel()
    await set(wrapper, 'multi-destination-3')
    await set(wrapper, 'multi-source-1')
    await set(wrapper, 'multi-source-2')

    expect(wrapper.find('[data-testid="multi-source-3"]').attributes('disabled')).toBeDefined()
    // Dos cuentas de Spotify, un solo servicio: 100 pistas, no 200.
    expect(wrapper.find('[data-testid="multi-manifest-tracks"]').text()).toBe('100')
    expect(wrapper.find('[data-testid="multi-manifest-playlists"]').text()).toBe('4')
    expect(wrapper.find('[data-testid="multi-manifest-favorites"]').text()).toBe('30')
  })

  it('no lanza sin dry run de cada origen y confirmación; luego un trabajo por origen en serie', async () => {
    const calls: Call[] = []
    install(calls)
    const { wrapper } = mountPanel()
    await set(wrapper, 'multi-destination-3')
    await set(wrapper, 'multi-source-1')
    await set(wrapper, 'multi-source-2')

    const run = () => wrapper.find('[data-testid="multi-run"]')
    expect(run().attributes('disabled')).toBeDefined()
    expect(wrapper.find('[data-testid="multi-preflight-ok"]').exists()).toBe(true)

    await wrapper.find('[data-testid="multi-dry-run"]').trigger('click')
    await flushPromises()
    expect(calls.filter(c => c.cmd === 'preview_migration')).toHaveLength(2)
    // Con el dry run hecho, falta todavía la confirmación explícita.
    expect(run().attributes('disabled')).toBeDefined()
    expect(wrapper.find('[data-testid="multi-dry-1"]').text()).toMatch(/8 matched/)

    await set(wrapper, 'multi-confirm')
    expect(run().attributes('disabled')).toBeUndefined()
    await run().trigger('click')
    await flushPromises()

    const starts = calls.filter(c => c.cmd === 'start_migration').map(c => c.args)
    expect(starts).toHaveLength(2)
    expect(starts.map(a => a.sourceAccountId)).toEqual([1, 2])
    expect(starts.every(a => a.destinationAccountId === 3 && a.destinationService === 'qobuz')).toBe(true)
    // Solo las colecciones que el destino declara (favorites→tracks y playlists).
    expect(starts[0].collections).toEqual(['tracks', 'playlists'])
    expect(wrapper.emitted('completed')?.[0][0]).toEqual(['job-1', 'job-2'])
  })

  it('M-13: Playlists sin Favorites también lleva las pistas y un fallo dice el motivo', async () => {
    const calls: Call[] = []
    mockInvoke((cmd, args) => {
      calls.push({ cmd, args: (args ?? {}) as Record<string, unknown> })
      if (cmd === 'preflight_migration') return readyReport()
      if (cmd === 'preview_migration') return { total_tracks: 10, matched_tracks: 8, unmatched_tracks: 2, playlists: [] }
      if (cmd === 'start_migration') throw new Error('Destination qobuz account 3 is unavailable')
      return []
    })
    const { wrapper } = mountPanel()
    await set(wrapper, 'multi-destination-3')
    await set(wrapper, 'multi-source-1')
    await wrapper.find('[data-testid="multi-content-1-favorites"]').trigger('change')
    await flushPromises()
    expect((wrapper.find('[data-testid="multi-content-1-favorites"]').element as HTMLInputElement).checked).toBe(false)
    await wrapper.find('[data-testid="multi-dry-run"]').trigger('click')
    await flushPromises()
    await set(wrapper, 'multi-confirm')
    await wrapper.find('[data-testid="multi-run"]').trigger('click')
    await flushPromises()

    const start = calls.find(c => c.cmd === 'start_migration')!.args
    expect(start.collections).toEqual(['tracks', 'playlists'])
    expect(wrapper.text()).toMatch(/Destination qobuz account 3 is unavailable/)
  })

  it('M-14: un origen en que todo falló se marca Failed y no Done', async () => {
    install([])
    const { wrapper, migration } = mountPanel()
    migration.start = (async () => {
      migration.progress.status = 'completed'
      migration.progress.completed_count = 0
      migration.progress.failed_count = 3
      return 'job-all-failed'
    }) as typeof migration.start
    await set(wrapper, 'multi-destination-3')
    await set(wrapper, 'multi-source-1')
    await wrapper.find('[data-testid="multi-dry-run"]').trigger('click')
    await flushPromises()
    await set(wrapper, 'multi-confirm')
    await wrapper.find('[data-testid="multi-run"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-testid="multi-run-1"]').text()).toBe('Failed')
    expect(wrapper.find('[data-testid="multi-run-error"]').exists()).toBe(true)
  })

  it('M-15: Cancel dry run cancela el origen en curso y no arranca los siguientes', async () => {
    const calls: Call[] = []
    let reject: (reason: unknown) => void = () => {}
    mockInvoke((cmd, args) => {
      calls.push({ cmd, args: (args ?? {}) as Record<string, unknown> })
      if (cmd === 'preflight_migration') return readyReport()
      if (cmd === 'preview_migration') return new Promise((_resolve, r) => { reject = r })
      return []
    })
    const { wrapper } = mountPanel()
    await set(wrapper, 'multi-destination-3')
    await set(wrapper, 'multi-source-1')
    await set(wrapper, 'multi-source-2')
    await wrapper.find('[data-testid="multi-dry-run"]').trigger('click')
    await flushPromises()

    await wrapper.find('[data-testid="multi-dry-cancel"]').trigger('click')
    await flushPromises()
    reject('Preview cancelled')
    await flushPromises()

    const previews = calls.filter(c => c.cmd === 'preview_migration')
    expect(previews).toHaveLength(1)
    expect(calls.find(c => c.cmd === 'cancel_migration_preview')?.args.previewId).toBe(previews[0].args.previewId)
    expect(wrapper.find('[data-testid="multi-dry-cancel"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="multi-dry-run"]').attributes('disabled')).toBeUndefined()
    expect(wrapper.find('[data-testid="multi-confirm"]').attributes('disabled')).toBeDefined()
  })

  it('cambiar la selección invalida los dry runs y la confirmación', async () => {
    install([])
    const { wrapper } = mountPanel()
    await set(wrapper, 'multi-destination-3')
    await set(wrapper, 'multi-source-1')
    await wrapper.find('[data-testid="multi-dry-run"]').trigger('click')
    await flushPromises()
    await set(wrapper, 'multi-confirm')
    expect(wrapper.find('[data-testid="multi-run"]').attributes('disabled')).toBeUndefined()

    await set(wrapper, 'multi-source-2')
    expect(wrapper.find('[data-testid="multi-run"]').attributes('disabled')).toBeDefined()
    expect((wrapper.find('[data-testid="multi-confirm"]').element as HTMLInputElement).checked).toBe(false)
  })

  it('un preflight bloqueado muestra su motivo y no deja hacer el dry run', async () => {
    const calls: Call[] = []
    install(calls, () => ({
      ...readyReport(),
      ready: false,
      destinations: [{ destination_service: 'qobuz', destination_account_id: 3, ready: false, issues: [{ check: 'credentials', message: 'token expired' }] }],
    }))
    const { wrapper } = mountPanel()
    await set(wrapper, 'multi-destination-3')
    await set(wrapper, 'multi-source-1')

    expect(wrapper.find('[data-testid="multi-preflight-block"]').text()).toMatch(/token expired/)
    expect(wrapper.find('[data-testid="multi-dry-run"]').attributes('disabled')).toBeDefined()
    expect(calls.some(c => c.cmd === 'start_migration')).toBe(false)
  })

  it('muestra estado de carga de preflight y bloquea Dry run all sources hasta que pase', async () => {
    let resolvePreflight: (value: Record<string, unknown>) => void = () => {}
    mockInvoke((cmd) => {
      if (cmd === 'preflight_migration') {
        return new Promise((resolve) => { resolvePreflight = resolve })
      }
      return []
    })
    const { wrapper } = mountPanel()
    await set(wrapper, 'multi-destination-3')
    await set(wrapper, 'multi-source-1')

    expect(wrapper.find('[data-testid="multi-preflight-loading"]').exists()).toBe(true)
    expect(wrapper.find('[data-testid="multi-dry-run"]').attributes('disabled')).toBeDefined()

    resolvePreflight(readyReport())
    await flushPromises()

    expect(wrapper.find('[data-testid="multi-preflight-loading"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="multi-preflight-ok"]').exists()).toBe(true)
    expect(wrapper.find('[data-testid="multi-dry-run"]').attributes('disabled')).toBeUndefined()
  })

  it('muestra MigrationPreviewIndicator en vivo durante el dry run y cancela desde su botón', async () => {
    const calls: Call[] = []
    let rejectPreview: (reason: unknown) => void = () => {}
    mockInvoke((cmd, args) => {
      calls.push({ cmd, args: (args ?? {}) as Record<string, unknown> })
      if (cmd === 'preflight_migration') return readyReport()
      if (cmd === 'preview_migration') return new Promise((_resolve, reject) => { rejectPreview = reject })
      return []
    })
    const { wrapper, migration } = mountPanel()
    await set(wrapper, 'multi-destination-3')
    await set(wrapper, 'multi-source-1')
    await set(wrapper, 'multi-source-2')

    await wrapper.find('[data-testid="multi-dry-run"]').trigger('click')
    await flushPromises()

    migration.previewProgress.value = {
      compared: 45,
      total: 100,
      percent: 45,
      eta_seconds: 30,
    }
    await flushPromises()

    expect(wrapper.find('[data-testid="multi-dry-progress"]').exists()).toBe(true)
    expect(wrapper.find('[data-testid="multi-dry-active"]').text()).toMatch(/Dry run 1 of 2:.*one@spotify\.example/)
    expect(wrapper.find('[data-testid="preview-loading"]').exists()).toBe(true)
    expect(wrapper.find('[data-testid="preview-progress-text"]').text()).toMatch(/45 \/ 100/)
    expect(wrapper.find('[data-testid="preview-progress-eta"]').text()).toMatch(/30 s left/)

    await wrapper.find('[data-testid="cancel-comparison"]').trigger('click')
    await flushPromises()
    rejectPreview('Preview cancelled')
    await flushPromises()

    expect(calls.filter(c => c.cmd === 'preview_migration')).toHaveLength(1)
    expect(wrapper.find('[data-testid="multi-dry-progress"]').exists()).toBe(false)
  })

  it('abre MigrationReviewPanel para un solo par a la vez y aplica @decided a sus conteos', async () => {
    const calls: Call[] = []
    mockInvoke((cmd, args) => {
      calls.push({ cmd, args: (args ?? {}) as Record<string, unknown> })
      if (cmd === 'preflight_migration') return readyReport()
      if (cmd === 'preview_migration') return { total_tracks: 10, matched_tracks: 8, unmatched_tracks: 2, playlists: [] }
      if (cmd === 'review_migration_candidates') {
        return {
          total: 10,
          scanned: 10,
          next_offset: null,
          items: [
            {
              source_external_id: `trk-${(args as Record<string, unknown>).sourceAccountId}`,
              title: 'Midnight City',
              artist: 'M83',
              album: 'Hurry Up',
              playlist_name: null,
              match_confidence: 0.78,
              suggested_destination_track_id: 'dest-99',
              decision_action: null,
              decision_destination_track_id: null,
            },
          ],
        }
      }
      if (cmd === 'decide_migration_review_item') return null
      return []
    })
    const { wrapper } = mountPanel()
    await set(wrapper, 'multi-destination-3')
    await set(wrapper, 'multi-source-1')
    await set(wrapper, 'multi-source-2')
    await wrapper.find('[data-testid="multi-dry-run"]').trigger('click')
    await flushPromises()

    await wrapper.find('[data-testid="multi-review-1"]').trigger('click')
    await flushPromises()
    expect(wrapper.findAll('[data-testid="migration-review-panel"]')).toHaveLength(1)
    const reviewCall1 = calls.find(c => c.cmd === 'review_migration_candidates')!.args
    expect(reviewCall1.sourceAccountId).toBe(1)
    expect(reviewCall1.destinationAccountId).toBe(3)

    // Aceptar sugerencia actualiza el conteo del primer origen (8 -> 9 matched, 2 -> 1 unmatched).
    await wrapper.find('[data-testid="review-use-suggestion"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-testid="multi-dry-1"]').text()).toMatch(/9 matched · 1 unmatched of 10/)

    // Abrir el segundo origen reemplaza el panel abierto (solo uno a la vez).
    await wrapper.find('[data-testid="multi-review-2"]').trigger('click')
    await flushPromises()
    expect(wrapper.findAll('[data-testid="migration-review-panel"]')).toHaveLength(1)
    const reviewCalls = calls.filter(c => c.cmd === 'review_migration_candidates')
    expect(reviewCalls[reviewCalls.length - 1].args.sourceAccountId).toBe(2)

    // Cambiar colección cierra el panel y limpia los dry runs.
    await wrapper.find('[data-testid="multi-content-1-favorites"]').trigger('change')
    await flushPromises()
    expect(wrapper.find('[data-testid="migration-review-panel"]').exists()).toBe(false)
  })

  it('muestra aviso y resumen de finalización con View failed items y limpia al editar selección', async () => {
    install([])
    const { wrapper, migration } = mountPanel()
    let callIndex = 0
    migration.start = (async () => {
      callIndex++
      if (callIndex === 1) {
        migration.progress.status = 'completed'
        migration.progress.total_items = 15
        migration.progress.completed_count = 10
        migration.progress.preexisting_count = 2
        migration.progress.skipped_count = 1
        migration.progress.failed_count = 2
        return 'job-partial-1'
      }
      migration.progress.status = 'completed'
      migration.progress.total_items = 8
      migration.progress.completed_count = 7
      migration.progress.preexisting_count = 1
      migration.progress.skipped_count = 0
      migration.progress.failed_count = 0
      return 'job-clean-2'
    }) as typeof migration.start

    await set(wrapper, 'multi-destination-3')
    await set(wrapper, 'multi-source-1')
    await set(wrapper, 'multi-source-2')
    await wrapper.find('[data-testid="multi-dry-run"]').trigger('click')
    await flushPromises()
    await set(wrapper, 'multi-confirm')
    await wrapper.find('[data-testid="multi-run"]').trigger('click')
    await flushPromises()

    expect(wrapper.find('[data-testid="multi-run-1"]').text()).toBe('Done with failures')
    expect(wrapper.find('[data-testid="multi-run-warning"]').exists()).toBe(true)
    expect(wrapper.find('[data-testid="multi-completion-summary"]').exists()).toBe(true)
    expect(wrapper.find('[data-testid="multi-summary-status"]').text()).toBe('Done with failures')
    expect(wrapper.find('[data-testid="multi-summary-row-1"]').text()).toMatch(/10 added · 2 already there · 1 skipped · 2 failed/)
    expect(wrapper.find('[data-testid="multi-summary-row-2"]').text()).toMatch(/7 added · 1 already there · 0 skipped · 0 failed/)

    await wrapper.find('[data-testid="multi-view-failed-1"]').trigger('click')
    await wrapper.find('[data-testid="multi-view-details-2"]').trigger('click')

    const emitted = wrapper.emitted('view-details')
    expect(emitted).toHaveLength(2)
    expect(emitted?.[0][0]).toEqual({
      jobId: 'job-partial-1',
      source: 'spotify',
      sourceAccountId: 1,
      dest: 'qobuz',
      destinationAccountId: 3,
      totalCount: 15,
      successCount: 10,
      failedCount: 2,
      skippedCount: 1,
      status: 'completed',
      expandFailed: true,
    })
    expect(emitted?.[1][0]).toEqual({
      jobId: 'job-clean-2',
      source: 'spotify',
      sourceAccountId: 2,
      dest: 'qobuz',
      destinationAccountId: 3,
      totalCount: 8,
      successCount: 7,
      failedCount: 0,
      skippedCount: 0,
      status: 'completed',
      expandFailed: false,
    })

    // Editar selección limpia el resumen previo.
    await set(wrapper, 'multi-source-2', false)
    expect(wrapper.find('[data-testid="multi-completion-summary"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="multi-run-warning"]').exists()).toBe(false)
  })

  it('disables unsupported collection checkboxes and quick toggles with Not supported labels when destination is selected', async () => {
    install([])
    const { wrapper } = mountPanel()
    await set(wrapper, 'multi-destination-3')
    await set(wrapper, 'multi-source-1')

    expect(wrapper.find('[data-testid="multi-content-1-favorites"]').attributes('disabled')).toBeUndefined()
    expect(wrapper.find('[data-testid="multi-content-1-playlists"]').attributes('disabled')).toBeUndefined()
    expect(wrapper.find('[data-testid="multi-content-1-albums"]').attributes('disabled')).toBeDefined()
    expect(wrapper.find('[data-testid="multi-content-1-artists"]').attributes('disabled')).toBeDefined()
    expect(wrapper.find('[data-testid="multi-unsupported-1-albums"]').text()).toMatch(/Not supported/)
    expect(wrapper.find('[data-testid="multi-unsupported-1-artists"]').text()).toMatch(/Not supported/)

    expect(wrapper.find('[data-testid="multi-quick-favorites"]').attributes('disabled')).toBeUndefined()
    expect(wrapper.find('[data-testid="multi-quick-playlists"]').attributes('disabled')).toBeUndefined()
    expect(wrapper.find('[data-testid="multi-quick-albums"]').attributes('disabled')).toBeDefined()
    expect(wrapper.find('[data-testid="multi-quick-artists"]').attributes('disabled')).toBeDefined()
  })

  it('preserves already-checked unsupported collections as an explicit conflict and blocks transfer until resolved', async () => {
    const calls: Call[] = []
    install(calls)
    const { wrapper } = mountPanel()

    // Select source and check Albums BEFORE choosing Qobuz destination.
    await set(wrapper, 'multi-source-1')
    await set(wrapper, 'multi-content-1-albums')
    expect((wrapper.find('[data-testid="multi-content-1-albums"]').element as HTMLInputElement).checked).toBe(true)

    // Now pick Qobuz (which does not support Albums).
    await set(wrapper, 'multi-destination-3')

    const expectedConflict = 'Spotify (one@spotify.example): Albums cannot be transferred to Qobuz'
    expect(wrapper.find('[data-testid="multi-capability-conflict"]').text()).toContain(expectedConflict)
    expect(wrapper.find('[data-testid="multi-conflict-1"]').text()).toBe(expectedConflict)
    expect(wrapper.find('[data-testid="multi-block-reason"]').text()).toBe(expectedConflict)
    expect(wrapper.find('[data-testid="multi-dry-run"]').attributes('disabled')).toBeDefined()
    expect(wrapper.find('[data-testid="multi-run"]').attributes('disabled')).toBeDefined()
    // No preflight IPC call is sent while there is a client-side capability conflict.
    expect(calls.filter(c => c.cmd === 'preflight_migration')).toHaveLength(0)

    // User can uncheck the conflicting Albums checkbox to resolve the conflict.
    await set(wrapper, 'multi-content-1-albums', false)
    expect(wrapper.find('[data-testid="multi-capability-conflict"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="multi-conflict-1"]').exists()).toBe(false)
    // Once unchecked, Albums becomes disabled.
    expect(wrapper.find('[data-testid="multi-content-1-albums"]').attributes('disabled')).toBeDefined()
    expect(wrapper.find('[data-testid="multi-preflight-ok"]').exists()).toBe(true)
    expect(wrapper.find('[data-testid="multi-dry-run"]').attributes('disabled')).toBeUndefined()
  })

  it('updates Selected manifest from checked collections and shows Count on dry run for Albums and Artists', async () => {
    install([])
    const { wrapper } = mountPanel({
      accounts: [
        account(1, 'spotify', 'one@spotify.example'),
        account(4, 'tidal', 'dest@tidal.example'),
      ],
      statuses: [status('spotify', 100, 4, 30), status('tidal', 10, 2, 5)],
      supportedDestinations: ['tidal'],
      capabilities: [
        {
          service: 'tidal',
          collections: [
            { collection: 'tracks', supported: true },
            { collection: 'playlists', supported: true },
            { collection: 'albums', supported: true },
            { collection: 'artists', supported: true },
          ],
        },
      ],
    })

    await set(wrapper, 'multi-destination-4')
    await set(wrapper, 'multi-source-1')

    expect(wrapper.find('[data-testid="multi-manifest-tracks"]').text()).toBe('100')
    expect(wrapper.find('[data-testid="multi-manifest-playlists"]').text()).toBe('4')
    expect(wrapper.find('[data-testid="multi-manifest-favorites"]').text()).toBe('30')
    expect(wrapper.find('[data-testid="multi-manifest-albums"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="multi-manifest-artists"]').exists()).toBe(false)

    // Unchecking Favorites drops library_count and favorites_count to 0 and discloses M-13 note.
    await set(wrapper, 'multi-content-1-favorites', false)
    expect(wrapper.find('[data-testid="multi-manifest-tracks"]').text()).toBe('0')
    expect(wrapper.find('[data-testid="multi-manifest-favorites"]').text()).toBe('0')
    expect(wrapper.find('[data-testid="multi-manifest-playlists"]').text()).toBe('4')
    expect(wrapper.find('[data-testid="multi-manifest-m13-note"]').exists()).toBe(true)

    // Unchecking Playlists drops playlists_count to 0.
    await set(wrapper, 'multi-content-1-playlists', false)
    expect(wrapper.find('[data-testid="multi-manifest-playlists"]').text()).toBe('0')
    expect(wrapper.find('[data-testid="multi-manifest-m13-note"]').exists()).toBe(false)

    // Checking Albums and Artists renders explicit Count on dry run rows.
    await set(wrapper, 'multi-content-1-albums', true)
    await set(wrapper, 'multi-content-1-artists', true)
    expect(wrapper.find('[data-testid="multi-manifest-albums"]').text()).toMatch(/Albums.*Count on dry run/)
    expect(wrapper.find('[data-testid="multi-manifest-artists"]').text()).toMatch(/Artists.*Count on dry run/)
  })

  it('formats all user-facing service names canonically without raw slugs', async () => {
    mockInvoke((cmd) => {
      if (cmd === 'preflight_migration') return readyReport()
      if (cmd === 'preview_migration') return { total_tracks: 5, matched_tracks: 4, unmatched_tracks: 1, playlists: [] }
      if (cmd === 'review_migration_candidates') return { total: 0, scanned: 0, next_offset: null, items: [] }
      if (cmd === 'start_migration') return 'job-fmt-1'
      return []
    })
    const { wrapper } = mountPanel({
      accounts: [
        account(1, 'apple_music', 'alex@icloud.com'),
        account(2, 'spotify', 'alex@spotify.example'),
        account(3, 'qobuz', 'alex@qobuz.example'),
      ],
      statuses: [
        status('apple_music', 50, 3, 20),
        status('spotify', 100, 4, 30),
        status('qobuz', 7, 1, 2),
      ],
      supportedDestinations: ['qobuz'],
    })

    expect(wrapper.find('[data-testid="multi-service-apple_music"] h3').text()).toBe('Apple Music')
    expect(wrapper.find('[data-testid="multi-service-spotify"] h3').text()).toBe('Spotify')
    expect(wrapper.find('[data-testid="multi-service-qobuz"] h3').text()).toBe('Qobuz')
    expect(wrapper.find('[data-testid="multi-dest-row-3"]').text()).toContain('Qobuz · alex@qobuz.example')

    await set(wrapper, 'multi-destination-3')
    await set(wrapper, 'multi-source-1')
    await set(wrapper, 'multi-source-2')

    expect(wrapper.find('[data-testid="multi-route"]').text()).toBe('Route: Apple Music + Spotify → Qobuz')
    expect(wrapper.find('[data-testid="multi-route"]').text()).not.toMatch(/apple_music|spotify|qobuz/)

    await wrapper.find('[data-testid="multi-dry-run"]').trigger('click')
    await flushPromises()
    await wrapper.find('[data-testid="multi-review-1"]').trigger('click')
    await flushPromises()

    const reviewHeader = wrapper.find('[data-testid="multi-review-slot"]').text()
    expect(reviewHeader).toContain('Apple Music · alex@icloud.com')
    expect(reviewHeader).toContain('Qobuz · alex@qobuz.example')
    expect(reviewHeader).not.toMatch(/apple_music|qobuz ·/)

    await set(wrapper, 'multi-confirm')
    await wrapper.find('[data-testid="multi-run"]').trigger('click')
    await flushPromises()

    expect(wrapper.find('[data-testid="multi-summary-row-1"]').text()).toContain('Apple Music · alex@icloud.com')
    expect(wrapper.find('[data-testid="multi-summary-row-2"]').text()).toContain('Spotify · alex@spotify.example')
  })

  it('keeps credentials_invalid accounts visible as disabled rows with Reconnect required cues and navigates to /accounts', async () => {
    install([])
    const routerPush = vi.fn()
    const { wrapper } = mountPanel({
      accounts: [
        account(1, 'spotify', 'alex@spotify.example'),
        account(2, 'tidal', 'alex@tidal.example', { credentials_invalid: true }),
        account(3, 'qobuz', 'alex@qobuz.example'),
      ],
      statuses: [status('spotify', 100, 4, 30), status('tidal', 10, 1, 2), status('qobuz', 7, 1, 2)],
      supportedDestinations: ['qobuz', 'tidal'],
      routerPush,
    })

    // Invalid Tidal account stays visible and disabled in source groups and destination list.
    expect(wrapper.find('[data-testid="multi-service-tidal"]').exists()).toBe(true)
    expect(wrapper.find('[data-testid="multi-source-2"]').attributes('disabled')).toBeDefined()
    expect(wrapper.find('[data-testid="multi-reconnect-badge-2"]').text()).toBe('Reconnect required')
    expect(wrapper.find('[data-testid="multi-reconnect-2"]').attributes('href')).toBe('/accounts')

    expect(wrapper.find('[data-testid="multi-destination-2"]').attributes('disabled')).toBeDefined()
    expect(wrapper.find('[data-testid="multi-dest-reconnect-badge-2"]').text()).toBe('Reconnect required')

    // Clicking Reconnect navigates to /accounts.
    await wrapper.find('[data-testid="multi-reconnect-2"]').trigger('click')
    expect(routerPush).toHaveBeenCalledWith('/accounts')

    // Select all connected skips invalid accounts.
    await set(wrapper, 'multi-destination-3')
    await wrapper.find('[data-testid="multi-select-all"]').trigger('click')
    await flushPromises()
    expect((wrapper.find('[data-testid="multi-source-1"]').element as HTMLInputElement).checked).toBe(true)
    expect((wrapper.find('[data-testid="multi-source-2"]').element as HTMLInputElement).checked).toBe(false)
  })

  it('shows a dedicated reauthentication message instead of No connected accounts when every account has invalid credentials', async () => {
    install([])
    const routerPush = vi.fn()
    const { wrapper } = mountPanel({
      accounts: [
        account(1, 'spotify', 'alex@spotify.example', { credentials_invalid: true }),
        account(3, 'qobuz', 'alex@qobuz.example', { credentials_invalid: true }),
      ],
      statuses: [status('spotify', 100, 4, 30), status('qobuz', 7, 1, 2)],
      supportedDestinations: ['qobuz'],
      routerPush,
    })

    expect(wrapper.find('[data-testid="multi-no-accounts"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="multi-reauth-required"]').exists()).toBe(true)
    expect(wrapper.find('[data-testid="multi-reauth-required"]').text()).toMatch(/reauthentication/i)
    expect(wrapper.find('[data-testid="multi-dest-reauth-needed"]').exists()).toBe(true)

    await wrapper.find('[data-testid="multi-reauth-link"]').trigger('click')
    expect(routerPush).toHaveBeenCalledWith('/accounts')
  })
})
