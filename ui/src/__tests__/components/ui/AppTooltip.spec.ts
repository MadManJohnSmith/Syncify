import { describe, it, expect, vi, afterEach } from 'vitest'
import { mount } from '@vue/test-utils'
import { defineComponent, ref } from 'vue'
import { AppTooltip, InfoTooltip } from '@/components/ui'
import { useEscapeLayer } from '@/composables/useEscapeLayer'

afterEach(() => {
  document.body.innerHTML = ''
})

describe('AppTooltip', () => {
  it('opens on hover, stays open when moving pointer onto tooltip surface, and closes when leaving both', async () => {
    const wrapper = mount(AppTooltip, {
      props: { text: 'Helpful explanation' },
      slots: {
        default: `
          <template #default="{ tooltipId, triggerEvents }">
            <button type="button" :aria-describedby="tooltipId" v-on="triggerEvents">Info</button>
          </template>
        `,
      },
    })

    const trigger = wrapper.get('button')
    const tooltip = wrapper.get('[role="tooltip"]')

    expect(tooltip.attributes('id')).toBeTruthy()
    expect(trigger.attributes('aria-describedby')).toBe(tooltip.attributes('id'))
    expect(tooltip.classes()).not.toContain('pointer-events-none')
    expect((tooltip.element as HTMLElement).style.display).toBe('none')

    await trigger.trigger('mouseenter')
    expect((tooltip.element as HTMLElement).style.display).not.toBe('none')

    // Moving pointer from trigger onto tooltip keeps it visible.
    await trigger.trigger('mouseleave', { relatedTarget: tooltip.element })
    await tooltip.trigger('mouseenter')
    expect((tooltip.element as HTMLElement).style.display).not.toBe('none')

    // Moving pointer back to trigger keeps it visible.
    await tooltip.trigger('mouseleave', { relatedTarget: trigger.element })
    await trigger.trigger('mouseenter')
    expect((tooltip.element as HTMLElement).style.display).not.toBe('none')

    // Moving pointer away from both closes it.
    await trigger.trigger('mouseleave')
    expect((tooltip.element as HTMLElement).style.display).toBe('none')

    wrapper.unmount()
  })

  it('opens on focus and dismisses on Escape via useEscapeLayer without moving focus or closing a parent modal layer', async () => {
    const parentClose = vi.fn()
    const parentOpen = ref(true)

    const Harness = defineComponent({
      components: { AppTooltip },
      setup() {
        useEscapeLayer(() => parentOpen.value, () => {
          parentOpen.value = false
          parentClose()
        })
        return { parentOpen }
      },
      template: `
        <div>
          <AppTooltip text="Nested tooltip text">
            <template #default="{ tooltipId, triggerEvents }">
              <button type="button" data-testid="trigger" :aria-describedby="tooltipId" v-on="triggerEvents">
                Trigger
              </button>
            </template>
          </AppTooltip>
        </div>
      `,
    })

    const host = document.createElement('div')
    document.body.appendChild(host)
    const wrapper = mount(Harness, { attachTo: host })

    const trigger = wrapper.get('[data-testid="trigger"]')
    const tooltip = wrapper.get('[role="tooltip"]')

    ;(trigger.element as HTMLButtonElement).focus()
    await trigger.trigger('focus')
    expect((tooltip.element as HTMLElement).style.display).not.toBe('none')

    // First Escape closes ONLY the tooltip, leaving focus on trigger and parent layer open.
    const firstEscape = new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true })
    document.dispatchEvent(firstEscape)
    await wrapper.vm.$nextTick()

    expect(firstEscape.defaultPrevented).toBe(true)
    expect((tooltip.element as HTMLElement).style.display).toBe('none')
    expect(document.activeElement).toBe(trigger.element)
    expect(parentClose).not.toHaveBeenCalled()
    expect(parentOpen.value).toBe(true)

    // Second Escape closes the parent layer.
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }))
    await wrapper.vm.$nextTick()
    expect(parentClose).toHaveBeenCalledTimes(1)

    wrapper.unmount()
    host.remove()
  })

  it('generates unique ids for multiple instances and renders no native title attribute', () => {
    const a = mount(InfoTooltip, { props: { text: 'First', label: 'Help: First' } })
    const b = mount(InfoTooltip, { props: { text: 'Second', label: 'Help: Second' } })

    const tipA = a.get('[role="tooltip"]')
    const tipB = b.get('[role="tooltip"]')
    expect(tipA.attributes('id')).toBeTruthy()
    expect(tipB.attributes('id')).toBeTruthy()
    expect(tipA.attributes('id')).not.toBe(tipB.attributes('id'))
    expect(a.findAll('[title]')).toHaveLength(0)
    expect(b.findAll('[title]')).toHaveLength(0)

    a.unmount()
    b.unmount()
  })

  it('supports teleport mode with viewport edge clamping, scroll repositioning, hover persistence, and Escape dismissal', async () => {
    Object.defineProperty(window, 'innerWidth', { value: 300, configurable: true })
    Object.defineProperty(window, 'innerHeight', { value: 200, configurable: true })

    const host = document.createElement('div')
    document.body.appendChild(host)

    const wrapper = mount(AppTooltip, {
      attachTo: host,
      props: {
        text: 'Teleported breakdown',
        placement: 'bottom',
        teleport: true,
      },
      slots: {
        default: `
          <template #default="{ tooltipId, isOpen, triggerEvents }">
            <button type="button" data-testid="chip" :aria-describedby="isOpen ? tooltipId : undefined" v-on="triggerEvents">
              Chip
            </button>
          </template>
        `,
      },
    })

    const appHostEl = wrapper.get('.app-tooltip').element as HTMLElement
    let rectTop = 170
    let rectBottom = 190
    vi.spyOn(appHostEl, 'getBoundingClientRect').mockImplementation(() => ({
      top: rectTop,
      bottom: rectBottom,
      left: 240,
      right: 290,
      width: 50,
      height: 20,
      x: 240,
      y: rectTop,
      toJSON: () => ({}),
    }))

    const chip = wrapper.get('[data-testid="chip"]')
    await chip.trigger('mouseenter')
    await wrapper.vm.$nextTick()

    const teleported = document.body.querySelector('[role="tooltip"]') as HTMLElement | null
    expect(teleported).not.toBeNull()
    expect(chip.attributes('aria-describedby')).toBe(teleported!.id)

    // Mock tooltip size so clamping and vertical flip run on next scroll reposition.
    vi.spyOn(teleported!, 'getBoundingClientRect').mockReturnValue({
      top: 0,
      bottom: 40,
      left: 0,
      right: 120,
      width: 120,
      height: 40,
      x: 0,
      y: 0,
      toJSON: () => ({}),
    })

    window.dispatchEvent(new Event('scroll'))
    await wrapper.vm.$nextTick()

    // Clamped horizontally: 300 - 120 - 8 = 172px, flipped above trigger: 170 - 4 - 40 = 126px
    expect(teleported!.style.left).toBe('172px')
    expect(teleported!.style.top).toBe('126px')

    // Scroll moves trigger down -> tooltip repositions.
    rectTop = 100
    rectBottom = 120
    window.dispatchEvent(new Event('scroll'))
    await wrapper.vm.$nextTick()
    expect(teleported!.style.top).toBe('124px')

    // Moving pointer onto teleported tooltip keeps it open.
    await chip.trigger('mouseleave', { relatedTarget: teleported })
    teleported!.dispatchEvent(new MouseEvent('mouseenter'))
    await wrapper.vm.$nextTick()
    expect(document.body.querySelector('[role="tooltip"]')).not.toBeNull()

    // Pressing Escape dismisses it.
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }))
    await wrapper.vm.$nextTick()
    expect(document.body.querySelector('[role="tooltip"]')).toBeNull()

    wrapper.unmount()
    host.remove()
  })
})
