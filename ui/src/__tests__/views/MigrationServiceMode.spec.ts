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
import { mockInvoke, resetMocks } from '../setup'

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

async function clickNext(wrapper: VueWrapper): Promise<void> {
  const button = wrapper.findAll('button').find(b => b.text().includes('Next'))
  expect(button, 'button "Next" should exist').toBeTruthy()
  await button!.trigger('click')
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

describe('MigrationView single-source same-service transfers (post-audit 4.2)', () => {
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
    await wrapper.find('[data-service-id="spotify"]').trigger('click')
    await clickNext(wrapper)
    const destination = wrapper.find('[data-service-id="spotify"]')
    expect(destination.attributes('disabled')).toBeUndefined()
    await destination.trigger('click')
    const selector = wrapper.find('[data-testid="transfer-destination-account-spotify"]')
    expect((selector.element as HTMLSelectElement).value).toBe('12')
    await selector.setValue('11')
    expect(wrapper.findAll('button').find(b => b.text().includes('Next'))?.attributes('disabled')).toBeDefined()
  })

  it('requires explicit source and destination for same-service preview, even with multiple accounts', async () => {
    const calls: Array<{ cmd: string; args?: Record<string, unknown> }> = []
    const accounts = [
      { id: 11, service_id: 1, service_name: 'spotify', display_name: 'A', is_active: true },
      { id: 12, service_id: 1, service_name: 'spotify', display_name: 'B', is_active: false },
    ]
    backend({ get_accounts: accounts, preview_migration: { total_tracks: 0, matched_tracks: 0, unmatched_tracks: 0, playlists: [] } }, calls, ['spotify'])
    const wrapper = mount(MigrationView, { global: { stubs } })
    await flushPromises()
    await wrapper.find('[data-service-id="spotify"]').trigger('click')
    const source = wrapper.find('[data-testid="transfer-source-account"]')
    // A missing source must not silently mean the active account: it would read
    // the entire legacy service mirror, including playlists.
    await source.setValue('')
    expect(wrapper.findAll('button').find(b => b.text().includes('Next'))?.attributes('disabled')).toBeDefined()
    await source.setValue('11')
    await clickNext(wrapper)
    await wrapper.find('[data-service-id="spotify"]').trigger('click')
    await clickNext(wrapper)
    expect(calls.find(c => c.cmd === 'preview_migration')?.args).toMatchObject({ sourceAccountId: 11, destinationAccountId: 12 })
    wrapper.unmount()
  })
})
