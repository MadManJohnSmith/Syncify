/**
 * M-06 / M-09 / M-10 / M-11: el historial de Migrate muestra los estados reales
 * y no deja reintentar, borrar ni deshacer un trabajo que sigue en marcha.
 * Reintentar pide confirmar nombrando la cuenta de destino y muestra el error real.
 */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'

const confirmMock = vi.hoisted(() => vi.fn<(...args: unknown[]) => Promise<boolean>>())
const toastMocks = vi.hoisted(() => ({ success: vi.fn(), error: vi.fn(), info: vi.fn(), warning: vi.fn() }))
vi.mock('@/composables/useToast', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/composables/useToast')>()
  return { ...actual, confirm: confirmMock, useToast: () => toastMocks }
})

import MigrationView from '@/views/MigrationView.vue'
import { mockInvoke, resetMocks } from '../setup'

const statuses = ['spotify', 'qobuz'].map(name => ({
  name, connected: true, account_email: null, library_count: 3,
  favorites_count: 3, playlists_count: 0, last_synced: null, credentials_invalid: false,
}))

function job(id: string, status: string, completed: number, failed: number, total = 4) {
  return {
    id, source_service: 'spotify', destination_service: 'qobuz',
    source_account_id: 1, destination_account_id: 2, source_playlist_ids: null,
    collections: null, options: '{}', status, total_items: total,
    completed_items: completed, failed_items: failed, skipped_items: 0,
    started_at: null, completed_at: null, error_message: null, created_at: '2026-01-01T00:00:00Z',
  }
}

const jobs = [
  job('job-running', 'running', 1, 0),
  job('job-partial', 'completed', 3, 1),
  job('job-allfail', 'completed', 0, 4),
  job('job-cancelled', 'cancelled', 1, 0),
]

const defaultAccounts = [
  {
    id: 1,
    service_id: 1,
    service_name: 'spotify',
    display_name: 'Ana Spotify',
    email: 'ana@spotify.com',
    is_active: true,
    last_synced: null,
    created_at: null,
    credentials_invalid: false,
  },
  {
    id: 2,
    service_id: 2,
    service_name: 'qobuz',
    display_name: 'Ana Qobuz',
    email: 'an•••@qobuz.com',
    is_active: true,
    last_synced: null,
    created_at: null,
    credentials_invalid: false,
  },
]

async function setup(opts: { retryError?: string; accounts?: typeof defaultAccounts } = {}) {
  const calls: string[] = []
  const accounts = opts.accounts ?? defaultAccounts
  mockInvoke((cmd) => {
    calls.push(cmd)
    if (cmd === 'get_service_statuses') return statuses
    if (cmd === 'get_accounts') return accounts
    if (cmd === 'get_migration_destinations') return ['qobuz']
    if (cmd === 'get_migration_capabilities') return []
    if (cmd === 'get_migration_history') return jobs
    if (cmd === 'get_migration_templates') return []
    if (cmd === 'retry_failed_items') {
      if (opts.retryError) throw new Error(opts.retryError)
      return 1
    }
    return []
  })
  const wrapper = mount(MigrationView, { global: { stubs: { transition: true, teleport: true } } })
  await flushPromises()
  return { wrapper, calls }
}

describe('historial de Migrate', () => {
  beforeEach(() => {
    resetMocks()
    vi.clearAllMocks()
    confirmMock.mockReset()
  })

  it('muestra Running, Partial, Failed y Cancelled según el estado y los conteos', async () => {
    const { wrapper } = await setup()
    const chips = wrapper.findAll('[data-testid="migration-status"]').map(c => c.text())
    expect(chips).toEqual(['Running', 'Partial', 'Failed', 'Cancelled'])
  })

  it('un trabajo en marcha no se puede reintentar ni borrar', async () => {
    const { wrapper } = await setup()
    const retry = wrapper.findAll('[data-testid="migration-retry"]')
    const del = wrapper.findAll('[data-testid="migration-delete"]')
    expect(retry[0].attributes('disabled')).toBeDefined()
    expect(del[0].attributes('disabled')).toBeDefined()
    expect(retry[1].attributes('disabled')).toBeUndefined()
    expect(del[1].attributes('disabled')).toBeUndefined()
  })

  it('reintentar confirma nombrando la cuenta de destino y no escribe si se cancela', async () => {
    const { wrapper, calls } = await setup()
    confirmMock.mockResolvedValueOnce(false)
    await wrapper.findAll('[data-testid="migration-retry"]')[1].trigger('click')
    await flushPromises()
    const promptText = String(confirmMock.mock.calls[0][0])
    expect(promptText).toMatch(/Qobuz \(Ana Qobuz \(an•••@qobuz\.com\)\)/)
    expect(promptText).not.toMatch(/account 2/)
    expect(calls.includes('retry_failed_items')).toBe(false)
  })

  it('reintentar usa un rótulo limpio cuando la cuenta histórica ya no existe', async () => {
    const { wrapper, calls } = await setup({ accounts: [] })
    confirmMock.mockResolvedValueOnce(false)
    await wrapper.findAll('[data-testid="migration-retry"]')[1].trigger('click')
    await flushPromises()
    const promptText = String(confirmMock.mock.calls[0][0])
    expect(promptText).toMatch(/Qobuz \(removed account\)/)
    expect(promptText).not.toMatch(/account 2/)
    expect(calls.includes('retry_failed_items')).toBe(false)
  })

  it('un reintento que falla muestra el motivo real', async () => {
    const { wrapper } = await setup({ retryError: 'Destination account 2 for qobuz is unavailable' })
    confirmMock.mockResolvedValueOnce(true)
    await wrapper.findAll('[data-testid="migration-retry"]')[1].trigger('click')
    await flushPromises()
    expect(toastMocks.error).toHaveBeenCalledWith('Could not retry the migration', 'Destination account 2 for qobuz is unavailable')
  })

  it('exports unmatched CSV from Migration Details modal and treats cancelled dialog as no-op', async () => {
    const invokeCalls: { cmd: string; args: unknown }[] = []
    let saveChoice: { path: string; grantToken: string } | null = {
      path: '/tmp/unmatched-spotify-to-qobuz.csv',
      grantToken: 'grant-mig-1',
    }
    mockInvoke((cmd, args) => {
      invokeCalls.push({ cmd, args })
      if (cmd === 'get_service_statuses') return statuses
      if (cmd === 'get_accounts') return defaultAccounts
      if (cmd === 'get_migration_destinations') return ['qobuz']
      if (cmd === 'get_migration_capabilities') return []
      if (cmd === 'get_migration_history') return [job('job-partial', 'completed', 3, 1)]
      if (cmd === 'get_migration_templates') return []
      if (cmd === 'get_migration_item_summary') {
        return {
          total: 1,
          matched: 0,
          failed: 1,
          skipped: 0,
          manual_matched: 0,
          transferred_by_kind: {},
        }
      }
      if (cmd === 'get_migration_items_page') {
        return {
          items: [
            {
              id: 11,
              job_id: 'job-partial',
              source_track_id: 'sp-11',
              source_track_title: 'Missing Song',
              source_track_artist: 'Artist X',
              source_track_album: 'Album X',
              source_playlist_id: null,
              source_playlist_name: 'My Mix',
              kind: 'track',
              destination_track_id: null,
              match_confidence: null,
              match_method: null,
              status: 'failed',
              error_message: 'Not found',
              processed_at: null,
              created_at: '2026-01-01T00:00:00Z',
            },
          ],
          total: 1,
          has_more: false,
        }
      }
      if (cmd === 'get_migration_items_by_status') {
        return [
          {
            id: 11,
            job_id: 'job-partial',
            source_track_id: 'sp-11',
            source_track_title: 'Missing Song',
            source_track_artist: 'Artist X',
            source_track_album: 'Album X',
            source_playlist_id: null,
            source_playlist_name: 'My Mix',
            kind: 'track',
            destination_track_id: null,
            match_confidence: null,
            match_method: null,
            status: 'failed',
            error_message: 'Not found',
            processed_at: null,
            created_at: '2026-01-01T00:00:00Z',
          },
        ]
      }
      if (cmd === 'get_migration_journal') return []
      if (cmd === 'pick_save_file_path') return saveChoice
      if (cmd === 'export_migration_unmatched_csv') {
        const rec = args as Record<string, unknown>
        return {
          job_id: rec.jobId,
          item_count: 1,
          failed_count: 1,
          skipped_count: 0,
          file_path: rec.filePath,
          bytes_written: 96,
        }
      }
      return []
    })

    const wrapper = mount(MigrationView, { global: { stubs: { transition: true, teleport: true } } })
    await flushPromises()

    const detailsBtn = wrapper.findAll('button').find(b => b.text().trim() === 'Details')
    expect(detailsBtn).toBeDefined()
    await detailsBtn!.trigger('click')
    await flushPromises()

    const exportBtn = wrapper.find('[data-testid="export-unmatched-csv-btn"]')
    expect(exportBtn.exists()).toBe(true)
    await exportBtn.trigger('click')
    await flushPromises()

    const exportCalls = invokeCalls.filter(c => c.cmd === 'export_migration_unmatched_csv')
    expect(exportCalls).toHaveLength(1)
    expect(exportCalls[0].args).toEqual({
      jobId: 'job-partial',
      filePath: '/tmp/unmatched-spotify-to-qobuz.csv',
      grantToken: 'grant-mig-1',
    })
    expect(toastMocks.success).toHaveBeenCalledTimes(1)

    // Cancelled dialog is a no-op.
    saveChoice = null
    await exportBtn.trigger('click')
    await flushPromises()
    expect(invokeCalls.filter(c => c.cmd === 'export_migration_unmatched_csv')).toHaveLength(1)
  })

  it('multi-source view-details opens the details modal with failed items expanded', async () => {
    const invokeCalls: Array<{ cmd: string; args: Record<string, unknown> }> = []
    mockInvoke((cmd, args) => {
      invokeCalls.push({ cmd, args: (args ?? {}) as Record<string, unknown> })
      if (cmd === 'get_service_statuses') return statuses
      if (cmd === 'get_accounts') return defaultAccounts
      if (cmd === 'get_migration_destinations') return ['qobuz']
      if (cmd === 'get_migration_capabilities') return []
      if (cmd === 'get_migration_history') return [job('job-partial', 'completed', 3, 1)]
      if (cmd === 'get_migration_templates') return []
      if (cmd === 'get_migration_details') return job('job-partial', 'completed', 3, 1)
      if (cmd === 'get_migration_item_summary') {
        return { total: 4, completed: 3, failed: 1, skipped: 0, manual_matched: 0, pending: 0 }
      }
      if (cmd === 'get_migration_items_page') {
        return {
          items: [
            {
              id: 77,
              job_id: 'job-partial',
              source_track_id: 'sp-77',
              source_track_title: 'Failed Song',
              source_track_artist: 'Artist',
              source_track_album: 'Album',
              status: 'failed',
              error_message: 'Not found on Qobuz',
            },
          ],
          total: 1,
          has_more: false,
        }
      }
      if (cmd === 'get_migration_journal') return []
      return []
    })

    const wrapper = mount(MigrationView, { global: { stubs: { transition: true, teleport: true } } })
    await flushPromises()

    // Switch to Multi-source tab
    const multiTab = wrapper.findAll('[role="tab"]').find(t => t.text().includes('Multi-source'))
    expect(multiTab).toBeDefined()
    await multiTab!.trigger('click')
    await flushPromises()

    const panel = wrapper.findComponent({ name: 'MigrationMultiSourcePanel' })
    expect(panel.exists()).toBe(true)
    panel.vm.$emit('view-details', {
      jobId: 'job-partial',
      source: 'spotify',
      sourceAccountId: 1,
      dest: 'qobuz',
      destinationAccountId: 2,
      totalCount: 4,
      successCount: 3,
      failedCount: 1,
      skippedCount: 0,
      status: 'completed',
      expandFailed: true,
    })
    await flushPromises()

    const failedPageCall = invokeCalls.find(c => c.cmd === 'get_migration_items_page' && c.args.filter === 'failed')
    expect(failedPageCall).toBeDefined()
    expect(failedPageCall?.args.jobId).toBe('job-partial')
    expect(wrapper.text()).toMatch(/Failed Song/)
  })
})
