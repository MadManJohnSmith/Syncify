/**
 * M07b (#426): the migration details modal lists what the job wrote on the
 * destination (with its account), asks for confirmation before the
 * best-effort undo and reports every item honestly — a provider refusal or an
 * unsupported collection is never shown as deleted.
 */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'

const confirmMock = vi.hoisted(() => vi.fn<(...args: unknown[]) => Promise<boolean>>())
vi.mock('@/composables/useToast', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/composables/useToast')>()
  return { ...actual, confirm: confirmMock }
})

import MigrationView from '@/views/MigrationView.vue'
import { mockInvoke, resetMocks } from '../setup'

const statuses = ['spotify', 'qobuz', 'tidal'].map(name => ({
  name, connected: true, account_email: null, library_count: 3,
  favorites_count: 3, playlists_count: 0, last_synced: null, credentials_invalid: false,
}))

const capabilities = ['qobuz', 'tidal'].map(service => ({
  service,
  collections: [
    { collection: 'tracks', supported: true },
    { collection: 'albums', supported: false },
    { collection: 'artists', supported: false },
    { collection: 'playlists', supported: true },
  ],
}))

const accounts = [
  { id: 1, service_id: 1, service_name: 'spotify', display_name: 'Source', is_active: true },
  { id: 2, service_id: 2, service_name: 'qobuz', display_name: 'Qobuz Dest', is_active: true },
  { id: 3, service_id: 3, service_name: 'tidal', display_name: 'Tidal', is_active: true },
]

const job = {
  id: 'job-1',
  source_service: 'spotify',
  destination_service: 'qobuz',
  source_account_id: 1,
  destination_account_id: 2,
  source_playlist_ids: null,
  collections: null,
  options: '{}',
  status: 'completed',
  total_items: 2,
  completed_items: 2,
  failed_items: 0,
  skipped_items: 0,
  started_at: null,
  completed_at: '2026-01-01T00:05:00Z',
  error_message: null,
  created_at: '2026-01-01T00:00:00Z',
}

const createdEntry = {
  id: 1, job_id: 'job-1', item_id: 10, destination_service: 'qobuz',
  destination_account_id: 2, collection: 'tracks', container_id: null,
  destination_id: 'qb-new', preexistence: 'created', state: 'active',
  undo_error: null, undo_attempted_at: null, created_at: '2026-01-01',
}

const preexistingEntry = {
  id: 2, job_id: 'job-1', item_id: 11, destination_service: 'qobuz',
  destination_account_id: 2, collection: 'tracks', container_id: null,
  destination_id: 'qb-owned', preexistence: 'preexisting', state: 'active',
  undo_error: null, undo_attempted_at: null, created_at: '2026-01-01',
}

const unsupportedEntry = {
  id: 3, job_id: 'job-1', item_id: null, destination_service: 'qobuz',
  destination_account_id: 2, collection: 'playlists', container_id: null,
  destination_id: 'pl-new', preexistence: 'created', state: 'undo_unsupported',
  undo_error: 'qobuz does not allow removing Playlists items',
  undo_attempted_at: '2026-01-01', created_at: '2026-01-01',
}

const undoReport = {
  job_id: 'job-1',
  undone: 1,
  failed: 0,
  unsupported: 1,
  skipped_preexisting: 1,
  skipped_unknown: 0,
  skipped_already_undone: 0,
  skipped_account_missing: 0,
  items: [
    { journal_id: 1, collection: 'tracks', destination_id: 'qb-new', state: 'undone', error: null },
    { journal_id: 3, collection: 'playlists', destination_id: 'pl-new', state: 'undo_unsupported', error: 'qobuz does not allow removing Playlists items' },
  ],
}

async function setup() {
  const writes = { undo: 0 }
  let undoDone = false
  mockInvoke((cmd) => {
    if (cmd === 'get_service_statuses') return statuses
    if (cmd === 'get_accounts') return accounts
    if (cmd === 'get_migration_destinations') return ['qobuz', 'tidal']
    if (cmd === 'get_migration_capabilities') return capabilities
    if (cmd === 'get_migration_history') return [job]
    if (cmd === 'get_migration_details') return job
    if (cmd === 'get_migration_items_by_status') return []
    if (cmd === 'get_migration_templates') return []
    if (cmd === 'get_migration_journal') {
      return undoDone
        ? [createdEntry, preexistingEntry, unsupportedEntry].map(entry => entry.id === 1 ? { ...entry, state: 'undone' } : entry)
        : [createdEntry, preexistingEntry, unsupportedEntry]
    }
    if (cmd === 'undo_migration') {
      writes.undo++
      undoDone = true
      return undoReport
    }
    return []
  })
  const wrapper = mount(MigrationView, { global: { stubs: { transition: true, teleport: true } } })
  await flushPromises()
  return { wrapper, writes }
}

async function openDetails(wrapper: VueWrapper) {
  const details = wrapper.findAll('button').find(button => button.text() === 'Details')
  expect(details, 'history row must expose a Details button').toBeTruthy()
  await details!.trigger('click')
  await flushPromises()
}

describe('migration journal and best-effort undo', () => {
  beforeEach(() => {
    resetMocks()
    vi.clearAllMocks()
    confirmMock.mockReset()
  })

  it('lists destination and account, and labels non-undoable rows honestly', async () => {
    const { wrapper } = await setup()
    await openDetails(wrapper)

    const journal = wrapper.find('[data-testid="migration-journal"]')
    expect(journal.exists()).toBe(true)
    expect(journal.text()).toContain('Qobuz')
    expect(journal.text()).toContain('Qobuz Dest')
    expect(journal.text()).toContain('qb-new')

    const created = wrapper.find('[data-testid="journal-entry-1"]')
    expect(created.text()).toContain('Created')
    expect(created.text()).not.toContain('Removed')

    const preexisting = wrapper.find('[data-testid="journal-entry-2"]')
    expect(preexisting.text()).toContain('Already existed — kept')
    expect(preexisting.text()).not.toContain('Removed')

    const unsupported = wrapper.find('[data-testid="journal-entry-3"]')
    expect(unsupported.text()).toContain('Not supported')
    expect(unsupported.text()).toContain('does not allow removing')
    expect(unsupported.text()).not.toContain('Removed')

    // Only the active, account-backed row the job created is offered.
    expect(wrapper.find('[data-testid="undo-migration-btn"]').text()).toContain('Undo created (1)')
  })

  it('requires confirmation, then reports the outcome per item', async () => {
    const { wrapper, writes } = await setup()
    await openDetails(wrapper)

    confirmMock.mockResolvedValueOnce(false)
    await wrapper.find('[data-testid="undo-migration-btn"]').trigger('click')
    await flushPromises()
    expect(confirmMock).toHaveBeenCalledTimes(1)
    expect(writes.undo).toBe(0)

    confirmMock.mockResolvedValueOnce(true)
    await wrapper.find('[data-testid="undo-migration-btn"]').trigger('click')
    await flushPromises()
    expect(writes.undo).toBe(1)

    const report = wrapper.find('[data-testid="undo-report"]')
    expect(report.exists()).toBe(true)
    expect(report.text()).toContain('1 removed')
    expect(report.text()).toContain('1 not supported by the provider')
    expect(report.text()).toContain('1 kept because they already existed')

    expect(wrapper.find('[data-testid="journal-entry-1"]').text()).toContain('Removed')
    expect(wrapper.find('[data-testid="journal-entry-2"]').text()).toContain('Already existed — kept')
    expect(wrapper.find('[data-testid="journal-entry-3"]').text()).toContain('Not supported')
    expect(wrapper.find('[data-testid="undo-migration-btn"]').attributes('disabled')).toBeDefined()
  })
})
