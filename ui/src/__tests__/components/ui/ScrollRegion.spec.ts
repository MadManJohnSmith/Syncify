import { describe, expect, it, vi } from 'vitest'
import { mount } from '@vue/test-utils'
import { defineComponent, nextTick, ref } from 'vue'
import { ScrollRegion } from '@/components/ui'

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
})
