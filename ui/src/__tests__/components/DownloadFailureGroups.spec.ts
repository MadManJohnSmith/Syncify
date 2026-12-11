/**
 * DownloadFailureGroups.spec.ts
 * Los fallos se agrupan por motivo, con texto humano y la acción que toca.
 */
import { describe, it, expect } from 'vitest'
import { mount } from '@vue/test-utils'
import DownloadFailureGroups from '@/components/DownloadFailureGroups.vue'
import { countByCause } from '@/utils/downloadFailure'

const groups = countByCause({
  timeout: 3,
  network_exhausted: 27,
  auth_invalid: 12,
  identity_conflict: 5,
  rejected_quality: 2,
})

function mountGroups(props: Record<string, unknown> = {}) {
  return mount(DownloadFailureGroups, { props: { groups, activeCause: null, ...props } })
}

describe('DownloadFailureGroups', () => {
  it('muestra un chip por motivo con su recuento, en el orden del catálogo', () => {
    const wrapper = mountGroups()
    const chips = wrapper.findAll('[data-testid^="cause-"]:not([data-testid="cause-detail"]):not([data-testid="cause-what"]):not([data-testid="cause-todo"])')
    expect(chips.map((chip) => chip.attributes('data-testid'))).toEqual([
      'cause-auth',
      'cause-identity',
      'cause-quality',
      'cause-network',
      'cause-timeout',
    ])
    expect(wrapper.find('[data-testid="cause-network"]').text()).toContain('27')
    expect(wrapper.find('[data-testid="cause-identity"]').text()).toContain('No certain match')
  })

  it('sin grupos no pinta nada (no hay fallos que explicar)', () => {
    const wrapper = mountGroups({ groups: [] })
    expect(wrapper.find('[data-testid="failure-causes"]').exists()).toBe(false)
  })

  it('sin motivo elegido ofrece reintentar los de red y reintentar todo', async () => {
    const wrapper = mountGroups()
    expect(wrapper.find('[data-testid="cause-detail"]').exists()).toBe(false)
    const retry = wrapper.find('[data-testid="retry-cause"]')
    expect(retry.text()).toContain('Retry network failures (27)')
    await retry.trigger('click')
    expect(wrapper.emitted('retry')![0]).toEqual([['network_exhausted']])

    await wrapper.find('[data-testid="retry-all-failed"]').trigger('click')
    expect(wrapper.emitted('retry-all')).toHaveLength(1)
  })

  it('elegir un chip emite su causa', async () => {
    const wrapper = mountGroups()
    await wrapper.find('[data-testid="cause-timeout"]').trigger('click')
    expect(wrapper.emitted('select')![0]).toEqual(['timeout'])
  })

  it('el motivo elegido explica qué pasó y qué hacer, y reintenta solo sus clases', async () => {
    const wrapper = mountGroups({ activeCause: 'timeout' })
    expect(wrapper.find('[data-testid="cause-what"]').text()).toContain('stopped making progress')
    expect(wrapper.find('[data-testid="cause-todo"]').text()).toContain('Retry')
    expect(wrapper.find('[data-testid="cause-timeout"]').attributes('aria-pressed')).toBe('true')

    const retry = wrapper.find('[data-testid="retry-cause"]')
    expect(retry.text()).toContain('Retry these (3)')
    await retry.trigger('click')
    expect(wrapper.emitted('retry')![0]).toEqual([['timeout']])
    // Solo hay un «retry-cause» a la vez.
    expect(wrapper.findAll('[data-testid="retry-cause"]')).toHaveLength(1)
  })

  it('«No certain match» ofrece revisar las coincidencias, la acción principal', async () => {
    const wrapper = mountGroups({ activeCause: 'identity' })
    const review = wrapper.find('[data-testid="cause-action-review"]')
    expect(review.text()).toBe('Review matches')
    await review.trigger('click')
    expect(wrapper.emitted('action')![0]).toEqual(['review', 'identity'])
    // Reintentar sigue disponible pero no es la principal.
    expect(wrapper.find('[data-testid="retry-cause"]').exists()).toBe(true)
  })

  it('el sign-in caducado lleva a Accounts y la calidad a los ajustes', async () => {
    const auth = mountGroups({ activeCause: 'auth' })
    await auth.find('[data-testid="cause-action-accounts"]').trigger('click')
    expect(auth.emitted('action')![0]).toEqual(['accounts', 'auth'])

    const quality = mountGroups({ activeCause: 'quality' })
    await quality.find('[data-testid="cause-action-settings"]').trigger('click')
    expect(quality.emitted('action')![0]).toEqual(['settings', 'quality'])
  })

  it('con la cola ocupada deshabilita los reintentos', () => {
    const wrapper = mountGroups({ busy: true })
    expect(wrapper.find('[data-testid="retry-all-failed"]').attributes('disabled')).toBeDefined()
    expect(wrapper.find('[data-testid="retry-cause"]').attributes('disabled')).toBeDefined()
  })
})
