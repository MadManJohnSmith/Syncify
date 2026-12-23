import { afterEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import CommandPalette from '@/components/CommandPalette.vue'
import * as libraryApi from '@/api/library'

vi.mock('vue-router', () => ({ useRouter: () => ({ push: vi.fn() }) }))
vi.mock('@/api/library', () => ({ searchTracks: vi.fn().mockResolvedValue({ tracks: [], total: 0, offset: 0, limit: 10, has_more: false }) }))

async function typed(text: string) {
  vi.useFakeTimers()
  const wrapper = mount(CommandPalette, { attachTo: document.body })
  wrapper.vm.open(); await flushPromises()
  const input = document.body.querySelector('input') as HTMLInputElement
  input.value = text; input.dispatchEvent(new Event('input'))
  await vi.advanceTimersByTimeAsync(250); await flushPromises()
  return vi.mocked(libraryApi.searchTracks).mock.calls.map(c => c[0])
}

describe('audit Ctrl+K query rewrite', () => {
  afterEach(() => { vi.useRealTimers(); vi.clearAllMocks(); document.body.innerHTML = '' })
  it('X-07 Sigur Rós', async () => { const q = await typed('Sigur Rós'); console.log('SENT', JSON.stringify(q)); expect(q.join('|')).not.toContain('Rós') })
  it('X-07 Björk', async () => { const q = await typed('Björk'); console.log('SENT', JSON.stringify(q)); expect(q.join('|')).not.toContain('Björk') })
  it('X-07 AC/DC', async () => { const q = await typed('AC/DC'); console.log('SENT', JSON.stringify(q)); expect(q.join('|')).not.toContain('/') })
  it('X-07 Japanese text sends nothing', async () => { const q = await typed('坂本龍一'); console.log('SENT', JSON.stringify(q)); expect(q.filter(Boolean).every(s => !s.includes('坂'))).toBe(true) })
})
