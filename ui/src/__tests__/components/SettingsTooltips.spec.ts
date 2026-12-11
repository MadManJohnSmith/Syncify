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
    const wrapper = mount(component as never, {
      global: { stubs: { TidalRepairReviewModal: true, DisambiguationRepairReviewModal: true, RepairHistoryModal: true } },
    })
    const helpIcons = wrapper.findAll('[role="tooltip"]')
    for (const tip of helpIcons) {
      const host = tip.element.parentElement as HTMLElement
      expect(host.hasAttribute('title')).toBe(false)
    }
  })
})
