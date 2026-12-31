import { describe, expect, it, vi } from 'vitest'
import { mount } from '@vue/test-utils'
import { defineComponent, nextTick, ref } from 'vue'
import { ScrollRegion } from '@/components/ui'
import { useElementHeightClearance } from '@/composables/useScrollClearance'

describe('ScrollRegion', () => {
  it('renders a keyboard-focusable div with role="region" and aria-label by default', () => {
    const wrapper = mount(ScrollRegion, {
      props: { label: 'Lyrics' },
      slots: { default: '<p>Verse 1</p>' },
    })

    const el = wrapper.element as HTMLElement
    expect(el.tagName).toBe('DIV')
    expect(el.getAttribute('tabindex')).toBe('0')
    expect(el.getAttribute('role')).toBe('region')
    expect(el.getAttribute('aria-label')).toBe('Lyrics')
    expect(el.getAttribute('aria-labelledby')).toBeNull()
    expect(el.classList.contains('scroll-region')).toBe(true)
    expect(wrapper.text()).toContain('Verse 1')
  })

  it('supports labelledBy (aria-labelledby) and sets role="region" on default div', () => {
    const wrapper = mount(ScrollRegion, {
      props: { labelledBy: 'section-heading' },
      slots: { default: '<p>Content</p>' },
    })

    const el = wrapper.element as HTMLElement
    expect(el.tagName).toBe('DIV')
    expect(el.getAttribute('tabindex')).toBe('0')
    expect(el.getAttribute('role')).toBe('region')
    expect(el.getAttribute('aria-labelledby')).toBe('section-heading')
    expect(el.getAttribute('aria-label')).toBeNull()
  })

  it('preserves native list semantics when as="ul" and section semantics when as="section"', () => {
    const ulWrapper = mount(ScrollRegion, {
      props: { as: 'ul', label: 'Omitted tracks' },
      slots: { default: '<li>Track A</li>' },
    })
    const ul = ulWrapper.element as HTMLElement
    expect(ul.tagName).toBe('UL')
    expect(ul.getAttribute('tabindex')).toBe('0')
    expect(ul.getAttribute('aria-label')).toBe('Omitted tracks')
    expect(ul.getAttribute('role')).toBeNull()

    const sectionWrapper = mount(ScrollRegion, {
      props: { as: 'section', labelledBy: 'panel-title' },
      slots: { default: '<p>Details</p>' },
    })
    const section = sectionWrapper.element as HTMLElement
    expect(section.tagName).toBe('SECTION')
    expect(section.getAttribute('tabindex')).toBe('0')
    expect(section.getAttribute('aria-labelledby')).toBe('panel-title')
    expect(section.getAttribute('role')).toBeNull()
  })

  it('respects an explicit role prop (e.g. tabpanel)', () => {
    const wrapper = mount(ScrollRegion, {
      props: { role: 'tabpanel', labelledBy: 'listening-tab-continue' },
    })

    const el = wrapper.element as HTMLElement
    expect(el.getAttribute('tabindex')).toBe('0')
    expect(el.getAttribute('role')).toBe('tabpanel')
    expect(el.getAttribute('aria-labelledby')).toBe('listening-tab-continue')
  })

  it('omits default role="region" on div when name is blank', () => {
    const wrapper = mount(ScrollRegion, {
      props: { label: '   ' },
    })

    const el = wrapper.element as HTMLElement
    expect(el.getAttribute('tabindex')).toBe('0')
    expect(el.getAttribute('role')).toBeNull()
  })

  it('forwards classes, attributes, scroll/keydown listeners, and DOM ref', async () => {
    const onScroll = vi.fn()
    const onKeydown = vi.fn()

    const Host = defineComponent({
      components: { ScrollRegion },
      setup() {
        const regionRef = ref<InstanceType<typeof ScrollRegion> | null>(null)
        return { regionRef, onScroll, onKeydown }
      },
      template: `
        <ScrollRegion
          ref="regionRef"
          id="logs-scroller"
          label="System logs"
          class="overflow-y-auto custom-scrollbar"
          data-testid="logs-scroller"
          @scroll="onScroll"
          @keydown="onKeydown"
        >
          <div>Row 1</div>
        </ScrollRegion>
      `,
    })

    const wrapper = mount(Host, { attachTo: document.body })
    await nextTick()

    const scroller = wrapper.get('[data-testid="logs-scroller"]')
    const el = scroller.element as HTMLElement

    expect(el.id).toBe('logs-scroller')
    expect(el.classList.contains('scroll-region')).toBe(true)
    expect(el.classList.contains('overflow-y-auto')).toBe(true)
    expect(el.classList.contains('custom-scrollbar')).toBe(true)

    const exposedEl = (wrapper.vm as unknown as { regionRef: { el: HTMLElement | null } | null }).regionRef?.el
    expect(exposedEl).toBe(el)

    await scroller.trigger('scroll')
    expect(onScroll).toHaveBeenCalledTimes(1)

    await scroller.trigger('keydown', { key: 'ArrowDown' })
    expect(onKeydown).toHaveBeenCalledTimes(1)

    wrapper.unmount()
  })

  it('publishes --scroll-clearance-top when scrollClearanceTop prop is set (number or CSS length)', async () => {
    const wrapper = mount(ScrollRegion, {
      props: { label: 'Tracks', scrollClearanceTop: 52 },
      slots: { default: '<div>Row</div>' },
    })

    const el = wrapper.element as HTMLElement
    expect(el.style.getPropertyValue('--scroll-clearance-top')).toBe('52px')

    await wrapper.setProps({ scrollClearanceTop: '4rem' })
    expect(el.style.getPropertyValue('--scroll-clearance-top')).toBe('4rem')

    await wrapper.setProps({ scrollClearanceTop: undefined })
    expect(el.style.getPropertyValue('--scroll-clearance-top')).toBe('')
  })

  it('useElementHeightClearance observes live height via ResizeObserver with 12px buffer and resets to 0px when inactive', async () => {
    const callbacks: ResizeObserverCallback[] = []
    const disconnectSpy = vi.fn()
    class MockResizeObserver {
      constructor(cb: ResizeObserverCallback) {
        callbacks.push(cb)
      }
      observe = vi.fn()
      unobserve = vi.fn()
      disconnect = disconnectSpy
    }
    vi.stubGlobal('ResizeObserver', MockResizeObserver)

    try {
      const active = ref(false)
      let currentHeight = 64

      const Host = defineComponent({
        setup() {
          const overlayRef = ref<HTMLElement | null>(null)
          const clearance = useElementHeightClearance(overlayRef, {
            active: () => active.value,
          })
          return { active, overlayRef, clearance }
        },
        template: `
          <div>
            <div v-if="active" ref="overlayRef" data-testid="overlay">Overlay</div>
            <div data-testid="list" :style="{ '--scroll-clearance-top': clearance }">List</div>
          </div>
        `,
      })

      const wrapper = mount(Host, { attachTo: document.body })
      await nextTick()

      const listEl = wrapper.get('[data-testid="list"]').element as HTMLElement
      expect(listEl.style.getPropertyValue('--scroll-clearance-top')).toBe('0px')

      active.value = true
      await nextTick()

      const overlayEl = wrapper.get('[data-testid="overlay"]').element as HTMLElement
      Object.defineProperty(overlayEl, 'offsetHeight', { configurable: true, get: () => currentHeight })
      callbacks[callbacks.length - 1](
        [{ borderBoxSize: [{ blockSize: 64 }], contentRect: { height: 64 } } as unknown as ResizeObserverEntry],
        {} as ResizeObserver,
      )
      await nextTick()
      expect(listEl.style.getPropertyValue('--scroll-clearance-top')).toBe('76px')

      currentHeight = 108
      callbacks[callbacks.length - 1](
        [{ borderBoxSize: [{ blockSize: 108 }], contentRect: { height: 108 } } as unknown as ResizeObserverEntry],
        {} as ResizeObserver,
      )
      await nextTick()
      expect(listEl.style.getPropertyValue('--scroll-clearance-top')).toBe('120px')

      active.value = false
      await nextTick()
      expect(listEl.style.getPropertyValue('--scroll-clearance-top')).toBe('0px')
      expect(disconnectSpy).toHaveBeenCalled()

      wrapper.unmount()
    } finally {
      vi.unstubAllGlobals()
    }
  })
})
