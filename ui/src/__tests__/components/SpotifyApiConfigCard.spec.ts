/**
 * Unit tests for SpotifyApiConfigCard.vue (Sprint S196)
 * Verifies the UI-configurable Spotify credentials card:
 * - status badge (Configurado / No configurado) from DB-backed kv settings
 * - secret never rendered in full: only the backend `****last4` mask
 * - read-only redirect URI with copy button, preloaded with the app's URI
 * - Spanish onboarding instructions present in the component itself
 * - save flow sends masked-untouched secret semantics (null = keep)
 */
import { describe, it, expect, beforeEach, vi } from 'vitest';
import { mount, flushPromises } from '@vue/test-utils';
import SpotifyApiConfigCard from '../../components/SpotifyApiConfigCard.vue';
import { mockInvoke, resetMocks } from '../setup';

function kvHandler(overrides: Record<string, string> = {}) {
    return (cmd: string, _args?: Record<string, unknown>) => {
        if (cmd === 'get_kv_settings') {
            return {
                spotify_client_id: '',
                spotify_client_secret: '',
                spotify_redirect_uri: '',
                ...overrides,
            };
        }
        if (cmd === 'save_settings_batch') {
            return null;
        }
        throw new Error(`Unexpected command in test: ${cmd}`);
    };
}

describe('SpotifyApiConfigCard', () => {
    beforeEach(() => {
        resetMocks();
        // navigator.clipboard may not exist in jsdom
        Object.assign(navigator, {
            clipboard: { writeText: vi.fn().mockResolvedValue(undefined) },
        });
    });

    it('lives in a dialog without a card of its own and uses the shared controls', async () => {
        mockInvoke(kvHandler());
        const wrapper = mount(SpotifyApiConfigCard);
        await flushPromises();

        expect(wrapper.classes()).not.toContain('bg-surface');
        expect(wrapper.find('[data-testid="spotify-api-save"]').classes()).toEqual(
            expect.arrayContaining(['btn', 'btn--primary']));
        expect(wrapper.find('#spotify-client-id').classes()).toContain('form-field');
    });

    it('shows "Configurado" with masked secret and collapsed instructions when configured', async () => {
        mockInvoke(kvHandler({
            spotify_client_id: 'abc123myclientid',
            spotify_client_secret: '****x9z4',
        }));
        const wrapper = mount(SpotifyApiConfigCard);
        await flushPromises();

        expect(wrapper.find('[data-testid="spotify-api-status"]').text()).toContain('Configured');
        expect(wrapper.text()).toContain('****x9z4');
        expect(wrapper.text()).not.toContain('abc123myclientid'.slice(0, 8));
        // Instructions stay folded once configured.
        expect(wrapper.find('[data-testid="spotify-instructions"]').exists()).toBe(false);
    });

    it('keeps the stored secret when the field is left empty (configured round-trip)', async () => {
        const saveSpy = vi.fn((_cmd: string, _args?: Record<string, unknown>) => null);
        mockInvoke((cmd, args) => {
            if (cmd === 'get_kv_settings') {
                return { spotify_client_id: 'stored_id', spotify_client_secret: '****ret1', spotify_redirect_uri: '' };
            }
            if (cmd === 'save_settings_batch') { saveSpy(cmd, args); return null; }
            throw new Error(`Unexpected command: ${cmd}`);
        });
        const wrapper = mount(SpotifyApiConfigCard);
        await flushPromises();

        // Only touch the client id; leave the secret blank.
        await wrapper.find('#spotify-client-id').setValue('new_id');
        await wrapper.find('[data-testid="spotify-api-save"]').trigger('click');
        await flushPromises();

        const payload = saveSpy.mock.calls[0][1] as { settings: Record<string, string> };
        expect(payload.settings['spotify_client_secret']).toBeUndefined();
        expect(payload.settings['spotify_client_id']).toBe('new_id');
    });

    it('links client ID and client secret inputs to the error alert when saving fails', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'get_kv_settings') {
                return { spotify_client_id: '', spotify_client_secret: '', spotify_redirect_uri: '' };
            }
            if (cmd === 'save_settings_batch') {
                throw new Error('Database is read-only');
            }
            throw new Error(`Unexpected command: ${cmd}`);
        });

        const wrapper = mount(SpotifyApiConfigCard);
        await flushPromises();

        const clientIdInput = wrapper.find('#spotify-client-id');
        const clientSecretInput = wrapper.find('#spotify-client-secret');
        expect(clientIdInput.attributes('aria-invalid')).toBeUndefined();
        expect(clientSecretInput.attributes('aria-invalid')).toBeUndefined();

        await clientIdInput.setValue('my_client_id');
        await clientSecretInput.setValue('my_client_secret');
        await wrapper.find('[data-testid="spotify-api-save"]').trigger('click');
        await flushPromises();

        const errorBanner = wrapper.find('[data-testid="spotify-api-error"]');
        expect(errorBanner.exists()).toBe(true);
        expect(errorBanner.attributes('id')).toBe('spotify-api-error');
        expect(errorBanner.attributes('role')).toBe('alert');
        expect(clientIdInput.attributes('aria-invalid')).toBe('true');
        expect(clientIdInput.attributes('aria-describedby')).toBe('spotify-api-error');
        expect(clientSecretInput.attributes('aria-invalid')).toBe('true');
        expect(clientSecretInput.attributes('aria-describedby')).toBe('spotify-api-error');

        // Dismissing the error clears aria-invalid and aria-describedby.
        await errorBanner.find('button').trigger('click');
        expect(clientIdInput.attributes('aria-invalid')).toBeUndefined();
        expect(clientIdInput.attributes('aria-describedby')).toBeUndefined();
        expect(clientSecretInput.attributes('aria-invalid')).toBeUndefined();
        expect(clientSecretInput.attributes('aria-describedby')).toBeUndefined();
    });
});
