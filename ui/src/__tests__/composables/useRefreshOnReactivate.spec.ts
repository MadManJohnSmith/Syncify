import { describe, it, expect, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { defineComponent, h, KeepAlive, ref } from 'vue'
import { useRefreshOnReactivate } from '@/composables/useRefreshOnReactivate'

function harness(refresh: () => unknown) {
  const Child = defineComponent({
    setup() {
      useRefreshOnReactivate(refresh)
      return () => h('span', 'child')
    },
  })
  const Retained = defineComponent({
    name: 'Retained',
    render: () => h('div', [h(Child)]),
  })
  const Other = defineComponent({ name: 'Other', render: () => h('div', 'other') })
  const show = ref(true)
  const Host = defineComponent({
    render: () => h(KeepAlive, { include: ['Retained'] }, [show.value ? h(Retained) : h(Other)]),
  })
  return { wrapper: mount(Host), show }
}

describe('useRefreshOnReactivate', () => {
  it('skips the activation that follows the first mount', async () => {
    const refresh = vi.fn()
    const { wrapper } = harness(refresh)
    await flushPromises()
    expect(refresh).not.toHaveBeenCalled()
    wrapper.unmount()
  })

  it('refreshes every time a retained view (or its child) is shown again', async () => {
    const refresh = vi.fn()
    const { wrapper, show } = harness(refresh)
    await flushPromises()

    for (const expected of [1, 2]) {
      show.value = false
      await flushPromises()
      show.value = true
      await flushPromises()
      expect(refresh).toHaveBeenCalledTimes(expected)
    }
    wrapper.unmount()
  })
})
