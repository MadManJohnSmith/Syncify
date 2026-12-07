/**
 * settings.spec.ts
 * Regression tests: get_download_settings tolerates every legacy payload shape.
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { getDownloadSettings, deriveStagingRoot, clampCrossfadeSeconds, getPlaybackGainSettings, PLAYBACK_GAIN_TARGET_MIN_LUFS, PLAYBACK_GAIN_TARGET_MAX_LUFS, PLAYBACK_GAIN_TARGET_DEFAULT_LUFS, downloadQualityLabelForCaps } from '@/api/settings';
import { mockInvoke, resetMocks } from '../setup';

describe('settings_handles_missing_fields_test', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    it('falls back to KV settings when the command resolves null', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'get_kv_settings') return { dl_download_path: 'E:\\Lib', dl_concurrent_downloads: '5' };
            if (cmd === 'get_default_download_path') return 'C:\\Fallback';
            return null;
        });

        const settings = await getDownloadSettings();

        expect(settings.download_path).toBe('E:\\Lib');
        expect(settings.temporary_root).toBe(deriveStagingRoot('E:\\Lib'));
        expect(settings.concurrent_downloads).toBe(5);
    });

    it('deriveStagingRoot tolerates unknown and non-string inputs without throwing TypeError', () => {
        expect(deriveStagingRoot(null)).toBe('');
        expect(deriveStagingRoot(undefined)).toBe('');
        expect(deriveStagingRoot([])).toBe('');
        expect(deriveStagingRoot(['some/path'])).toBe('');
        expect(deriveStagingRoot({})).toBe('');
        expect(deriveStagingRoot(123)).toBe('');
        expect(deriveStagingRoot('   ')).toBe('');
        expect(deriveStagingRoot('/music/library')).toBe('/music/library/.staging');
        expect(deriveStagingRoot('C:\\Music\\Library\\')).toBe('C:\\Music\\Library\\.staging');
    });

});

// P06b (#414): the crossfade setting is 0–12 s and 0 means gapless.
describe('crossfade settings wrappers', () => {
    it('clampCrossfadeSeconds covers the boundaries', () => {
        expect(clampCrossfadeSeconds(0)).toBe(0);
        expect(clampCrossfadeSeconds(12)).toBe(12);
        expect(clampCrossfadeSeconds(12.5)).toBe(12);
        expect(clampCrossfadeSeconds(-0.5)).toBe(0);
        expect(clampCrossfadeSeconds(Number.POSITIVE_INFINITY)).toBe(0);
    });
});
// P07b (#415) y P08 (#139): the playback gain setting is off/track/album/agc
// plus a -35..-6 LUFS target, persisted separately from the download
// ReplayGain tagging mode. `agc` is the mutually exclusive alternative to
// ReplayGain.
describe('playback gain settings wrappers', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    it('sanitizes corrupt payloads instead of leaking them to the view', async () => {
        mockInvoke((cmd) => (cmd === 'get_playback_gain_settings' ? null : null));
        await expect(getPlaybackGainSettings()).resolves.toEqual({
            mode: 'off',
            target_lufs: PLAYBACK_GAIN_TARGET_DEFAULT_LUFS,
        });

        mockInvoke((cmd) => (cmd === 'get_playback_gain_settings'
            ? { mode: 'both', target_lufs: 99 }
            : null));
        await expect(getPlaybackGainSettings()).resolves.toEqual({
            mode: 'off',
            target_lufs: PLAYBACK_GAIN_TARGET_MAX_LUFS,
        });

        mockInvoke((cmd) => (cmd === 'get_playback_gain_settings'
            ? { mode: 'track', target_lufs: -99 }
            : null));
        await expect(getPlaybackGainSettings()).resolves.toEqual({
            mode: 'track',
            target_lufs: PLAYBACK_GAIN_TARGET_MIN_LUFS,
        });
    });
});

describe('download quality label (#606)', () => {
    it('asks for the top tier when no cap applies', () => {
        expect(downloadQualityLabelForCaps()).toBe('hires');
        expect(downloadQualityLabelForCaps('any')).toBe('hires');
        expect(downloadQualityLabelForCaps('hires')).toBe('hires');
        // Tidal's seed row (`master`) is the top tier, not lossless.
        expect(downloadQualityLabelForCaps('master')).toBe('hires');
    });

    it('takes the strictest of the global and per-service caps', () => {
        expect(downloadQualityLabelForCaps('any', 'lossless')).toBe('lossless');
        expect(downloadQualityLabelForCaps('lossless', 'hires')).toBe('lossless');
        expect(downloadQualityLabelForCaps('lossless', 'high')).toBe('high');
        expect(downloadQualityLabelForCaps('hires', 'inherit')).toBe('hires');
    });
});
