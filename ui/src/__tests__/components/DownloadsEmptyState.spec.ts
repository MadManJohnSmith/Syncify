/**
 * DownloadsEmptyState.spec.ts
 * Cada estado vacío dice qué pasa y ofrece solo la acción que le toca.
 */
import { describe, it, expect } from 'vitest'
import { mount } from '@vue/test-utils'
import DownloadsEmptyState from '@/components/DownloadsEmptyState.vue'

describe('DownloadsEmptyState', () => {
  it('cargando no ofrece acciones', () => {
    const wrapper = mount(DownloadsEmptyState, { props: { variant: 'loading', title: 'Loading the queue…' } })
    expect(wrapper.find('[data-testid="downloads-empty-title"]').text()).toBe('Loading the queue…')
    expect(wrapper.findAll('button')).toHaveLength(0)
  })

  it('con filtros activos ofrece limpiarlos', async () => {
    const wrapper = mount(DownloadsEmptyState, {
      props: { variant: 'filtered', title: 'No tracks match these filters', description: 'Try adjusting your search or filters.' },
    })
    expect(wrapper.text()).toContain('Try adjusting your search or filters.')
    await wrapper.find('[data-testid="empty-clear-filters"]').trigger('click')
    expect(wrapper.emitted('clear-filters')).toHaveLength(1)
    expect(wrapper.find('[data-testid="empty-download-favorites"]').exists()).toBe(false)
  })

  it('la cola vacía ofrece descargar favoritos o abrir la biblioteca', async () => {
    const wrapper = mount(DownloadsEmptyState, { props: { variant: 'empty', title: 'No downloads yet' } })
    await wrapper.find('[data-testid="empty-download-favorites"]').trigger('click')
    await wrapper.find('[data-testid="empty-open-library"]').trigger('click')
    expect(wrapper.emitted('download-favorites')).toHaveLength(1)
    expect(wrapper.emitted('open-library')).toHaveLength(1)
  })

  it('una pestaña vacía solo informa', () => {
    const wrapper = mount(DownloadsEmptyState, { props: { variant: 'tab', title: 'No failed downloads' } })
    expect(wrapper.text()).toContain('No failed downloads')
    expect(wrapper.findAll('button')).toHaveLength(0)
  })
})
