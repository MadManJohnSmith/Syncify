/**
 * Accounts — pestañas, «Sync all», insignia online y tarjeta MusicBrainz
 * (diseño Stitch 08). Contrato:
 *  - una sección visible cada vez; las demás siguen montadas (v-show);
 *  - «Sync all» pide al backend la corrida de las cuentas que participan;
 *  - la tarjeta MusicBrainz refleja el último trabajo de enriquecimiento real
 *    y, sin trabajo, dice «Idle» sin inventar cifras.
 */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import { mockInvoke, resetMocks } from '../setup'
import type { Account, Service, ServiceStatus } from '@/api/types'
import AccountsView from '@/views/AccountsView.vue'
import { useToast } from '@/composables/useToast'

const SERVICES: Service[] = [
  { id: 1, name: 'spotify', supports_download: 0, max_quality: 'lossy' },
  { id: 2, name: 'qobuz', supports_download: 1, max_quality: 'hires' },
  { id: 3, name: 'tidal', supports_download: 1, max_quality: 'hires' },
]

const QOBUZ: Account = {
  id: 701,
  service_id: 2,
  service_name: 'qobuz',
  display_name: 'Ana Qobuz',
  email: 'ana@qobuz.example',
  is_active: true,
  state: 'enabled',
  last_synced: null,
  created_at: '2026-11-18T10:00:00Z',
  credentials_invalid: false,
  invalid_reason: null,
  last_auth_error: null,
}

function statuses(): ServiceStatus[] {
  return SERVICES.map(s => ({
    name: s.name,
    connected: s.name === 'qobuz',
    account_email: s.name === 'qobuz' ? QOBUZ.email : null,
    library_count: 0,
    favorites_count: 0,
    playlists_count: 0,
    last_synced: null,
    credentials_invalid: false,
    invalid_reason: null,
    last_auth_error: null,
  }))
}

function install(enrichment: unknown, calls: string[]) {
  mockInvoke((command, args) => {
    if (command === 'sync_service') calls.push(String((args as { service?: string } | undefined)?.service))
    if (command === 'sync_all_participating_accounts') {
      calls.push('participating')
      return { synced: 1, failures: [] }
    }
    if (command === 'get_services') return SERVICES
    if (command === 'get_accounts') return [QOBUZ]
    if (command === 'get_service_statuses') return statuses()
    if (command === 'get_library_enrichment_status') return enrichment
    if (command === 'get_kv_settings') return {}
    return []
  })
}

async function mountAccounts(): Promise<VueWrapper> {
  const wrapper = mount(AccountsView, { global: { stubs: { SpotifyApiConfigCard: true } } })
  await flushPromises()
  return wrapper
}

const shown = (w: VueWrapper, id: string) =>
  (w.find(`#accounts-${id}`).element as HTMLElement).style.display !== 'none'

describe('Accounts — pestañas y cabecera (Stitch 08)', () => {
  beforeEach(() => {
    resetMocks()
    vi.clearAllMocks()
    document.body.innerHTML = ''
  })

  it('muestra una sección cada vez y cambia con un clic', async () => {
    install(null, [])
    const wrapper = await mountAccounts()
    expect(shown(wrapper, 'services')).toBe(true)
    expect(shown(wrapper, 'import')).toBe(false)

    const tab = wrapper.find('[data-testid="accounts-tab-local"]')
    expect(tab.attributes('role')).toBe('tab')
    await tab.trigger('click')

    expect(tab.attributes('aria-selected')).toBe('true')
    expect(shown(wrapper, 'services')).toBe(false)
    expect(shown(wrapper, 'local')).toBe(true)
    // Montadas aunque ocultas: no se pierde estado al cambiar de pestaña.
    expect(wrapper.find('#accounts-activity').exists()).toBe(true)
  })

  it('cuenta los servicios conectados en la cabecera', async () => {
    install(null, [])
    const wrapper = await mountAccounts()
    expect(wrapper.find('[data-testid="accounts-online-badge"]').text()).toMatch(/1 \/ 3/)
  })

  it('MusicBrainz: sin trabajo está Idle y con trabajo en marcha muestra el avance real', async () => {
    install(null, [])
    const idle = await mountAccounts()
    expect(idle.find('[data-testid="musicbrainz-status"]').text()).toBe('Idle')
    expect(idle.find('[data-testid="musicbrainz-stats"]').exists()).toBe(false)
    expect(idle.find('[data-testid="musicbrainz-empty"]').exists()).toBe(true)

    resetMocks()
    install(
      { jobId: 'j1', mode: 'incomplete_only', status: 'running', totalTracks: 200, processedTracks: 50, modifiedTracks: 40, failedTracks: 2, items: [] },
      [],
    )
    const busy = await mountAccounts()
    expect(busy.find('[data-testid="musicbrainz-status"]').text()).toBe('Enriching 25%')
    expect(busy.find('[data-testid="musicbrainz-stats"]').text()).toMatch(/^50/)
  })

  it('«Sync all» usa la corrida de cuentas participantes, no un sync por servicio (S-28)', async () => {
    const synced: string[] = []
    install(null, synced)
    const wrapper = await mountAccounts()
    await wrapper.find('[data-testid="accounts-sync-all"]').trigger('click')
    await flushPromises()
    expect(synced).toEqual(['participating'])
  })

  it('si todas las cuentas fallan, «Sync all» muestra el motivo real (S-28)', async () => {
    mockInvoke((command) => {
      if (command === 'sync_all_participating_accounts') return { synced: 0, failures: ['qobuz: HTTP 503'] }
      if (command === 'get_services') return SERVICES
      if (command === 'get_accounts') return [QOBUZ]
      if (command === 'get_service_statuses') return statuses()
      if (command === 'get_kv_settings') return {}
      return []
    })
    const { toasts } = useToast()
    const wrapper = await mountAccounts()
    await wrapper.find('[data-testid="accounts-sync-all"]').trigger('click')
    await flushPromises()
    expect(toasts.value.some((t) => t.type === 'error' && /HTTP 503/.test(t.description ?? t.title))).toBe(true)
  })

  it('el panel «Selected» aparece al elegir un servicio y sincroniza solo ese', async () => {
    const synced: string[] = []
    install(null, synced)
    const wrapper = await mountAccounts()
    expect(wrapper.find('[data-testid="selected-account-panel"]').exists()).toBe(false)

    await wrapper.find('[data-testid="service-card-qobuz"]').trigger('click')
    expect(wrapper.find('[data-testid="selected-account-name"]').text()).toMatch(/qobuz/i)
    await wrapper.find('[data-testid="selected-account-sync"]').trigger('click')
    await flushPromises()
    expect(synced).toEqual(['qobuz'])

    // Un servicio sin conectar no ofrece acciones de cuenta.
    await wrapper.find('[data-testid="service-card-tidal"]').trigger('click')
    expect(wrapper.find('[data-testid="selected-account-sync"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="selected-account-disconnected"]').exists()).toBe(true)
  })

  it('la tarjeta de servicio se elige también con el teclado', async () => {
    install(null, [])
    const wrapper = await mountAccounts()
    const card = wrapper.find('[data-testid="service-card-qobuz"]')
    const trigger = card.find('button[type="button"][aria-label]')
    expect(trigger.exists()).toBe(true)
    await trigger.trigger('click')
    expect(wrapper.find('[data-testid="selected-account-name"]').text()).toMatch(/qobuz/i)
    expect(card.attributes('aria-current')).toBe('true')
  })

  it('«Sync all» está desactivado sin servicios conectados', async () => {
    mockInvoke((command) => {
      if (command === 'get_services') return SERVICES
      if (command === 'get_service_statuses') return statuses().map(s => ({ ...s, connected: false, account_email: null }))
      return []
    })
    const wrapper = await mountAccounts()
    expect(wrapper.find('[data-testid="accounts-sync-all"]').attributes('disabled')).toBeDefined()
  })
})
