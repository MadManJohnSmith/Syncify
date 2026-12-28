/**
 * MigrationDefaultCollections.spec.ts
 * #873: a migration to a destination that declares every collection carries
 * tracks, albums, artists and playlists by default, with "create playlists"
 * on — in the transfer wizard and in the service → service mode — and the
 * wizard narrows that default to what the chosen destination declares.
 */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import MigrationView from '@/views/MigrationView.vue'
import { mockInvoke, resetMocks } from '../setup'

vi.mock('vue-router', () => ({
  useRouter: () => ({ push: vi.fn() }),
  useRoute: () => ({ query: {}, params: {} }),
}))

const statuses = ['spotify', 'qobuz', 'soundcloud'].map(name => ({
  name,
  connected: true,
  account_email: 'user@example.com',
  library_count: 3,
  favorites_count: 3,
  playlists_count: 1,
  last_synced: null,
  credentials_invalid: false,
}))

/** Qobuz declares everything; soundcloud only tracks. */
const capabilities = ['qobuz', 'soundcloud', 'spotify'].map(service => ({
  service,
  collections: [
    { collection: 'tracks', supported: true },
    { collection: 'albums', supported: service === 'qobuz' },
    { collection: 'artists', supported: service === 'qobuz' },
    { collection: 'playlists', supported: service === 'qobuz' },
  ],
}))

type InvokeCalls = Array<{ cmd: string; args?: Record<string, unknown> }>

function backend(calls: InvokeCalls, opts: { previewFails?: boolean } = {}): void {
  mockInvoke((cmd, args) => {
    calls.push({ cmd, args })
    if (cmd === 'preview_migration' && opts.previewFails) throw new Error('Preview failed: destination rate limited')
    if (cmd === 'get_service_statuses') return statuses
    if (cmd === 'get_migration_destinations') return ['qobuz', 'soundcloud', 'spotify']
    if (cmd === 'get_migration_capabilities') return capabilities
    if (cmd === 'get_accounts') return statuses.map((s, i) => ({
      id: i + 1,
      service_id: i + 1,
      service_name: s.name,
      display_name: `${s.name} account`,
      is_active: true,
    }))
    if (cmd === 'preview_migration') return { total_tracks: 3, matched_tracks: 2, unmatched_tracks: 1, playlists: [] }
    if (cmd === 'start_migration') return 'job-default-1'
    return []
  })
}

const stubs = { transition: true, teleport: true }

async function clickNext(wrapper: VueWrapper): Promise<void> {
  const button = wrapper.findAll('button').find(b => b.text().includes('Next'))
  expect(button, 'button "Next" should exist').toBeTruthy()
  await button!.trigger('click')
  await flushPromises()
}

async function mountView(): Promise<VueWrapper> {
  const wrapper = mount(MigrationView, { global: { stubs } })
  await flushPromises()
  return wrapper
}

function selectedCards(wrapper: VueWrapper): string[] {
  return wrapper
    .findAll('.content-card')
    .filter(card => card.attributes('aria-pressed') === 'true')
    .map(card => card.find('h3').text())
}

describe('#873 default collections', () => {
  beforeEach(() => {
    resetMocks()
    vi.clearAllMocks()
  })

  it('wizard: starts the job with the four collections and playlist creation on', async () => {
    const calls: InvokeCalls = []
    backend(calls)
    const wrapper = await mountView()

    await wrapper.find('[data-service-id="spotify"]').trigger('click')
    await clickNext(wrapper) // -> content
    expect(selectedCards(wrapper)).toHaveLength(4)
    await clickNext(wrapper) // -> destinations
    await wrapper.find('[data-service-id="qobuz"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-testid="capability-conflict"]').exists()).toBe(false)
    await clickNext(wrapper) // -> review (preview runs)
    await clickNext(wrapper) // -> transfer step

    await wrapper.find('[data-testid="start-transfer-btn"]').trigger('click')
    await flushPromises()
    await wrapper.find('[data-testid="confirm-transfer"]').setValue(true)
    await wrapper.find('[data-testid="start-transfer-btn"]').trigger('click')
    await flushPromises()

    const call = calls.find(c => c.cmd === 'start_migration')
    expect(call, 'start_migration should have been invoked').toBeTruthy()
    const args = call!.args as { collections?: string[]; options?: { create_playlists?: boolean } }
    expect([...(args.collections ?? [])].sort()).toEqual(['albums', 'artists', 'playlists', 'tracks'])
    expect(args.options?.create_playlists).toBe(true)
    wrapper.unmount()
  })

  it('wizard: narrows the untouched default to what the destination declares', async () => {
    const calls: InvokeCalls = []
    backend(calls)
    const wrapper = await mountView()

    await wrapper.find('[data-service-id="spotify"]').trigger('click')
    await clickNext(wrapper) // -> content
    await clickNext(wrapper) // -> destinations
    await wrapper.find('[data-service-id="soundcloud"]').trigger('click')
    await flushPromises()
    // Nothing was picked by hand, so the default follows the destination
    // instead of blocking the transfer with a conflict.
    expect(wrapper.find('[data-testid="capability-conflict"]').exists()).toBe(false)
    wrapper.unmount()
  })

  it('service mode: starts the job with every collection the destination declares', async () => {
    const calls: InvokeCalls = []
    backend(calls)
    const wrapper = await mountView()
    await wrapper.find('[data-testid="mode-service-to-service"]').trigger('click')
    await flushPromises()

    await wrapper.find('[data-service-id="spotify"]').trigger('click')
    await clickNext(wrapper) // -> destination
    await wrapper.find('[data-service-id="qobuz"]').trigger('click')
    await flushPromises()
    await clickNext(wrapper) // -> review (preview runs)
    await clickNext(wrapper) // -> transfer step

    // M-03: sin confirmar la cuenta de destino no se escribe nada.
    expect(wrapper.find('[data-testid="start-transfer-btn"]').attributes('disabled')).toBeDefined()
    await wrapper.find('[data-testid="start-transfer-btn"]').trigger('click')
    await flushPromises()
    expect(calls.some(c => c.cmd === 'start_migration')).toBe(false)

    await wrapper.find('[data-testid="svc-confirm-transfer"]').setValue(true)
    await wrapper.find('[data-testid="start-transfer-btn"]').trigger('click')
    await flushPromises()

    const call = calls.find(c => c.cmd === 'start_migration')
    expect(call, 'start_migration should have been invoked').toBeTruthy()
    const args = call!.args as { collections?: string[]; options?: { create_playlists?: boolean } }
    expect(args.collections).toEqual(['tracks', 'albums', 'artists', 'playlists'])
    expect(args.options?.create_playlists).toBe(true)
    wrapper.unmount()
  })

  it('M-03: con la vista previa fallida el modo servicio no avanza a escribir', async () => {
    const calls: InvokeCalls = []
    backend(calls, { previewFails: true })
    const wrapper = await mountView()
    await wrapper.find('[data-testid="mode-service-to-service"]').trigger('click')
    await flushPromises()
    await wrapper.find('[data-service-id="spotify"]').trigger('click')
    await clickNext(wrapper)
    await wrapper.find('[data-service-id="qobuz"]').trigger('click')
    await flushPromises()
    await clickNext(wrapper) // -> review; the preview fails
    await clickNext(wrapper) // stays on review
    expect(wrapper.find('[data-testid="svc-preview-error"]').exists()).toBe(true)
    expect(wrapper.find('[data-testid="svc-safety-review"]').exists()).toBe(false)
    expect(calls.some(c => c.cmd === 'start_migration')).toBe(false)
    wrapper.unmount()
  })

  it('Stitch 07: el modo Multi-source monta el panel multi-origen y oculta los pasos del asistente', async () => {
    const calls: InvokeCalls = []
    backend(calls)
    const wrapper = await mountView()

    expect(wrapper.find('[data-testid="migration-multi-source"]').exists()).toBe(false)
    expect(wrapper.find('.step-progress').exists()).toBe(true)

    await wrapper.find('[data-testid="mode-multi-source"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-testid="migration-multi-source"]').exists()).toBe(true)
    expect(wrapper.find('.step-progress').exists()).toBe(false)
    // Las cuentas conectadas aparecen como orígenes seleccionables.
    expect(wrapper.find('[data-testid="multi-service-spotify"]').exists()).toBe(true)

    await wrapper.find('[data-testid="mode-transfer"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-testid="migration-multi-source"]').exists()).toBe(false)
    expect(wrapper.find('.step-progress').exists()).toBe(true)
    wrapper.unmount()
  })

  it('wizard: allows standalone Playlists without forcing Tracks and supports Spotify while gating Phase 2 destinations', async () => {
    const calls: InvokeCalls = []
    const phase1Capabilities = ['qobuz', 'spotify', 'soundcloud'].map(service => ({
      service,
      collections: [
        { collection: 'tracks', supported: true },
        { collection: 'albums', supported: service === 'qobuz' || service === 'spotify' },
        { collection: 'artists', supported: service === 'qobuz' || service === 'spotify' },
        { collection: 'playlists', supported: service === 'qobuz' || service === 'spotify' },
      ],
    }))
    mockInvoke((cmd, args) => {
      calls.push({ cmd, args })
      if (cmd === 'get_service_statuses') return statuses
      if (cmd === 'get_migration_destinations') return ['qobuz', 'spotify', 'soundcloud']
      if (cmd === 'get_migration_capabilities') return phase1Capabilities
      if (cmd === 'get_accounts') return statuses.map((s, i) => ({
        id: i + 1,
        service_id: i + 1,
        service_name: s.name,
        display_name: `${s.name} account`,
        is_active: true,
      }))
      if (cmd === 'preview_migration') return { total_tracks: 0, matched_tracks: 0, unmatched_tracks: 0, playlists: [] }
      if (cmd === 'start_migration') return 'job-standalone-playlists'
      return []
    })

    const wrapper = await mountView()
    await wrapper.find('[data-service-id="qobuz"]').trigger('click')
    await clickNext(wrapper) // -> content

    // Select only Playlists (deselect Tracks, Albums, Artists)
    for (const card of wrapper.findAll('.content-card')) {
      const label = card.find('h3').text()
      const selected = card.attributes('aria-pressed') === 'true'
      const wantSelected = label === 'Playlists'
      if (selected !== wantSelected) {
        await card.trigger('click')
        await flushPromises()
      }
    }
    expect(selectedCards(wrapper)).toEqual(['Playlists'])
    await clickNext(wrapper) // -> destinations

    // Phase 2 destination (SoundCloud) still shows a capability conflict
    await wrapper.find('[data-service-id="soundcloud"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-testid="capability-conflict"]').exists()).toBe(true)

    // Switch to Spotify: supported in Phase 1, no conflict
    await wrapper.find('[data-service-id="soundcloud"]').trigger('click')
    await wrapper.find('[data-service-id="spotify"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-testid="capability-conflict"]').exists()).toBe(false)

    await clickNext(wrapper) // -> review
    await clickNext(wrapper) // -> transfer
    await wrapper.find('[data-testid="start-transfer-btn"]').trigger('click')
    await flushPromises()
    await wrapper.find('[data-testid="confirm-transfer"]').setValue(true)
    await wrapper.find('[data-testid="start-transfer-btn"]').trigger('click')
    await flushPromises()

    const call = calls.find(c => c.cmd === 'start_migration')
    expect(call, 'start_migration should have been invoked').toBeTruthy()
    const args = call!.args as { collections?: string[]; options?: { create_playlists?: boolean } }
    expect(args.collections).toEqual(['playlists'])
    expect(args.options?.create_playlists).toBe(true)
    wrapper.unmount()
  })
})
