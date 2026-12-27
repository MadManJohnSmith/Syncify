import { describe, it, expect } from 'vitest'
import { defineComponent, nextTick, ref } from 'vue'
import { mount } from '@vue/test-utils'
import { useTablist } from '@/composables/useTablist'

function mountTablist() {
  const active = ref<'one' | 'two' | 'three' | 'four'>('one')
  const tabs = [
    { value: 'one' as const, label: 'One' },
    { value: 'two' as const, label: 'Two', disabled: true },
    { value: 'three' as const, label: 'Three' },
    { value: 'four' as const, label: 'Four' },
  ]

  const Host = defineComponent({
    setup() {
      const tablist = useTablist({
        tabs,
        active,
        idPrefix: 'demo',
      })
      return { active, tabs, tablist }
    },
    template: `
      <div>
        <div role="tablist" aria-label="Demo tabs" @keydown="tablist.onKeydown">
          <button
            v-for="tab in tabs"
            :key="tab.value"
            type="button"
            v-bind="tablist.getTabAttrs(tab.value)"
            :disabled="tab.disabled"
            @click="active = tab.value"
          >
            {{ tab.label }}
          </button>
        </div>
        <div v-bind="tablist.getPanelAttrs(active)">Panel {{ active }}</div>
      </div>
    `,
  })

  const wrapper = mount(Host, { attachTo: document.body })
  return { wrapper, active }
}

describe('useTablist', () => {
  it('exposes roving tabindex, deterministic tab/panel IDs, and skips disabled tabs on keyboard navigation', async () => {
    const { wrapper, active } = mountTablist()
    const tabButtons = wrapper.findAll('[role="tab"]')

    // Exactly one tab has tabindex="0"
    expect(tabButtons.map((t) => t.attributes('tabindex'))).toEqual(['0', '-1', '-1', '-1'])
    expect(tabButtons[0].attributes('id')).toBe('demo-tab-one')
    expect(tabButtons[0].attributes('aria-controls')).toBe('demo-panel-one')

    const panel = wrapper.find('[role="tabpanel"]')
    expect(panel.attributes('id')).toBe('demo-panel-one')
    expect(panel.attributes('aria-labelledby')).toBe('demo-tab-one')

    // ArrowRight skips disabled tab "two" and moves to "three"
    ;(tabButtons[0].element as HTMLElement).focus()
    await tabButtons[0].trigger('keydown', { key: 'ArrowRight' })
    await nextTick()
    expect(active.value).toBe('three')
    expect(document.activeElement).toBe(tabButtons[2].element)
    expect(tabButtons.map((t) => t.attributes('tabindex'))).toEqual(['-1', '-1', '0', '-1'])

    // End moves to last enabled tab ("four")
    await tabButtons[2].trigger('keydown', { key: 'End' })
    await nextTick()
    expect(active.value).toBe('four')
    expect(document.activeElement).toBe(tabButtons[3].element)

    // ArrowRight wraps to first enabled tab ("one")
    await tabButtons[3].trigger('keydown', { key: 'ArrowRight' })
    await nextTick()
    expect(active.value).toBe('one')
    expect(document.activeElement).toBe(tabButtons[0].element)

    // ArrowLeft wraps to last enabled tab ("four")
    await tabButtons[0].trigger('keydown', { key: 'ArrowLeft' })
    await nextTick()
    expect(active.value).toBe('four')
    expect(document.activeElement).toBe(tabButtons[3].element)

    // Home moves to first enabled tab ("one")
    await tabButtons[3].trigger('keydown', { key: 'Home' })
    await nextTick()
    expect(active.value).toBe('one')
    expect(document.activeElement).toBe(tabButtons[0].element)

    wrapper.unmount()
  })
})
