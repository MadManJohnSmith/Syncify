/**
 * DraggableItem.vue regression (R9).
 *
 * The row advertised "Drag to reorder" in Settings but only emitted move-up /
 * move-down from arrow buttons, so nothing could be dragged.
 */
import { describe, it, expect } from 'vitest'
import { mount } from '@vue/test-utils'
import DraggableItem from '@/components/settings/DraggableItem.vue'

/** jsdom does not implement DataTransfer, so the minimal shape is stubbed here. */
function dataTransferStub() {
  return { setData: () => {}, effectAllowed: '' }
}

function dragEvent(type: string) {
  return { dataTransfer: dataTransferStub(), type }
}

describe('DraggableItem — real drag and drop reordering', () => {
  it('reports the drop target index, zero-based', async () => {
    const wrapper = mount(DraggableItem, {
      props: { text: 'Tidal', index: 2, total: 3 },
    })

    await wrapper.trigger('dragover', dragEvent('dragover'))
    await wrapper.trigger('drop', dragEvent('drop'))

    expect(wrapper.emitted('reorder')).toEqual([[1]])
  })
})

describe('DraggableItem — el aviso de destino', () => {
  it('se quita al salir de la fila, no al pasar sobre un hijo', async () => {
    const wrapper = mount(DraggableItem, { props: { text: 'Tidal', index: 2, total: 3 } })
    await wrapper.trigger('dragover', dragEvent('dragover'))

    await wrapper.trigger('dragleave', { relatedTarget: wrapper.find('div').element })
    expect(wrapper.classes()).toContain('ring-2')

    await wrapper.trigger('dragleave', { relatedTarget: null })
    expect(wrapper.classes()).not.toContain('ring-2')
  })
})
