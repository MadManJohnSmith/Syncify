/**
 * #751: el icono «?» de Ajustes mostraba dos tooltips (el propio y el nativo del
 * atributo `title`). Queda solo el propio, expuesto a tecnologías de apoyo con
 * `aria-describedby`.
 */
import { describe, it, expect } from 'vitest'
import { mount } from '@vue/test-utils'
import BaseToggle from '@/components/settings/BaseToggle.vue'
import SliderInput from '@/views/settings/SliderInput.vue'
import SettingsProcessing from '@/views/settings/SettingsProcessing.vue'
import SettingsMetadata from '@/views/settings/SettingsMetadata.vue'

function expectSingleDescribedTooltip(root: Element, text: string) {
  expect(root.querySelectorAll('[title]')).toHaveLength(0)
  const tooltip = root.querySelector('[role="tooltip"]')
  expect(tooltip?.textContent?.trim()).toBe(text)
  const describedBy = root.querySelector(`[aria-describedby="${tooltip?.id}"]`)
  expect(tooltip?.id).toBeTruthy()
  expect(describedBy).not.toBeNull()
}

describe('settings help tooltips (#751)', () => {
  it('BaseToggle shows only its own tooltip, linked with aria-describedby', () => {
    const wrapper = mount(BaseToggle, {
      props: { title: 'Embed lyrics', checked: false, tooltip: 'Writes lyrics into the file.' },
    })
    expectSingleDescribedTooltip(wrapper.element, 'Writes lyrics into the file.')
  })

  it('BaseToggle without tooltip renders no tooltip nor description', () => {
    const wrapper = mount(BaseToggle, { props: { title: 'Plain', checked: true } })
    expect(wrapper.find('[role="tooltip"]').exists()).toBe(false)
    expect(wrapper.find('[aria-describedby]').exists()).toBe(false)
  })

  it('two toggles never share a tooltip id', () => {
    const a = mount(BaseToggle, { props: { title: 'A', checked: false, tooltip: 'a' } })
    const b = mount(BaseToggle, { props: { title: 'B', checked: false, tooltip: 'b' } })
    expect(a.find('[role="tooltip"]').attributes('id')).not.toBe(
      b.find('[role="tooltip"]').attributes('id')
    )
  })

  it('SliderInput shows only its own tooltip, linked with aria-describedby', () => {
    const wrapper = mount(SliderInput, {
      props: { label: 'Weight', modelValue: 3, tooltip: 'How much it counts.' },
    })
    expectSingleDescribedTooltip(wrapper.element, 'How much it counts.')
  })

  it.each([
    ['SettingsProcessing', SettingsProcessing],
    ['SettingsMetadata', SettingsMetadata],
  ])('%s has no native title on its help icons', (_name, component) => {
    const wrapper = mount(component as never)
    const helpIcons = wrapper.findAll('[role="tooltip"]')
    for (const tip of helpIcons) {
      const host = tip.element.parentElement as HTMLElement
      expect(host.hasAttribute('title')).toBe(false)
    }
  })

  it('BaseToggle has no nested interactive buttons, opens on focus/hover, stays open on tooltip hover, and dismisses on Escape without moving focus', async () => {
    const host = document.createElement('div')
    document.body.appendChild(host)
    const wrapper = mount(BaseToggle, {
      attachTo: host,
      props: { title: 'Embed lyrics', checked: false, tooltip: 'Writes lyrics into the file.' },
    })

    const toggleBtn = wrapper.get('button[role="switch"]')
    expect(toggleBtn.findAll('button, a[href], input, select, textarea')).toHaveLength(0)

    const tooltip = wrapper.get('[role="tooltip"]')
    expect(tooltip.classes()).not.toContain('pointer-events-none')
    expect((tooltip.element as HTMLElement).style.display).toBe('none')

    // Focus opens tooltip; Escape hides it while focus remains on the switch.
    ;(toggleBtn.element as HTMLButtonElement).focus()
    await toggleBtn.trigger('focus')
    expect((tooltip.element as HTMLElement).style.display).not.toBe('none')

    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }))
    await wrapper.vm.$nextTick()
    expect((tooltip.element as HTMLElement).style.display).toBe('none')
    expect(document.activeElement).toBe(toggleBtn.element)

    await toggleBtn.trigger('blur')

    // Pointer hover on "?" opens tooltip and moving pointer onto tooltip keeps it open.
    const tipHost = wrapper.get('.app-tooltip')
    await tipHost.trigger('mouseenter')
    expect((tooltip.element as HTMLElement).style.display).not.toBe('none')

    await tipHost.trigger('mouseleave', { relatedTarget: tooltip.element })
    await tooltip.trigger('mouseenter')
    expect((tooltip.element as HTMLElement).style.display).not.toBe('none')

    // Clicking inside the tooltip does not toggle the switch.
    await tooltip.trigger('click')
    expect(wrapper.emitted('click')).toBeUndefined()

    // Clicking the switch row itself toggles normally.
    await toggleBtn.trigger('click')
    expect(wrapper.emitted('click')).toHaveLength(1)

    await tooltip.trigger('mouseleave')
    expect((tooltip.element as HTMLElement).style.display).toBe('none')

    wrapper.unmount()
    host.remove()
  })

  it('SliderInput uses a native focusable help button that opens on focus/hover and dismisses on Escape', async () => {
    const host = document.createElement('div')
    document.body.appendChild(host)
    const wrapper = mount(SliderInput, {
      attachTo: host,
      props: { label: 'Weight', modelValue: 3, tooltip: 'How much it counts.' },
    })

    const helpBtn = wrapper.get('button[type="button"]')
    const tooltip = wrapper.get('[role="tooltip"]')
    expect(helpBtn.attributes('aria-describedby')).toBe(tooltip.attributes('id'))
    expect(tooltip.classes()).not.toContain('pointer-events-none')

    ;(helpBtn.element as HTMLButtonElement).focus()
    await helpBtn.trigger('focus')
    expect((tooltip.element as HTMLElement).style.display).not.toBe('none')

    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }))
    await wrapper.vm.$nextTick()
    expect((tooltip.element as HTMLElement).style.display).toBe('none')
    expect(document.activeElement).toBe(helpBtn.element)

    await helpBtn.trigger('blur')
    await helpBtn.trigger('mouseenter')
    expect((tooltip.element as HTMLElement).style.display).not.toBe('none')

    await helpBtn.trigger('mouseleave', { relatedTarget: tooltip.element })
    await tooltip.trigger('mouseenter')
    expect((tooltip.element as HTMLElement).style.display).not.toBe('none')

    await tooltip.trigger('mouseleave')
    expect((tooltip.element as HTMLElement).style.display).toBe('none')

    wrapper.unmount()
    host.remove()
  })

  it('SettingsProcessing ReplayGain help buttons are keyboard focusable, hoverable, and Escape-dismissible', async () => {
    const { useDownloadSettings } = await import('@/composables/useDownloadSettings')
    const downloadSettings = useDownloadSettings()
    downloadSettings.isLoading.value = false
    downloadSettings.audioProcessingSettings.replay_gain_mode = 'track'

    const host = document.createElement('div')
    document.body.appendChild(host)
    const wrapper = mount(SettingsProcessing, { attachTo: host })

    for (const [label, controlSelector] of [
      ['Help: ReplayGain mode', 'select'],
      ['Help: Target loudness', 'input[type="range"]'],
    ] as const) {
      const btn = wrapper.get(`button[aria-label="${label}"]`)
      const tipId = btn.attributes('aria-describedby')
      expect(tipId).toBeTruthy()
      const tip = wrapper.get(`#${tipId}`)
      expect(tip.attributes('role')).toBe('tooltip')
      expect(tip.classes()).not.toContain('pointer-events-none')

      expect(wrapper.find(`${controlSelector}[aria-describedby="${tipId}"]`).exists()).toBe(true)

      ;(btn.element as HTMLButtonElement).focus()
      await btn.trigger('focus')
      expect((tip.element as HTMLElement).style.display).not.toBe('none')

      document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }))
      await wrapper.vm.$nextTick()
      expect((tip.element as HTMLElement).style.display).toBe('none')
      expect(document.activeElement).toBe(btn.element)

      await btn.trigger('blur')
    }

    wrapper.unmount()
    host.remove()
  })

  it('SettingsMetadata multi-value separator help button is keyboard focusable, hoverable, and Escape-dismissible', async () => {
    const host = document.createElement('div')
    document.body.appendChild(host)
    const wrapper = mount(SettingsMetadata, { attachTo: host })

    const sepButton = wrapper.get('button[aria-label="Help: Multi-value separator"]')
    const sepTipId = sepButton.attributes('aria-describedby')
    expect(sepTipId).toBeTruthy()
    const sepTip = wrapper.get(`#${sepTipId}`)
    expect(sepTip.attributes('role')).toBe('tooltip')
    expect(sepTip.classes()).not.toContain('pointer-events-none')

    expect(wrapper.find(`select[aria-describedby="${sepTipId}"]`).exists()).toBe(true)

    ;(sepButton.element as HTMLButtonElement).focus()
    await sepButton.trigger('focus')
    expect((sepTip.element as HTMLElement).style.display).not.toBe('none')

    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }))
    await wrapper.vm.$nextTick()
    expect((sepTip.element as HTMLElement).style.display).toBe('none')
    expect(document.activeElement).toBe(sepButton.element)

    wrapper.unmount()
    host.remove()
  })
})
