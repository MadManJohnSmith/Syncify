// #750: el correo sale enmascarado; un clic lo muestra y otro lo oculta.
import { describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { invoke } from '@tauri-apps/api/core'
import AccountEmail from '@/components/AccountEmail.vue'

describe('AccountEmail', () => {
  const account = { id: 3, email: 'an•••@example.com' }

  it('revela y vuelve a ocultar la dirección completa', async () => {
    vi.mocked(invoke).mockResolvedValue([{ id: 3, email: 'ana@example.com' }])
    const wrapper = mount(AccountEmail, { props: { text: account.email, account } })
    expect(wrapper.text()).toBe('an•••@example.com')
    await wrapper.trigger('click')
    await flushPromises()
    expect(wrapper.text()).toBe('ana@example.com')
    await wrapper.trigger('click')
    expect(wrapper.text()).toBe('an•••@example.com')
  })

  it('un nombre que no es el correo no es pulsable', () => {
    const wrapper = mount(AccountEmail, { props: { text: 'Ana', account } })
    expect(wrapper.find('button').exists()).toBe(false)
  })
})
