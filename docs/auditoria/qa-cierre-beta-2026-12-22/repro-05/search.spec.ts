import { describe, it, expect, vi, afterEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import SearchView from '@/views/SearchView.vue'
import * as libraryApi from '@/api/library'

vi.mock('vue-router', () => ({ useRouter: () => ({ push: vi.fn() }) }))
vi.mock('@/composables/usePlayer', () => ({ usePlayer: () => ({ play: vi.fn() }) }))
vi.mock('@/api/library', async (orig) => ({ ...(await orig<typeof import('@/api/library')>()), searchTracks: vi.fn() }))

function deferred<T>() { let resolve!: (v: T) => void; const promise = new Promise<T>(r => { resolve = r }); return { promise, resolve } }
const page = (title: string) => ({ tracks: [{ id: 1, title, artist_name: 'A', album_name: 'B', duration_ms: 1000 }], total: 1, offset: 0, limit: 50, has_more: false }) as any
const modal = () => document.body.querySelector('[data-testid="search-modal"]') as HTMLElement

describe('audit Ctrl+F modal', () => {
  afterEach(() => { vi.useRealTimers(); document.body.innerHTML = ''; vi.clearAllMocks() })

  it('X-04 clearing while a request is in flight brings the old results back under an empty box', async () => {
    vi.useFakeTimers()
    const d = deferred<any>()
    vi.mocked(libraryApi.searchTracks).mockReturnValueOnce(d.promise)
    mount(SearchView)
    await flushPromises()
    const input = modal().querySelector('input[type="text"]') as HTMLInputElement
    input.value = 'abc'; input.dispatchEvent(new Event('input'))
    await vi.advanceTimersByTimeAsync(500)
    input.value = ''; input.dispatchEvent(new Event('input'))
    d.resolve(page('Stale Hit'))
    await flushPromises()
    expect(input.value).toBe('')
    expect(modal().textContent).toContain('Stale Hit')
  })

  it('X-04 an older slow response overwrites a newer one', async () => {
    vi.useFakeTimers()
    const older = deferred<any>(); const newer = deferred<any>()
    vi.mocked(libraryApi.searchTracks).mockReturnValueOnce(older.promise).mockReturnValueOnce(newer.promise)
    mount(SearchView)
    await flushPromises()
    const input = modal().querySelector('input[type="text"]') as HTMLInputElement
    input.value = 'old'; input.dispatchEvent(new Event('input'))
    await vi.advanceTimersByTimeAsync(500)
    input.value = 'new'; input.dispatchEvent(new Event('input'))
    await vi.advanceTimersByTimeAsync(500)
    newer.resolve(page('Newer Hit')); await flushPromises()
    older.resolve(page('Older Hit')); await flushPromises()
    expect(modal().textContent).toContain('Older Hit')
    expect(modal().textContent).not.toContain('Newer Hit')
  })

  it('X-03 asks for 50 and shows the list length, not the total', async () => {
    vi.useFakeTimers()
    vi.mocked(libraryApi.searchTracks).mockResolvedValueOnce({ ...page('Hit'), total: 900 })
    mount(SearchView)
    await flushPromises()
    const input = modal().querySelector('input[type="text"]') as HTMLInputElement
    input.value = 'love'; input.dispatchEvent(new Event('input'))
    await vi.advanceTimersByTimeAsync(500); await flushPromises()
    expect(vi.mocked(libraryApi.searchTracks).mock.calls[0].slice(1)).toEqual([0, 50])
    expect(modal().textContent).not.toContain('900')
  })
})
