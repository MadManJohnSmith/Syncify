import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { ref } from 'vue'
import LyricsSyncedLines from '@/components/lyrics/LyricsSyncedLines.vue'

const lines = [0, 10, 20, 30].map(t => ({ t, label: `00:${t}`, text: `Line ${t}` }))
const original = Element.prototype.scrollIntoView

describe('LyricsSyncedLines', () => {
  let scrolled: Array<[string | undefined, unknown]>

  beforeEach(() => {
    scrolled = []
    Element.prototype.scrollIntoView = vi.fn(function (this: HTMLElement, options?: unknown) {
      scrolled.push([this.dataset.lineIndex, options])
    })
  })
  afterEach(() => { Element.prototype.scrollIntoView = original })

  async function mountAt(positionSec: number, autoScroll = true) {
    const position = ref(positionSec)
    mount(LyricsSyncedLines, {
      props: { lines, showTimestamps: false, autoScroll, positionSource: { positionSec: position } },
    })
    await flushPromises()
    return position
  }

  it('abierta en pausa, se coloca en la línea activa sin esperar un tick', async () => {
    const position = await mountAt(21)
    expect(scrolled).toEqual([['2', { behavior: 'auto', block: 'center' }]])

    position.value = 31
    await flushPromises()
    expect(scrolled[1]).toEqual(['3', { behavior: 'smooth', block: 'center' }])
  })

  it('sin auto-scroll no se mueve', async () => {
    await mountAt(21, false)
    expect(scrolled).toEqual([])
  })
})
