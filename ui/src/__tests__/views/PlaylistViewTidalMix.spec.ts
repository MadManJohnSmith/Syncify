/**
 * Importar un mix de Tidal por URL desde el diálogo de playlists: solo entra
 * ese mix, la playlist se abre y un fallo deja el motivo y la URL a la vista.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import PlaylistView from '@/views/PlaylistView.vue'
import { isTidalMixUrl } from '@/api/playlists'
import { useToast } from '@/composables/useToast'
import { mockInvoke, resetMocks } from '../setup'

vi.mock('vue-router', () => ({
  useRouter: () => ({ push: vi.fn(), back: vi.fn(), replace: vi.fn() }),
  useRoute: () => ({ query: {}, params: {} }),
}))

const MIX_URL = 'https://tidal.com/browse/mix/001cef7389daa048adc4e5f9f1c7fd?u'
const mixPlaylist = { id: 7, name: 'My Mix 1', track_count: 2, account_id: 1, is_smart: false }

async function importUrl(url: string, importMix: () => unknown) {
  const calls: { cmd: string; args: any }[] = []
  let imported = false
  mockInvoke(((cmd: string, args: any) => {
    calls.push({ cmd, args })
    if (cmd === 'get_playlists') return imported ? [mixPlaylist] : []
    if (cmd === 'import_tidal_mix') {
      const result = importMix()
      imported = true
      return result
    }
    if (cmd === 'get_local_playlist_tracks') return { tracks: [], total: 0, offset: 0, limit: 500, has_more: false }
    return undefined
  }) as any)
  const wrapper = mount(PlaylistView, { attachTo: document.body })
  await flushPromises()
  await wrapper.findAll('button').find(button => button.text().includes('Import'))!.trigger('click')
  await flushPromises()
  const input = document.querySelector<HTMLInputElement>('#import-playlist-url')!
  input.value = url
  input.dispatchEvent(new Event('input'))
  await flushPromises()
  const submit = [...document.querySelectorAll<HTMLButtonElement>('button.btn--primary')]
    .find(button => button.textContent?.trim() === 'Import')!
  submit.click()
  await flushPromises()
  return { wrapper, calls }
}

describe('PlaylistView: mixes de Tidal por URL', () => {
  beforeEach(() => {
    resetMocks()
    document.body.innerHTML = ''
  })
  afterEach(() => { document.body.innerHTML = '' })

  it('reconoce un mix y no confunde una playlist ni otro dominio', () => {
    expect([
      MIX_URL,
      'tidal.com/mix/001cef',
      'https://listen.tidal.com/mix/001cef/u',
      'https://tidal.com/playlist/1b418bb8',
      'https://nottidal.com/mix/001cef',
      'https://tidal.com/mix/',
    ].map(isTidalMixUrl)).toEqual([true, true, true, false, false, false])
  })

  it('importa solo el mix y abre su playlist', async () => {
    const { wrapper, calls } = await importUrl(MIX_URL, () => ({
      playlist_id: 7, name: 'My Mix 1', track_count: 2, already_imported: false, changed: true, problems: [],
    }))

    expect(calls.find(call => call.cmd === 'import_tidal_mix')?.args).toEqual({ url: MIX_URL })
    expect(calls.some(call => call.cmd === 'import_tidal_library')).toBe(false)
    expect(calls.some(call => call.cmd === 'get_local_playlist_tracks' && call.args.playlistId === 7)).toBe(true)
    expect(document.querySelector('#import-playlist-url')).toBeNull()
    wrapper.unmount()
  })

  it('si Tidal no lo devuelve, conserva la URL y muestra el motivo completo', async () => {
    const reason = 'Tidal did not return this mix. It may have expired or belong to another account (Tidal API error 404).'
    const { wrapper } = await importUrl(MIX_URL, () => { throw new Error(reason) })

    expect(document.querySelector<HTMLInputElement>('#import-playlist-url')?.value).toBe(MIX_URL)
    expect(useToast().toasts.value.some(toast => toast.type === 'error' && JSON.stringify(toast).includes(reason))).toBe(true)
    wrapper.unmount()
  })
})
