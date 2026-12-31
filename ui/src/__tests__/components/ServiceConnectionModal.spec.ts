/**
 * Unit tests for ServiceConnectionModal.vue
 * Tests stateless service picker rendering, dynamic labels, selection emission, and dismissal.
 */
import { describe, it, expect, beforeEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import ServiceConnectionModal from '../../components/ServiceConnectionModal.vue'
import { mockInvoke, resetMocks } from '../setup'

describe('ServiceConnectionModal', () => {
  beforeEach(() => {
    resetMocks()
  })

  it('renders all six services with dynamic Connect and Add another account labels', () => {
    const wrapper = mount(ServiceConnectionModal, {
      global: { stubs: { teleport: true } },
      props: {
        modelValue: true,
        connectedServices: ['spotify', 'apple'],
      },
    })

    expect(wrapper.find('[data-testid="service-picker-status-spotify"]').text()).toBe(
      'Add another account',
    )
    expect(wrapper.find('[data-testid="service-picker-status-apple_music"]').text()).toBe(
      'Add another account',
    )
    expect(wrapper.find('[data-testid="service-picker-status-tidal"]').text()).toBe('Connect')
    expect(wrapper.find('[data-testid="service-picker-status-qobuz"]').text()).toBe('Connect')
    expect(wrapper.find('[data-testid="service-picker-status-deezer"]').text()).toBe('Connect')
    expect(wrapper.find('[data-testid="service-picker-status-soundcloud"]').text()).toBe('Connect')
  })

  it('closes immediately and emits select without invoking legacy start_auth_and_save', async () => {
    const commands: string[] = []
    mockInvoke((command) => {
      commands.push(command)
      return null
    })

    const wrapper = mount(ServiceConnectionModal, {
      global: { stubs: { teleport: true } },
      props: { modelValue: true },
    })

    await wrapper.find('[data-testid="service-picker-option-qobuz"]').trigger('click')
    await flushPromises()

    expect(wrapper.emitted('update:modelValue')).toEqual([[false]])
    expect(wrapper.emitted('select')).toEqual([['qobuz']])
    expect(commands).not.toContain('start_auth_and_save')
    expect(commands).toHaveLength(0)
  })

  it('keeps Cancel enabled and dismisses the modal when clicked', async () => {
    const wrapper = mount(ServiceConnectionModal, {
      global: { stubs: { teleport: true } },
      props: {
        modelValue: true,
        disabled: true,
      },
    })

    const cancelButton = wrapper.find('[data-testid="service-picker-cancel"]')
    expect(cancelButton.attributes('disabled')).toBeUndefined()

    // Service options are disabled when a login is already in flight
    const tidalButton = wrapper.find('[data-testid="service-picker-option-tidal"]')
    expect(tidalButton.attributes('disabled')).toBeDefined()
    await tidalButton.trigger('click')
    expect(wrapper.emitted('select')).toBeUndefined()

    // Cancel always dismisses the modal
    await cancelButton.trigger('click')
    expect(wrapper.emitted('update:modelValue')).toEqual([[false]])
  })
})
