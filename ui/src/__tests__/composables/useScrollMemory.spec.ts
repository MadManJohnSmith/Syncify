import { describe, it, expect, beforeEach } from 'vitest'
import { computed, defineComponent, nextTick, ref } from 'vue'
import { mount } from '@vue/test-utils'
import {
  resetScrollMemoryForTests,
  useScrollMemory,
} from '@/composables/useScrollMemory'

const VIEWPORT = 600
const FIRST_PAGE = 100 * 76
const TWO_PAGES = 200 * 76

const Harness = defineComponent({
  setup() {
    const container = ref<HTMLElement | null>(null)
    const key = computed(() => 'scroll-memory-test')
    const { restore, reapply } = useScrollMemory(container, key)
    return { container, restore, reapply }
  },
  template: '<div ref="container" />',
})

function clampedScroll(element: HTMLElement, contentHeight: number) {
  let top = 0
  let height = contentHeight
  Object.defineProperty(element, 'scrollHeight', {
    get: () => height,
    configurable: true,
  })
  Object.defineProperty(element, 'clientHeight', {
    value: VIEWPORT,
    configurable: true,
  })
  Object.defineProperty(element, 'scrollTop', {
    get: () => top,
    set: (next: number) => {
      top = Math.max(0, Math.min(next, height - VIEWPORT))
    },
    configurable: true,
  })
  return {
    setContentHeight(next: number) {
      height = next
    },
    setTop(next: number) {
      top = Math.max(0, Math.min(next, height - VIEWPORT))
    },
    getTop: () => top,
  }
}

beforeEach(() => {
  resetScrollMemoryForTests()
})

describe('#610 — memoria de scroll por consulta y repuesto al crecer la lista', () => {
  it('reaplica la posición guardada cuando llegan más filas', () => {
    const first = mount(Harness)
    const firstScroll = clampedScroll(first.element as HTMLElement, TWO_PAGES)
    firstScroll.setTop(12000)
    first.element.dispatchEvent(new Event('scroll'))
    first.unmount()

    const second = mount(Harness)
    const secondScroll = clampedScroll(second.element as HTMLElement, FIRST_PAGE)
    ;(second.vm as unknown as { restore: () => void }).restore()
    expect(secondScroll.getTop()).toBe(7000)

    secondScroll.setContentHeight(TWO_PAGES)
    ;(second.vm as unknown as { reapply: () => void }).reapply()
    expect(secondScroll.getTop()).toBe(12000)
  })

  it('deja de reaplicar si el usuario mueve el scroll', () => {
    const first = mount(Harness)
    const firstScroll = clampedScroll(first.element as HTMLElement, TWO_PAGES)
    firstScroll.setTop(12000)
    first.element.dispatchEvent(new Event('scroll'))
    first.unmount()

    const second = mount(Harness)
    const secondScroll = clampedScroll(second.element as HTMLElement, FIRST_PAGE)
    ;(second.vm as unknown as { restore: () => void }).restore()
    expect(secondScroll.getTop()).toBe(7000)

    secondScroll.setTop(1500)
    second.element.dispatchEvent(new Event('scroll'))
    secondScroll.setContentHeight(TWO_PAGES)
    ;(second.vm as unknown as { reapply: () => void }).reapply()
    expect(secondScroll.getTop()).toBe(1500)
  })
})

describe('X-37 — una lista en KeepAlive conserva su posición', () => {
  it('la repone al volver aunque el nodo separado mida 0', async () => {
    const shown = ref(true)
    const Host = defineComponent({
      components: { Harness },
      setup: () => ({ shown }),
      template: '<KeepAlive><Harness v-if="shown" /></KeepAlive>',
    })
    const wrapper = mount(Host)
    const element = wrapper.element as HTMLElement
    const scroll = clampedScroll(element, TWO_PAGES)
    scroll.setTop(9000)
    element.dispatchEvent(new Event('scroll'))

    scroll.setTop(0) // el navegador mide 0 fuera del documento
    shown.value = false
    await nextTick()
    shown.value = true
    await nextTick()
    ;(wrapper.findComponent(Harness).vm as unknown as { restore: () => void }).restore()

    expect(scroll.getTop()).toBe(9000)
    wrapper.unmount()
  })
})
