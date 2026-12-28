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

function template(destinationAccount: number) {
  return {
    id: 7, name: 'Mi preset', description: null, source_service: 'spotify', destination_service: 'qobuz',
    options: JSON.stringify({
      match_threshold: 0.8, skip_unmatched: false, create_playlists: true, merge_existing: false, download_matched: true,
      content: ['favorites', 'playlists'], destinations: ['qobuz'],
      source_account_id: 1, destination_accounts: { qobuz: destinationAccount },
    }),
    created_at: '2026-01-01T00:00:00Z', updated_at: '2026-01-01T00:00:00Z',
  }
}

async function mountWith(destinationAccount: number) {
  mockInvoke((cmd) => {
    if (cmd === 'get_service_statuses') return statuses
    if (cmd === 'get_accounts') return accounts
    if (cmd === 'get_migration_destinations') return ['qobuz']
    if (cmd === 'get_migration_capabilities') return []
    if (cmd === 'get_migration_templates') return [template(destinationAccount)]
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
})
