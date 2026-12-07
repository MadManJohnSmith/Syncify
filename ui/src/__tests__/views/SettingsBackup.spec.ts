/**
 * Backup sin secretos (issue #92, ADR-0007 decisión 11).
 *
 * Contrato de la vista:
 *  - El texto dice explícitamente que las credenciales y los perfiles de
 *    webview NO viajan en el backup.
 *  - Si la restauración devuelve cuentas sin credenciales
 *    (`accounts_awaiting_reauth`), se avisa y se ofrece reautenticar en
 *    Accounts. La biblioteca restaurada se conserva.
 *  - La vista solo habla por el wrapper de la API (`import_library`), nunca
 *    invoca comandos desde el componente.
 */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import { mockInvoke, resetMocks } from '../setup'
import SettingsBackup from '@/views/settings/SettingsBackup.vue'

const invoked: Array<{ command: string; args?: Record<string, unknown> }> = []

function mountBackup(): VueWrapper {
  return mount(SettingsBackup, {
    global: {
      stubs: {
        RouterLink: {
          props: ['to'],
          template: '<a :href="to"><slot /></a>',
        },
      },
    },
  })
}

async function restoreBackup(wrapper: VueWrapper): Promise<void> {
  await wrapper.get('input[type="text"]').setValue('/tmp/syncify-backup.json')
  const restore = wrapper
    .findAll('button')
    .find(button => button.text().includes('Restore Backup'))
  expect(restore).toBeDefined()
  await restore!.trigger('click')
  await flushPromises()

  const confirm = wrapper
    .findAll('button')
    .find(button => button.text().includes('Yes, Restore Now'))
  expect(confirm).toBeDefined()
  await confirm!.trigger('click')
  await flushPromises()
}

beforeEach(() => {
  resetMocks()
  vi.clearAllMocks()
  invoked.length = 0
  localStorage.clear()
  mockInvoke((command, args) => {
    invoked.push({ command, args: args as Record<string, unknown> })
    if (command === 'import_library') {
      return {
        tracks_imported: 3,
        albums_imported: 1,
        artists_imported: 1,
        playlists_imported: 0,
        favorites_restored: 2,
        settings_rows_restored: 4,
        accounts_restored: 1,
        accounts_awaiting_reauth: ['tidal'],
        message: 'Successfully imported 3 tracks; 1 account(s) await re-authentication: tidal',
      }
    }
    if (command === 'export_library') {
      return {
        file_path: '/tmp/syncify-backup.json',
        tracks_count: 3,
        albums_count: 1,
        artists_count: 1,
        playlists_count: 0,
        file_size_bytes: 2048,
        checksum: 'a'.repeat(64),
      }
    }
    return null
  })
})

describe('SettingsBackup — backup sin secretos y reautenticación', () => {

  it('tolerates a persisted import result from before the reauth field existed', () => {
    localStorage.setItem(
      'syncify_last_backup_import',
      JSON.stringify({
        tracks_imported: 1,
        albums_imported: 0,
        artists_imported: 0,
        playlists_imported: 0,
        favorites_restored: 0,
        message: 'Legacy import result',
      }),
    )

    const wrapper = mountBackup()

    expect(wrapper.text()).toContain('Legacy import result')
    expect(wrapper.find('[data-testid="backup-awaiting-reauth"]').exists()).toBe(false)
  })
})
