/**
 * MigrationMultiSourcePanel (Stitch 07). Contrato:
 *  - el destino nunca es también origen y el manifiesto cuenta cada servicio una vez;
 *  - no se lanza nada sin preflight, dry run de CADA origen y confirmación explícita;
 *  - al lanzar, un trabajo por origen, en serie, con su par de cuentas y colecciones;
 *  - un preflight bloqueado impide el dry run y muestra su motivo.
 */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import MigrationMultiSourcePanel from '@/components/MigrationMultiSourcePanel.vue'
import { useMigration } from '@/composables/useMigration'
import { mockInvoke, resetMocks } from '../setup'
import type { Account, ServiceStatus } from '@/api/types'

const account = (id: number, service: string, email: string): Account => ({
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

function mountPanel() {
  const migration = useMigration()
  migration.capabilities.value = [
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
    props: { accounts: ACCOUNTS, statuses: STATUSES, migration, supportedDestinations: ['qobuz'] },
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
})
