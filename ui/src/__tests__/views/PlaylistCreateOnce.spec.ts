/**
 * P-14: crear una playlist manda «public» al backend y un doble clic en
 * Create no crea dos.
 */
import { describe, it, expect, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import PlaylistView from '@/views/PlaylistView.vue'
import { mockInvoke } from '../setup'

vi.mock('@/composables/usePlayer', () => ({
  usePlayer: () => ({ play: vi.fn(), playNext: vi.fn(), replaceQueueAndPlay: vi.fn() }),
}))

describe('Create Playlist', () => {
  it('sends public and creates only one playlist on a double click', async () => {
    let finish: (value: unknown) => void = () => {}
    const creates: Array<Record<string, unknown>> = []
    mockInvoke((cmd, args) => {
      if (cmd === 'get_playlists') return []
      if (cmd === 'create_playlist') {
        creates.push(args as Record<string, unknown>)
        return new Promise((resolve) => { finish = resolve })
      }
      return null
    })
    const wrapper = mount(PlaylistView, { attachTo: document.body })
    await flushPromises()
    await wrapper.findAll('button').find(b => b.text().includes('New') || b.text().includes('Create Playlist'))!.trigger('click')
    await flushPromises()
    const name = document.querySelector('input[placeholder="My Playlist"]') as HTMLInputElement | null
      ?? (document.querySelector('[role="dialog"] input[type="text"]') as HTMLInputElement)
    name.value = 'Road trip'
    name.dispatchEvent(new Event('input'))
    const publicBox = document.querySelector('[role="dialog"] input[type="checkbox"]') as HTMLInputElement
    publicBox.checked = true
    publicBox.dispatchEvent(new Event('change'))
    await flushPromises()
    const submit = document.querySelector('[data-testid="create-playlist-submit"]') as HTMLButtonElement
    submit.click()
    submit.click()
    await flushPromises()
    expect(creates).toHaveLength(1)
    expect(creates[0].isPublic).toBe(true)
    finish(5)
    await flushPromises()
    wrapper.unmount()
  })
})
