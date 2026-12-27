import { describe, it, expect, vi } from 'vitest'
import { defineComponent, nextTick, ref } from 'vue'
import { mount } from '@vue/test-utils'
import { useCombobox } from '@/composables/useCombobox'

function mountCombobox(options: { initialCount?: number; loop?: boolean; onEscape?: () => void } = {}) {
  const count = ref(options.initialCount ?? 3)
  let api!: ReturnType<typeof useCombobox>

  const Host = defineComponent({
    setup() {
      api = useCombobox({
        count,
        idPrefix: 'test-cb',
        loop: options.loop,
        onEscape: options.onEscape,
      })
      return { api, count }
    },
    template: `
      <div>
        <input v-bind="api.inputAttrs.value" aria-label="Search" @keydown="api.onKeydown" />
        <div v-if="api.isExpanded.value" v-bind="api.listboxAttrs.value" aria-label="Results">
          <div v-for="i in count" :key="i" v-bind="api.optionAttrs(i - 1)">Item {{ i }}</div>
        </div>
      </div>
    `,
  })

  const wrapper = mount(Host)
  return { wrapper, count, api }
}

describe('useCombobox', () => {
  it('exposes combobox input attributes and updates aria-activedescendant with ArrowDown/ArrowUp/Home/End', async () => {
    const { wrapper } = mountCombobox({ initialCount: 3, loop: true })
    const input = wrapper.find('input')

    expect(input.attributes('role')).toBe('combobox')
    expect(input.attributes('aria-autocomplete')).toBe('list')
    expect(input.attributes('aria-expanded')).toBe('true')
    expect(input.attributes('aria-controls')).toBe('test-cb-listbox')
    expect(input.attributes('aria-activedescendant')).toBe('test-cb-option-0')

    await input.trigger('keydown', { key: 'ArrowDown' })
    expect(input.attributes('aria-activedescendant')).toBe('test-cb-option-1')

    await input.trigger('keydown', { key: 'End' })
    expect(input.attributes('aria-activedescendant')).toBe('test-cb-option-2')

    // Loops back to 0
    await input.trigger('keydown', { key: 'ArrowDown' })
    expect(input.attributes('aria-activedescendant')).toBe('test-cb-option-0')

    // Loops back to last on ArrowUp from 0
    await input.trigger('keydown', { key: 'ArrowUp' })
    expect(input.attributes('aria-activedescendant')).toBe('test-cb-option-2')

    await input.trigger('keydown', { key: 'Home' })
    expect(input.attributes('aria-activedescendant')).toBe('test-cb-option-0')

    const options = wrapper.findAll('[role="option"]')
    expect(options[0].attributes('aria-selected')).toBe('true')
    expect(options[1].attributes('aria-selected')).toBe('false')
    expect(options[2].attributes('aria-selected')).toBe('false')
    wrapper.unmount()
  })

  it('clamps at ends when loop is false', async () => {
    const { wrapper } = mountCombobox({ initialCount: 2, loop: false })
    const input = wrapper.find('input')

    await input.trigger('keydown', { key: 'ArrowUp' })
    expect(input.attributes('aria-activedescendant')).toBe('test-cb-option-0')

    await input.trigger('keydown', { key: 'ArrowDown' })
    await input.trigger('keydown', { key: 'ArrowDown' })
    expect(input.attributes('aria-activedescendant')).toBe('test-cb-option-1')
    wrapper.unmount()
  })

  it('clears aria-activedescendant and aria-controls when list becomes empty and clamps when list shrinks', async () => {
    const { wrapper, count } = mountCombobox({ initialCount: 4 })
    const input = wrapper.find('input')

    await input.trigger('keydown', { key: 'End' })
    expect(input.attributes('aria-activedescendant')).toBe('test-cb-option-3')

    // Shrink list to 2 items: activeDescendant clamps to option-1
    count.value = 2
    await nextTick()
    expect(input.attributes('aria-activedescendant')).toBe('test-cb-option-1')

    // Clear list: activeDescendant and aria-controls are removed
    count.value = 0
    await nextTick()
    expect(input.attributes('aria-expanded')).toBe('false')
    expect(input.attributes('aria-controls')).toBeUndefined()
    expect(input.attributes('aria-activedescendant')).toBeUndefined()

    // Re-populate: activeDescendant resets to option-0
    count.value = 2
    await nextTick()
    expect(input.attributes('aria-expanded')).toBe('true')
    expect(input.attributes('aria-activedescendant')).toBe('test-cb-option-0')
    wrapper.unmount()
  })

  it('invokes onEscape when Escape is pressed', async () => {
    const onEscape = vi.fn()
    const { wrapper } = mountCombobox({ initialCount: 2, onEscape })
    await wrapper.find('input').trigger('keydown', { key: 'Escape' })
    expect(onEscape).toHaveBeenCalledTimes(1)
    wrapper.unmount()
  })
})
