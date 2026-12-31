/** Límites de la cuarentena de descargas (#891, #675): nada se borra sin confirmar las cifras. */
import { beforeEach, describe, expect, it } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { invoke } from '@tauri-apps/api/core'
import RejectedDownloadsSection from '@/components/settings/RejectedDownloadsSection.vue'
import { useDialog } from '@/composables/useToast'
import { resetLiveAnnouncer, useLiveAnnouncer } from '@/composables/useLiveAnnouncer'
import { mockInvoke, resetMocks } from '../setup'

const GIB = 1024 ** 3
let saved = { max_age_days: 0, max_size_gb: 0 }
let files = 329

function mockBackend(removal: Record<string, unknown> = { removed_files: 120, removed_bytes: 2 * GIB, errors: [] }) {
  const commands: Record<string, (args: any) => unknown> = {
    get_rejected_downloads_status: (args: { maxAgeDays: number | null, maxSizeGb: number | null }) => {
      const policy = {
        max_age_days: args.maxAgeDays ?? saved.max_age_days,
        max_size_gb: args.maxSizeGb ?? saved.max_size_gb,
      }
      const expires = policy.max_age_days > 0 || policy.max_size_gb > 0
      return {
        files,
        bytes: files ? 4.5 * GIB : 0,
        oldest_at: files ? 1764763200 : null,
        expired_files: expires ? 120 : 0,
        expired_bytes: expires ? 2 * GIB : 0,
        policy,
        folder: '/Music/.syncify-quarantine',
      }
    },
    save_rejected_downloads_limits: (args: { maxAgeDays: number, maxSizeGb: number }) => {
      saved = { max_age_days: args.maxAgeDays, max_size_gb: args.maxSizeGb }
      return removal
    },
    delete_rejected_downloads: () => {
      files = 0
      return removal
    },
  }
  mockInvoke(async (command, args) => commands[command]?.(args) as never)
}

function calls(command: string) {
  return (invoke as unknown as { mock: { calls: [string, unknown][] } }).mock.calls.filter(call => call[0] === command)
}

async function mountSection() {
  const wrapper = mount(RejectedDownloadsSection)
  await flushPromises()
  return wrapper
}

describe('RejectedDownloadsSection.vue', () => {
  beforeEach(() => {
    resetMocks()
    saved = { max_age_days: 0, max_size_gb: 0 }
    files = 329
    mockBackend()
  })

  it('shows what is kept and starts without limits', async () => {
    const wrapper = await mountSection()
    expect(wrapper.get('[data-testid="rejected-summary"]').text()).toMatch(/329 files, 4\.50 GB, oldest from Dec \d, 2025/)
    expect((wrapper.get('[data-testid="rejected-max-age"] select').element as HTMLSelectElement).value).toBe('0')
    expect(calls('save_rejected_downloads_limits')).toHaveLength(0)
  })

  it('does not save a limit that deletes files until the user confirms the figures', async () => {
    const wrapper = await mountSection()
    const dialog = useDialog()
    const select = wrapper.get('[data-testid="rejected-max-age"] select')

    await select.setValue('30')
    await flushPromises()
    expect(dialog.activeDialog.value?.message).toContain('120 files (2.00 GB)')
    expect(dialog.activeDialog.value?.variant).toBe('danger')
    dialog.resolveDialog(null)
    await flushPromises()
    expect(calls('save_rejected_downloads_limits')).toHaveLength(0)
    expect((select.element as HTMLSelectElement).value).toBe('0')

    await select.setValue('30')
    await flushPromises()
    dialog.resolveDialog('confirm')
    await flushPromises()
    expect(calls('save_rejected_downloads_limits')).toEqual([
      ['save_rejected_downloads_limits', { maxAgeDays: 30, maxSizeGb: 0 }],
    ])
    expect((select.element as HTMLSelectElement).value).toBe('30')
  })

  it('deletes everything only after confirming, and shows what could not be deleted', async () => {
    mockBackend({ removed_files: 328, removed_bytes: 4 * GIB, errors: ['/Music/a.flac: Permission denied'] })
    const wrapper = await mountSection()
    const dialog = useDialog()

    await wrapper.get('[data-testid="rejected-delete-all"]').trigger('click')
    await flushPromises()
    expect(calls('delete_rejected_downloads')).toHaveLength(0)
    dialog.resolveDialog('confirm')
    await flushPromises()

    expect(calls('delete_rejected_downloads')).toHaveLength(1)
    expect(wrapper.get('.error-message').text()).toContain('Could not delete 1 file')
    expect(useLiveAnnouncer().assertiveMessage.value).toContain('Could not delete 1 file')
    resetLiveAnnouncer()
    expect(wrapper.get('[data-testid="rejected-summary"]').text()).toBe('No rejected files.')
    expect((wrapper.get('[data-testid="rejected-delete-all"]').element as HTMLButtonElement).disabled).toBe(true)
  })
})
