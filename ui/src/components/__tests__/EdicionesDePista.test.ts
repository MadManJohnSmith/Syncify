import { describe, it, expect, vi, beforeEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import EdicionesDePista from '../EdicionesDePista.vue'

vi.mock('../../api/editions', () => ({
  getEdicionesDePista: vi.fn(),
  resolverAparicion: vi.fn(),
}))

import { getEdicionesDePista, resolverAparicion } from '../../api/editions'

const listar = vi.mocked(getEdicionesDePista)
const resolver = vi.mocked(resolverAparicion)

const aparicion = (extra: Record<string, unknown> = {}) => ({
  item_id: 11,
  service: 'qobuz',
  service_track_id: '434547369',
  album: 'Greatest Hits',
  validation_status: 'needs_review',
  ...extra,
})

describe('EdicionesDePista', () => {
  beforeEach(() => {
    listar.mockReset()
    resolver.mockReset()
    resolver.mockResolvedValue(undefined)
  })

  it('confirmar conserva la aparicion y recarga', async () => {
    listar.mockResolvedValue([aparicion()])
    const wrapper = mount(EdicionesDePista, { props: { trackId: 7 } })
    await flushPromises()
    await wrapper.find('[data-testid="ediciones-toggle"]').trigger('click')

    await wrapper.find('[data-testid="edicion-confirmar"]').trigger('click')
    await flushPromises()

    expect(resolver).toHaveBeenCalledWith(11, 7, true)
    expect(listar).toHaveBeenCalledTimes(2)
  })

  it('descartar borra la aparicion y recarga', async () => {
    listar.mockResolvedValue([aparicion()])
    const wrapper = mount(EdicionesDePista, { props: { trackId: 7 } })
    await flushPromises()
    await wrapper.find('[data-testid="ediciones-toggle"]').trigger('click')

    await wrapper.find('[data-testid="edicion-descartar"]').trigger('click')
    await flushPromises()

    expect(resolver).toHaveBeenCalledWith(11, 7, false)
    expect(listar).toHaveBeenCalledTimes(2)
  })

  it('no consulta si no hay pista seleccionada', async () => {
    mount(EdicionesDePista, { props: { trackId: null } })
    await flushPromises()

    expect(listar).not.toHaveBeenCalled()
  })
})
