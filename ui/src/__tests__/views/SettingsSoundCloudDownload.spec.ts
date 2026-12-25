/** D12 (#467): the SoundCloud card shows the download state the backend measured. */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { mockInvoke, resetMocks, defaultInvokeHandler } from '../setup'
import type { Account, Service } from '@/api/types'
import SettingsServices from '@/views/settings/SettingsServices.vue'

const services: Service[] = [{ id: 5, name: 'soundcloud', supports_download: 1, max_quality: 'lossy' }]

const account: Account = {
  id: 21,
  service_id: 5,
  service_name: 'soundcloud',
  display_name: 'SoundCloud',
  email: null,
  is_active: true,
  state: 'enabled',
  last_synced: null,
  created_at: null,
  credentials_invalid: false,
}

async function mountWith(status: () => unknown, accounts: Account[] = [account]) {
  mockInvoke((command) => {
    if (command === 'get_services') return services
    if (command === 'get_accounts') return accounts
    if (command === 'get_soundcloud_download_status') return status()
    if (command.startsWith('get_')) return []
    return defaultInvokeHandler(command)
  })
  const wrapper = mount(SettingsServices, { global: { stubs: { ServiceConnectionModal: true } } })
  await flushPromises()
  await flushPromises()
  return wrapper
}

const line = '[data-testid="soundcloud-download-status"]'

describe('SettingsServices — SoundCloud download status', () => {
  beforeEach(() => {
    resetMocks()
    vi.clearAllMocks()
  })

  it('says what gets downloaded when the adapter is ready', async () => {
    const wrapper = await mountWith(() => ({ state: 'ready' }))
    expect(wrapper.get(line).text()).toMatch(/Downloads ready/)
  })

  it('does not invent a state when the backend cannot answer', async () => {
    const wrapper = await mountWith(() => {
      throw new Error('offline')
    })
    expect(wrapper.get(line).text()).toMatch(/unknown/)
  })

  it('shows nothing without an account', async () => {
    const wrapper = await mountWith(() => ({ state: 'ready' }), [])
    expect(wrapper.find(line).exists()).toBe(false)
  })
})
