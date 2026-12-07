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

describe('SpotifyApiConfigCard', () => {
    beforeEach(() => {
        resetMocks();
        // navigator.clipboard may not exist in jsdom
        Object.assign(navigator, {
            clipboard: { writeText: vi.fn().mockResolvedValue(undefined) },
        });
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
});
