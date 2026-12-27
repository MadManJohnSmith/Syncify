import { describe, it, expect } from 'vitest'
import { defineComponent, nextTick } from 'vue'
import { mount } from '@vue/test-utils'
import { useMenuButton } from '@/composables/useMenuButton'

function mountMenuButton() {
  const Host = defineComponent({
    setup() {
      const menu = useMenuButton({ idPrefix: 'test-menu' })
      function choose() {
        menu.close({ restoreFocus: true })
      }
      return { ...menu, choose }
    },
    template: `
      <div ref="rootRef">
        <button
          ref="triggerRef"
          type="button"
          data-testid="trigger"
          v-bind="triggerAttrs"
          @click="toggle"
          @keydown="onTriggerKeydown"
        >
          Options
        </button>
        <div
          v-if="isOpen"
          ref="menuRef"
          v-bind="menuAttrs"
          @keydown="onMenuKeydown"
        >
          <button type="button" role="menuitem" disabled data-testid="item-disabled-first">Disabled 1</button>
          <button type="button" role="menuitem" data-testid="item-1" @click="choose">Item 1</button>
          <button type="button" role="menuitem" aria-disabled="true" data-testid="item-disabled-mid">Disabled 2</button>
          <button type="button" role="menuitem" data-testid="item-2" @click="choose">Item 2</button>
          <button type="button" role="menuitem" data-testid="item-3" @click="choose">Item 3</button>
        </div>
      </div>
    `,
  })

  return mount(Host, { attachTo: document.body })
}

describe('useMenuButton', () => {
  it('focuses the first enabled menuitem on open and skips disabled items with Arrow/Home/End', async () => {
    const wrapper = mountMenuButton()
    const trigger = wrapper.find('[data-testid="trigger"]')

    expect(trigger.attributes('aria-haspopup')).toBe('menu')
    expect(trigger.attributes('aria-expanded')).toBe('false')
    expect(trigger.attributes('aria-controls')).toBeUndefined()

    await trigger.trigger('click')
    await nextTick()

    expect(trigger.attributes('aria-expanded')).toBe('true')
    expect(trigger.attributes('aria-controls')).toBe('test-menu-menu')
    expect(document.activeElement).toBe(wrapper.find('[data-testid="item-1"]').element)

    const menu = wrapper.find('[role="menu"]')
    await menu.trigger('keydown', { key: 'ArrowDown' })
    expect(document.activeElement).toBe(wrapper.find('[data-testid="item-2"]').element)

    await menu.trigger('keydown', { key: 'End' })
    expect(document.activeElement).toBe(wrapper.find('[data-testid="item-3"]').element)

    // Wraps to first enabled item
    await menu.trigger('keydown', { key: 'ArrowDown' })
    expect(document.activeElement).toBe(wrapper.find('[data-testid="item-1"]').element)

    // Wraps to last enabled item on ArrowUp
    await menu.trigger('keydown', { key: 'ArrowUp' })
    expect(document.activeElement).toBe(wrapper.find('[data-testid="item-3"]').element)

    await menu.trigger('keydown', { key: 'Home' })
    expect(document.activeElement).toBe(wrapper.find('[data-testid="item-1"]').element)

    wrapper.unmount()
  })

  it('restores focus to the trigger button on Escape and on choosing an item', async () => {
    const wrapper = mountMenuButton()
    const trigger = wrapper.find('[data-testid="trigger"]')

    await trigger.trigger('keydown', { key: 'ArrowUp' })
    await nextTick()
    expect(document.activeElement).toBe(wrapper.find('[data-testid="item-3"]').element)

    // Escape closes and returns focus to trigger
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    await nextTick()
    expect(wrapper.find('[role="menu"]').exists()).toBe(false)
    expect(document.activeElement).toBe(trigger.element)

    // Re-open and select an option -> closes and returns focus to trigger
    await trigger.trigger('click')
    await nextTick()
    await wrapper.find('[data-testid="item-2"]').trigger('click')
    await nextTick()
    expect(wrapper.find('[role="menu"]').exists()).toBe(false)
    expect(document.activeElement).toBe(trigger.element)

    wrapper.unmount()
  })

  it('closes on outside click without stealing focus', async () => {
    const wrapper = mountMenuButton()
    const trigger = wrapper.find('[data-testid="trigger"]')

    await trigger.trigger('click')
    await nextTick()
    expect(wrapper.find('[role="menu"]').exists()).toBe(true)

    document.body.click()
    await nextTick()
    expect(wrapper.find('[role="menu"]').exists()).toBe(false)
    wrapper.unmount()
  })
})
