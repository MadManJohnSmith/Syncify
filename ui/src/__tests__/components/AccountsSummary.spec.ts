// #748: varias cuentas en una línea, con el detalle en el tooltip.
import { describe, expect, it } from 'vitest'
import { mount } from '@vue/test-utils'
import AccountsSummary from '@/components/AccountsSummary.vue'

const account = (accountId: number, displayName: string) => ({ accountId, displayName, serviceName: 'Qobuz' })

describe('AccountsSummary', () => {
  it('resume varias cuentas y las detalla al pasar el ratón', async () => {
    const wrapper = mount(AccountsSummary, {
      props: { accounts: [account(1, 'Casa'), account(2, 'Trabajo')] },
      global: { stubs: { teleport: true } },
    })
    const summary = wrapper.get('[data-testid="accounts-summary"]')
    expect(summary.text()).toBe('2 accounts')
    await summary.trigger('mouseenter')
    expect(wrapper.get('[role="tooltip"]').text()).toContain('Trabajo · Qobuz')
    await summary.trigger('mouseleave')
    expect(wrapper.find('[role="tooltip"]').exists()).toBe(false)
  })

  it('con una sola cuenta muestra su nombre', () => {
    const wrapper = mount(AccountsSummary, { props: { accounts: [account(1, 'Casa')] } })
    expect(wrapper.text()).toBe('Casa')
  })
})
