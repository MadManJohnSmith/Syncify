/**
 * M-02: aplicar un preset restaura sus cuentas y «Skip not found»; si una cuenta
 * guardada ya no existe, avisa en vez de elegir otra en silencio.
 */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'

const toastMocks = vi.hoisted(() => ({ success: vi.fn(), error: vi.fn(), info: vi.fn(), warning: vi.fn() }))
vi.mock('@/composables/useToast', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/composables/useToast')>()
  return { ...actual, useToast: () => toastMocks }
})

import MigrationView from '@/views/MigrationView.vue'
import { mockInvoke, resetMocks } from '../setup'

const statuses = ['spotify', 'qobuz'].map(name => ({
  name, connected: true, account_email: null, library_count: 3,
  favorites_count: 3, playlists_count: 0, last_synced: null, credentials_invalid: false,
}))
const accounts = [
  { id: 1, service_id: 1, service_name: 'spotify', display_name: 'Spotify', is_active: true },
  { id: 2, service_id: 2, service_name: 'qobuz', display_name: 'Qobuz', is_active: true },
]

function template(destinationAccount: number, destinations = ['qobuz']) {
  return {
    id: 7, name: 'Mi preset', description: null, source_service: 'spotify', destination_service: 'qobuz',
    options: JSON.stringify({
      match_threshold: 0.8, skip_unmatched: false, create_playlists: true, merge_existing: false, download_matched: true,
      content: ['favorites', 'playlists'], destinations,
      source_account_id: 1, destination_accounts: { qobuz: destinationAccount },
    }),
    created_at: '2026-01-01T00:00:00Z', updated_at: '2026-01-01T00:00:00Z',
  }
}

async function mountWith(destinationAccount: number, destinations?: string[]) {
  mockInvoke((cmd) => {
    if (cmd === 'get_service_statuses') return statuses
    if (cmd === 'get_accounts') return accounts
    if (cmd === 'get_migration_destinations') return ['qobuz']
    if (cmd === 'get_migration_capabilities') return []
    if (cmd === 'get_migration_templates') return [template(destinationAccount, destinations)]
    return []
  })
  const wrapper = mount(MigrationView, { global: { stubs: { transition: true, teleport: true } } })
  await flushPromises()
  await wrapper.find('[data-testid="template-apply"]').trigger('click')
  await flushPromises()
  return wrapper
}

describe('aplicar un preset de Migrate', () => {
  beforeEach(() => {
    resetMocks()
    vi.clearAllMocks()
  })

  it('con las cuentas guardadas presentes, carga sin avisos', async () => {
    await mountWith(2)
    expect(toastMocks.warning).not.toHaveBeenCalled()
    expect(toastMocks.info).toHaveBeenCalledWith('Template loaded', '"Mi preset" applied to the wizard')
  })

  it('si la cuenta de destino guardada ya no existe, avisa', async () => {
    await mountWith(99)
    expect(toastMocks.warning).toHaveBeenCalledTimes(1)
    expect(String(toastMocks.warning.mock.calls[0][1])).toMatch(/Qobuz account is no longer connected/)
  })

  it('un preset antiguo con varios destinos avisa de los que no se cargan', async () => {
    await mountWith(2, ['qobuz', 'tidal', 'deezer'])
    expect(toastMocks.warning).toHaveBeenCalledTimes(1)
    const detail = String(toastMocks.warning.mock.calls[0][1])
    expect(detail).toMatch(/also had Tidal, Deezer/)
    expect(detail).toMatch(/only Qobuz stays/)
    expect(toastMocks.info).not.toHaveBeenCalled()
  })

  it('muestra la insignia de cadencia y guarda la programación recurrente al editar un preset', async () => {
    const savedCalls: Array<{ cmd: string; args: Record<string, unknown> }> = []
    const scheduledTemplate = {
      ...template(2),
      schedule_enabled: true,
      schedule_interval_hours: 168,
      source_account_id: 1,
      destination_account_id: 2,
      playlist_ids: JSON.stringify(['pl-1']),
    }
    mockInvoke((cmd, args) => {
      if (cmd === 'get_service_statuses') return statuses
      if (cmd === 'get_accounts') return accounts
      if (cmd === 'get_migration_destinations') return ['qobuz']
      if (cmd === 'get_migration_capabilities') return []
      if (cmd === 'get_migration_templates') return [scheduledTemplate]
      if (cmd === 'save_migration_template') {
        savedCalls.push({ cmd, args: (args ?? {}) as Record<string, unknown> })
        return 7
      }
      return []
    })

    const wrapper = mount(MigrationView, { global: { stubs: { transition: true, teleport: true } } })
    await flushPromises()

    const badge = wrapper.find('[data-testid="template-schedule-badge"]')
    expect(badge.exists()).toBe(true)
    expect(badge.text()).toMatch(/Weekly sync/)

    // Edit opens the modal prefilled with the saved weekly schedule
    const editBtn = wrapper.findAll('.template-item button')[0]
    await editBtn.trigger('click')
    await flushPromises()

    const toggle = wrapper.find('[data-testid="template-schedule-enabled"]')
    expect((toggle.element as HTMLInputElement).checked).toBe(true)
    const cadence = wrapper.find('[data-testid="template-schedule-cadence"]')
    expect((cadence.element as HTMLSelectElement).value).toBe('weekly')

    // Switch to custom 12h cadence and save
    await cadence.setValue('custom')
    await flushPromises()
    const customHours = wrapper.find('[data-testid="template-schedule-custom-hours"]')
    await customHours.setValue('12')
    await flushPromises()

    const saveBtn = wrapper.findAll('button').find(b => b.text().trim() === 'Save Preset')
    expect(saveBtn).toBeDefined()
    await saveBtn!.trigger('click')
    await flushPromises()

    expect(savedCalls).toHaveLength(1)
    expect(savedCalls[0].args.scheduleEnabled).toBe(true)
    expect(savedCalls[0].args.scheduleIntervalHours).toBe(12)
    expect(savedCalls[0].args.sourceAccountId).toBe(1)
    expect(savedCalls[0].args.destinationAccountId).toBe(2)
    expect(savedCalls[0].args.playlistIds).toEqual(['pl-1'])
  })

  it('permite buscar y seleccionar playlists de origen en el modal Save as Preset y restaurarlas al editar', async () => {
    const savedCalls: Array<{ cmd: string; args: Record<string, unknown> }> = []
    const playlists = [
      { id: 10, name: 'Focus Beats', description: null, track_count: 14, service_name: 'spotify', account_id: 1, service_playlist_id: 'sp-focus' },
      { id: 11, name: 'Roadtrip Classics', description: null, track_count: 25, service_name: 'spotify', account_id: 1, service_playlist_id: 'sp-road' },
      { id: 12, name: 'Other Account List', description: null, track_count: 8, service_name: 'spotify', account_id: 99, service_playlist_id: 'sp-other' },
      { id: 13, name: 'Qobuz Only', description: null, track_count: 12, service_name: 'qobuz', account_id: 2, service_playlist_id: 'qb-only' },
    ]
    mockInvoke((cmd, args) => {
      if (cmd === 'get_service_statuses') return statuses
      if (cmd === 'get_accounts') return accounts
      if (cmd === 'get_migration_destinations') return ['qobuz']
      if (cmd === 'get_migration_capabilities') return []
      if (cmd === 'get_migration_templates') return [template(2)]
      if (cmd === 'get_playlists') return playlists
      if (cmd === 'save_migration_template') {
        savedCalls.push({ cmd, args: (args ?? {}) as Record<string, unknown> })
        return 7
      }
      return []
    })

    const wrapper = mount(MigrationView, { global: { stubs: { transition: true, teleport: true } } })
    await flushPromises()

    // Apply preset so source/destination/accounts are selected, then open Save as Preset modal
    await wrapper.find('[data-testid="template-apply"]').trigger('click')
    await flushPromises()

    const savePresetOpenBtn = wrapper.findAll('button').find(b => b.text().includes('Create Preset'))
    expect(savePresetOpenBtn).toBeDefined()
    await savePresetOpenBtn!.trigger('click')
    await flushPromises()

    await wrapper.find('#migration-preset-name').setValue('Curated Daily')
    await wrapper.find('[data-testid="template-schedule-enabled"]').setValue(true)
    await flushPromises()

    // Defaults to all source playlists
    expect((wrapper.find('[data-testid="template-playlist-scope-all"]').element as HTMLInputElement).checked).toBe(true)

    // Switch to selected playlists
    await wrapper.find('[data-testid="template-playlist-scope-selected"]').setValue(true)
    await flushPromises()

    // Only source service + source account playlists appear (2 of 4)
    expect(wrapper.findAll('[data-testid="template-playlist-option"]')).toHaveLength(2)

    // Search narrows down list
    await wrapper.find('[data-testid="template-playlist-search"]').setValue('Focus')
    await flushPromises()
    const visibleOptions = wrapper.findAll('[data-testid="template-playlist-option"]')
    expect(visibleOptions).toHaveLength(1)
    expect(visibleOptions[0].text()).toMatch(/Focus Beats/)

    // Check the playlist and save
    await wrapper.find('[data-testid="template-playlist-checkbox"]').setValue(true)
    await flushPromises()

    const saveBtn = wrapper.findAll('button').find(b => b.text().trim() === 'Save Preset')
    await saveBtn!.trigger('click')
    await flushPromises()

    expect(savedCalls).toHaveLength(1)
    expect(savedCalls[0].args.playlistIds).toEqual(['sp-focus'])
  })

  it('editar un preset en pausa conserva las playlists elegidas', async () => {
    const saved: Array<Record<string, unknown>> = []
    mockInvoke((cmd, args) => {
      if (cmd === 'get_service_statuses') return statuses
      if (cmd === 'get_accounts') return accounts
      if (cmd === 'get_migration_destinations') return ['qobuz']
      if (cmd === 'get_migration_capabilities') return []
      if (cmd === 'get_migration_templates') {
        return [{ ...template(2), schedule_enabled: false, source_account_id: 1, destination_account_id: 2, playlist_ids: JSON.stringify(['pl-1']) }]
      }
      if (cmd === 'save_migration_template') {
        saved.push((args ?? {}) as Record<string, unknown>)
        return 7
      }
      return []
    })

    const wrapper = mount(MigrationView, { global: { stubs: { transition: true, teleport: true } } })
    await flushPromises()
    await wrapper.findAll('.template-item button')[0].trigger('click')
    await flushPromises()
    await wrapper.findAll('button').find(b => b.text().trim() === 'Save Preset')!.trigger('click')
    await flushPromises()

    expect(saved).toHaveLength(1)
    expect(saved[0].playlistIds).toEqual(['pl-1'])
  })

  it('abre automáticamente el modal de edición al navegar con ?editTemplate=<id>', async () => {
    const { createRouter, createMemoryHistory } = await import('vue-router')
    const router = createRouter({
      history: createMemoryHistory(),
      routes: [{ path: '/migration', component: MigrationView }],
    })
    await router.push('/migration?editTemplate=7')
    await router.isReady()

    const scheduledTemplate = {
      ...template(2),
      schedule_enabled: true,
      schedule_interval_hours: 168,
      source_account_id: 1,
      destination_account_id: 2,
      playlist_ids: JSON.stringify(['sp-focus']),
    }
    mockInvoke((cmd) => {
      if (cmd === 'get_service_statuses') return statuses
      if (cmd === 'get_accounts') return accounts
      if (cmd === 'get_migration_destinations') return ['qobuz']
      if (cmd === 'get_migration_capabilities') return []
      if (cmd === 'get_migration_templates') return [scheduledTemplate]
      if (cmd === 'get_playlists') return [
        { id: 10, name: 'Focus Beats', description: null, track_count: 14, service_name: 'spotify', account_id: 1, service_playlist_id: 'sp-focus' },
      ]
      return []
    })

    const wrapper = mount(MigrationView, {
      global: {
        plugins: [router],
        stubs: { transition: true, teleport: true },
      },
    })
    await flushPromises()

    expect((wrapper.find('#migration-preset-name').element as HTMLInputElement).value).toBe('Mi preset')
    expect((wrapper.find('[data-testid="template-schedule-cadence"]').element as HTMLSelectElement).value).toBe('weekly')
    expect((wrapper.find('[data-testid="template-playlist-scope-selected"]').element as HTMLInputElement).checked).toBe(true)
    const checkbox = wrapper.find('[data-testid="template-playlist-checkbox"]').element as HTMLInputElement
    expect(checkbox.checked).toBe(true)
  })

  it('el paso 4 describe playlists independientes sin afirmar que reflejan pistas transferidas', async () => {
    const capabilities = [
      {
        service: 'qobuz',
        collections: [
          { collection: 'tracks', supported: true },
          { collection: 'albums', supported: false },
          { collection: 'artists', supported: false },
          { collection: 'playlists', supported: true },
        ],
      },
    ]
    mockInvoke((cmd) => {
      if (cmd === 'get_service_statuses') return statuses
      if (cmd === 'get_accounts') return accounts
      if (cmd === 'get_migration_destinations') return ['qobuz']
      if (cmd === 'get_migration_capabilities') return capabilities
      if (cmd === 'get_migration_templates') return []
      if (cmd === 'preview_migration') return { total_tracks: 5, matched_tracks: 4, unmatched_tracks: 1, playlists: [] }
      return []
    })

    const wrapper = mount(MigrationView, { global: { stubs: { transition: true, teleport: true } } })
    await flushPromises()

    const next = async () => {
      await wrapper.findAll('button').find(b => b.text().includes('Next'))!.trigger('click')
      await flushPromises()
    }

    // Step 1: source
    await wrapper.find('[data-service-id="spotify"]').trigger('click')
    await next()
    // Step 2: destination & inline content — select qobuz, deselect tracks so only playlists remain
    await wrapper.find('[data-service-id="qobuz"]').trigger('click')
    await flushPromises()
    const tracksCard = wrapper.find('[data-content-id="favorites"]')
    expect(tracksCard.exists()).toBe(true)
    await tracksCard.trigger('click')
    await flushPromises()
    await next()
    // Step 3 -> Step 4
    await next()

    const summary = wrapper.find('[data-testid="transfer-safety-content-summary"]').text()
    expect(summary).toMatch(/transfer independently/i)
    expect(summary).not.toMatch(/mirrored from the transferred tracks/i)
  })
})
