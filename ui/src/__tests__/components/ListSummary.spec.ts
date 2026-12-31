import { describe, it, expect, afterEach } from 'vitest'
import { mount } from '@vue/test-utils'
import ListSummary from '@/components/ListSummary.vue'

afterEach(() => {
  document.body.innerHTML = ''
})

describe('ListSummary', () => {
  const lines = [
    { id: 1, text: 'Casa · Qobuz' },
    { id: 2, text: 'Trabajo · Tidal' },
  ]

  it('links trigger to teleported tooltip via aria-describedby, keeps open on tooltip hover, and dismisses on Escape without moving focus', async () => {
    const host = document.createElement('div')
    document.body.appendChild(host)

    const wrapper = mount(ListSummary, {
      attachTo: host,
      props: {
        summary: '2 accounts',
        lines,
        testid: 'accounts-summary',
      },
    })

    const chip = wrapper.get('[data-testid="accounts-summary"]')
    expect(chip.attributes('tabindex')).toBe('0')
    expect(chip.attributes('aria-describedby')).toBeUndefined()
    expect(document.body.querySelector('[role="tooltip"]')).toBeNull()

    // Keyboard focus opens the teleported tooltip and wires aria-describedby.
    ;(chip.element as HTMLElement).focus()
    await chip.trigger('focus')
    await wrapper.vm.$nextTick()

    const tooltip = document.body.querySelector('[role="tooltip"]') as HTMLElement | null
    expect(tooltip).not.toBeNull()
    expect(tooltip!.id).toBeTruthy()
    expect(chip.attributes('aria-describedby')).toBe(tooltip!.id)
    expect(tooltip!.classList.contains('pointer-events-none')).toBe(false)
    expect(tooltip!.textContent).toContain('Casa · Qobuz')
    expect(tooltip!.textContent).toContain('Trabajo · Tidal')

    // Escape dismisses tooltip while focus stays on chip.
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }))
    await wrapper.vm.$nextTick()
    expect(document.body.querySelector('[role="tooltip"]')).toBeNull()
    expect(document.activeElement).toBe(chip.element)
    expect(chip.attributes('aria-describedby')).toBeUndefined()

    await chip.trigger('blur')

    // Hovering chip opens tooltip, and moving pointer onto tooltip keeps it open.
    await chip.trigger('mouseenter')
    await wrapper.vm.$nextTick()
    const hoveredTooltip = document.body.querySelector('[role="tooltip"]') as HTMLElement | null
    expect(hoveredTooltip).not.toBeNull()

    await chip.trigger('mouseleave', { relatedTarget: hoveredTooltip })
    hoveredTooltip!.dispatchEvent(new MouseEvent('mouseenter'))
    await wrapper.vm.$nextTick()
    expect(document.body.querySelector('[role="tooltip"]')).not.toBeNull()

    // Leaving tooltip hides it.
    hoveredTooltip!.dispatchEvent(new MouseEvent('mouseleave'))
    await wrapper.vm.$nextTick()
    expect(document.body.querySelector('[role="tooltip"]')).toBeNull()

    wrapper.unmount()
    host.remove()
  })

  it('renders nothing when lines is empty', () => {
    const wrapper = mount(ListSummary, {
      props: { summary: '', lines: [], testid: 'empty-summary' },
    })
    expect(wrapper.find('[data-testid="empty-summary"]').exists()).toBe(false)
  })
})
