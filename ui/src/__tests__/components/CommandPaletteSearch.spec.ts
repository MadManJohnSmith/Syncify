/** X-07 scopes and accents, C-45b primary/secondary actions of a palette track. */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import CommandPalette from '@/components/CommandPalette.vue'
import * as libraryApi from '@/api/library'

const push = vi.fn()
vi.mock('vue-router', () => ({ useRouter: () => ({ push }) }))
const play = vi.fn().mockResolvedValue(undefined)
const closeFullscreen = vi.fn()
vi.mock('@/composables/usePlayer', () => ({
  usePlayer: () => ({ play, closeFullscreen }),
}))
vi.mock('@/api/library', () => ({ searchTracks: vi.fn() }))

async function type(value: string) {
  const input = document.body.querySelector('input') as HTMLInputElement
  input.value = value
  input.dispatchEvent(new Event('input'))
  await vi.advanceTimersByTimeAsync(200)
  await flushPromises()
  return input
}

async function openPalette() {
  const wrapper = mount(CommandPalette, { attachTo: document.body })
  ;(wrapper.vm as any).open()
  await flushPromises()
  return wrapper
}

describe('CommandPalette search', () => {
  beforeEach(() => {
    vi.useFakeTimers()
    localStorage.clear()
    vi.mocked(libraryApi.searchTracks).mockResolvedValue({
      tracks: [{ id: 7, title: 'Hoppípolla', artist_name: 'Sigur Rós', album_name: 'Takk', cover_art_url: null }],
      total: 1,
      offset: 0,
      limit: 100,
      has_more: false,
    } as any)
  })

  afterEach(() => {
    vi.useRealTimers()
    vi.clearAllMocks()
    document.body.innerHTML = ''
  })

  it('sends the text as typed and scopes @ and #', async () => {
    const wrapper = await openPalette()
    await type('AC/DC Björk')
    expect(libraryApi.searchTracks).toHaveBeenLastCalledWith('AC/DC Björk')
    await type('@Sigur Rós')
    expect(libraryApi.searchTracks).toHaveBeenLastCalledWith('Sigur Rós', undefined, undefined, 'artist')
    await type('#ambient')
    expect(libraryApi.searchTracks).toHaveBeenLastCalledWith('ambient', undefined, undefined, 'genre')
    wrapper.unmount()
  })

  it('plays with Enter and shows in Library with Shift+Enter', async () => {
    const wrapper = await openPalette()
    let input = await type('hop')
    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }))
    await flushPromises()
    expect(play).toHaveBeenCalledWith(expect.objectContaining({ id: 7 }))
    expect(push).not.toHaveBeenCalled()

    ;(wrapper.vm as any).open()
    await flushPromises()
    input = await type('hopp')
    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', shiftKey: true, bubbles: true }))
    await flushPromises()
    expect(push).toHaveBeenCalledWith({ path: '/library', query: { track: 7 } })
    expect(play).toHaveBeenCalledTimes(1)
    wrapper.unmount()
  })

  it('never plays the previous query while the new one is pending', async () => {
    const wrapper = await openPalette()
    const input = await type('hop')

    let resolve!: (value: any) => void
    vi.mocked(libraryApi.searchTracks).mockReturnValueOnce(new Promise(r => { resolve = r }) as any)
    input.value = 'muse'
    input.dispatchEvent(new Event('input'))
    await flushPromises()

    // Enter inside the debounce searches now; a second one waits for it.
    const enter = () => input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }))
    enter()
    enter()
    await flushPromises()
    expect(libraryApi.searchTracks).toHaveBeenLastCalledWith('muse')
    expect(play).not.toHaveBeenCalled()

    resolve({ tracks: [{ id: 8, title: 'Uprising', artist_name: 'Muse' }], total: 1 })
    await flushPromises()
    enter()
    await flushPromises()
    expect(play).toHaveBeenCalledWith(expect.objectContaining({ id: 8 }))
    wrapper.unmount()
  })

  it('leaves the full player when a navigation result is chosen', async () => {
    const wrapper = await openPalette()
    await type('Go to Downloads')
    document.body.querySelector<HTMLElement>('.result-nav')?.click()
    await flushPromises()
    expect(push).toHaveBeenCalledWith('/downloads')
    expect(closeFullscreen).toHaveBeenCalled()
    wrapper.unmount()
  })
})

