import { describe, it, expect } from 'vitest'
import { mount } from '@vue/test-utils'
import RemoveAccountDialog from '@/components/settings/RemoveAccountDialog.vue'
import BaseModal from '@/components/ui/BaseModal.vue'

describe('RemoveAccountDialog', () => {
  it('no ofrece cerrar mientras se borra la cuenta', async () => {
    const wrapper = mount(RemoveAccountDialog, {
      props: { accountLabel: 'Home', busy: false },
    })
    expect(wrapper.findComponent(BaseModal).props('hideClose')).toBe(false)

    await wrapper.setProps({ busy: true })

    expect(wrapper.findComponent(BaseModal).props('hideClose')).toBe(true)
    wrapper.unmount()
  })
})
