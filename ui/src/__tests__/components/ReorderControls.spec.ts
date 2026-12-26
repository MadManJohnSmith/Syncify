import { describe, it, expect } from 'vitest'
import { mount } from '@vue/test-utils'
import ReorderControls from '@/components/ui/ReorderControls.vue'
import DraggableItem from '@/components/settings/DraggableItem.vue'
import {
  computeAdjacentIndex,
  moveItemInList,
  resolveReorderFocusTarget,
  useListReorder,
} from '@/composables/useListReorder'

describe('ReorderControls', () => {
  it('renders vertical native buttons with descriptive aria-labels and boundary disabling', async () => {
    const wrapper = mount(ReorderControls, {
      props: {
        itemLabel: 'Track Alpha',
        disablePrev: true,
        disableNext: false,
      },
    })

    const prevBtn = wrapper.get('button[data-reorder-control="prev"]')
    const nextBtn = wrapper.get('button[data-reorder-control="next"]')

    expect(prevBtn.attributes('type')).toBe('button')
    expect(nextBtn.attributes('type')).toBe('button')
    expect(prevBtn.attributes('aria-label')).toBe('Move Track Alpha up')
    expect(nextBtn.attributes('aria-label')).toBe('Move Track Alpha down')
    expect(prevBtn.attributes('disabled')).toBeDefined()
    expect(nextBtn.attributes('disabled')).toBeUndefined()

    await nextBtn.trigger('click')
    expect(wrapper.emitted('move-next')).toHaveLength(1)
    expect(wrapper.emitted('move-prev')).toBeUndefined()
  })

  it('renders horizontal native buttons with left/right labels and emits move-prev/move-next', async () => {
    const wrapper = mount(ReorderControls, {
      props: {
        itemLabel: 'Quality column',
        orientation: 'horizontal',
        disablePrev: false,
        disableNext: true,
      },
    })

    const prevBtn = wrapper.get('button[data-reorder-control="prev"]')
    const nextBtn = wrapper.get('button[data-reorder-control="next"]')

    expect(prevBtn.attributes('aria-label')).toBe('Move Quality column left')
    expect(nextBtn.attributes('aria-label')).toBe('Move Quality column right')
    expect(prevBtn.attributes('disabled')).toBeUndefined()
    expect(nextBtn.attributes('disabled')).toBeDefined()

    await prevBtn.trigger('click')
    expect(wrapper.emitted('move-prev')).toHaveLength(1)
    expect(wrapper.emitted('move-next')).toBeUndefined()
  })
})

describe('DraggableItem — ReorderControls integration', () => {
  it('disables Move up on first item and Move down on last item while emitting move events', async () => {
    const first = mount(DraggableItem, {
      props: { text: 'Qobuz', index: 1, total: 3 },
    })
    expect(first.get('button[aria-label="Move Qobuz up"]').attributes('disabled')).toBeDefined()
    expect(first.get('button[aria-label="Move Qobuz down"]').attributes('disabled')).toBeUndefined()
    await first.get('button[aria-label="Move Qobuz down"]').trigger('click')
    expect(first.emitted('move-down')).toHaveLength(1)

    const last = mount(DraggableItem, {
      props: { text: 'Tidal', index: 3, total: 3 },
    })
    expect(last.get('button[aria-label="Move Tidal up"]').attributes('disabled')).toBeUndefined()
    expect(last.get('button[aria-label="Move Tidal down"]').attributes('disabled')).toBeDefined()
    await last.get('button[aria-label="Move Tidal up"]').trigger('click')
    expect(last.emitted('move-up')).toHaveLength(1)
  })
})

describe('useListReorder', () => {
  it('computes bounds-checked adjacent indices and immutable list moves', () => {
    expect(computeAdjacentIndex(0, 3, -1)).toBeNull()
    expect(computeAdjacentIndex(2, 3, 1)).toBeNull()
    expect(computeAdjacentIndex(1, 3, -1)).toBe(0)
    expect(computeAdjacentIndex(1, 3, 1)).toBe(2)
    expect(computeAdjacentIndex(0, 1, 1)).toBeNull()

    const original = ['a', 'b', 'c']
    expect(moveItemInList(original, 2, 0)).toEqual(['c', 'a', 'b'])
    expect(original).toEqual(['a', 'b', 'c'])
    expect(moveItemInList(original, -1, 1)).toEqual(['a', 'b', 'c'])
  })

  it('announces polite status updates and restores focus with disabled-boundary fallback', async () => {
    const container = document.createElement('div')
    container.tabIndex = 0
    const prevBtn = document.createElement('button')
    prevBtn.dataset.reorderControl = 'prev'
    prevBtn.disabled = true
    const nextBtn = document.createElement('button')
    nextBtn.dataset.reorderControl = 'next'
    container.append(prevBtn, nextBtn)
    document.body.appendChild(container)

    const { statusMessage, announceMove, restoreFocus } = useListReorder()
    announceMove('Track 2', 0, 3)
    expect(statusMessage.value).toBe('Moved Track 2 to position 1 of 3')

    let scrolled = false
    await restoreFocus(() => resolveReorderFocusTarget(container, 'prev'), {
      scrollIntoView: () => {
        scrolled = true
      },
    })

    expect(scrolled).toBe(true)
    expect(document.activeElement).toBe(nextBtn)
    container.remove()
  })
})
