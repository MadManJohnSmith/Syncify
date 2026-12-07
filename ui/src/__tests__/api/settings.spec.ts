/**
 * settings.spec.ts
 * Regression tests: get_download_settings tolerates every legacy payload shape.
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { getDownloadSettings, deriveStagingRoot, determinePathStatus, getServicePreferredAccounts, setServicePreferredAccount, getCrossfadeSettings, setCrossfadeSettings, clampCrossfadeSeconds, CROSSFADE_MAX_SECONDS, getPlaybackGainSettings, setPlaybackGainSettings, clampPlaybackGainTargetLufs, PLAYBACK_GAIN_TARGET_MIN_LUFS, PLAYBACK_GAIN_TARGET_MAX_LUFS, PLAYBACK_GAIN_TARGET_DEFAULT_LUFS, downloadQualityLabelForCaps } from '@/api/settings';
import { invoke } from '@tauri-apps/api/core';
import { mockInvoke, resetMocks } from '../setup';

describe('settings_handles_missing_fields_test', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    it('maps the canonical snake_case DownloadSettingsDto fields', async () => {
        mockInvoke((cmd) => (cmd === 'get_download_settings'
            ? {
                library_root: 'D:\\Music',
                staging_root: 'D:\\Music\\.staging',
                max_concurrent_downloads: 4,
                fallback_action: 'keep_both',
            }
            : null));

        const settings = await getDownloadSettings();

        expect(settings.download_path).toBe('D:\\Music');
        expect(settings.temporary_root).toBe('D:\\Music\\.staging');
        expect(settings.concurrent_downloads).toBe(4);
        expect(settings.fallback_action).toBe('keep_both');
        expect(settings.folder_settings?.base_folder).toBe('D:\\Music');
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

    it('determinePathStatus maps validation results to renderable statuses', () => {
        expect(determinePathStatus(null)).toBe('valid');
        expect(determinePathStatus({ valid: true, exists: true, is_dir: true, is_writable: true, available_bytes: 1, drive_mounted: true, canonical_path: '' })).toBe('valid');
        expect(determinePathStatus({ valid: false, exists: false, is_dir: false, is_writable: false, available_bytes: 0, drive_mounted: true, canonical_path: '' })).toBe('missing');
        expect(determinePathStatus({ valid: false, exists: true, is_dir: true, is_writable: false, available_bytes: 0, drive_mounted: true, canonical_path: '' })).toBe('not_writable');
        expect(determinePathStatus({ valid: false, exists: true, is_dir: true, is_writable: true, available_bytes: 0, drive_mounted: false, canonical_path: '' })).toBe('unavailable');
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
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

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
