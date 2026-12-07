/**
 * lyricsCredentials.spec.ts (LY04b, #419)
 *
 * The wrapper must call the additive IPC commands and normalise responses so
 * the Settings view never sees a missing field crash — and never sees a secret.
 */
import { describe, it, expect, beforeEach, vi } from 'vitest';
import {
    clearLyricsSourceCredential,
    getLyricsSourceCredentialStatus,
    hasLyricsCredentialSource,
    saveLyricsSourceCredential,
    testLyricsSource,
} from '@/api/lyricsCredentials';
import { mockInvoke, resetMocks } from '../setup';

describe('lyrics_credentials_api', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    it('reads presence and mask from get_lyrics_source_credential_status', async () => {
        const calls: Array<{ cmd: string; args?: Record<string, unknown> }> = [];
        mockInvoke((cmd, args) => {
            calls.push({ cmd, args });
            return {
                provider_id: 'spotify_color',
                setting_key: 'lyrics_source_spotify_sp_dc',
                credential_required: true,
                configured: true,
                masked: '••••9876',
                source: 'settings',
            };
        });

        const status = await getLyricsSourceCredentialStatus('spotify_color');

        expect(calls[0]).toEqual({
            cmd: 'get_lyrics_source_credential_status',
            args: { providerId: 'spotify_color' },
        });
        expect(status.configured).toBe(true);
        expect(status.masked).toBe('••••9876');
        expect(status.source).toBe('settings');
        expect(JSON.stringify(status)).not.toContain('AQB_');
    });

    it('maps the three probe outcomes and falls back on an unknown status', async () => {
        const probe = (status: string) => ({
            provider_id: 'spotify_color',
            status,
            detail: status === 'source_unavailable' ? 'HTTP 503' : null,
        });

        mockInvoke(() => probe('ok'));
        expect((await testLyricsSource('spotify_color')).status).toBe('ok');

        mockInvoke(() => probe('missing_credential'));
        expect((await testLyricsSource('spotify_color')).status).toBe('missing_credential');

        mockInvoke(() => probe('source_unavailable'));
        const unavailable = await testLyricsSource('spotify_color');
        expect(unavailable.status).toBe('source_unavailable');
        expect(unavailable.detail).toBe('HTTP 503');

        mockInvoke(() => ({ provider_id: 'spotify_color', status: 'weird' }));
        expect((await testLyricsSource('spotify_color')).status).toBe('source_unavailable');

        mockInvoke(() => null);
        expect(await testLyricsSource('spotify_color')).toEqual({
            provider_id: 'spotify_color',
            status: 'source_unavailable',
            detail: null,
        });
    });
});
