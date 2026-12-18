/**
 * Unit tests for ServiceConnectionModal.vue
 * Tests component rendering, service connection flow, and user interactions
 */
import { describe, it, expect, beforeEach, vi } from 'vitest';
import { mount, flushPromises } from '@vue/test-utils';
import ServiceConnectionModal from '../../components/ServiceConnectionModal.vue';
import { mockInvoke, resetMocks } from '../setup';

describe('ServiceConnectionModal', () => {
    beforeEach(() => {
        resetMocks();
    });

    it('shows loading state during connection', async () => {
        let resolveAuth: (value: unknown) => void;
        mockInvoke((command) => {
            if (command === 'start_auth_and_save') {
                return new Promise((resolve) => {
                    resolveAuth = resolve;
                });
            }
            return null;
        });

        const wrapper = mount(ServiceConnectionModal, { global: { stubs: { teleport: true } },
            props: { modelValue: true }
        });

        // Click Qobuz button
        const buttons = wrapper.findAll('button');
        const qobuzButton = buttons.find(b => b.text().includes('Qobuz'));
        await qobuzButton!.trigger('click');

        // Should show loading spinner
        expect(wrapper.find('.animate-spin').exists()).toBe(true);

        // Resolve the promise
        resolveAuth!({
            success: true,
            data: { display_name: 'Qobuz User' },
            error: null
        });
        await flushPromises();

        // Loading should be gone
        expect(wrapper.find('.animate-spin').exists()).toBe(false);
    });

    it('shows error message on auth failure', async () => {
        mockInvoke((command) => {
            if (command === 'start_auth_and_save') {
                return {
                    success: false,
                    data: null,
                    error: 'Authentication failed'
                };
            }
            return null;
        });

        const wrapper = mount(ServiceConnectionModal, { global: { stubs: { teleport: true } },
            props: { modelValue: true }
        });

        // Click Tidal button
        const buttons = wrapper.findAll('button');
        const tidalButton = buttons.find(b => b.text().includes('Tidal'));
        await tidalButton!.trigger('click');
        await flushPromises();

        // Should show error banner
        expect(wrapper.text()).toContain('Authentication failed');
    });
});
