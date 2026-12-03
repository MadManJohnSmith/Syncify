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

    it('derives safe defaults when the payload is an empty object', async () => {
        mockInvoke((cmd) => (cmd === 'get_download_settings' ? {} : null));

        const settings = await getDownloadSettings();

        expect(settings.download_path).toBe('');
        expect(settings.temporary_root).toBe('');
        expect(settings.concurrent_downloads).toBe(3); // default concurrency
        expect(settings.fallback_action).toBe('try_next');
        expect(settings.folder_settings?.folder_template).toBe('{AlbumArtist}/{Album}');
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

    it('reads and persists the preferred account per service', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'get_service_preferred_accounts') {
                return [{ service_name: 'qobuz', account_id: 7, updated_at: '2026-11-18 10:00:00' }];
            }
            if (cmd === 'set_service_preferred_account') {
                return { service_name: 'qobuz', account_id: 8, updated_at: '2026-11-18 10:05:00' };
            }
            return null;
        });

        const rows = await getServicePreferredAccounts();
        expect(rows).toEqual([
            { service_name: 'qobuz', account_id: 7, updated_at: '2026-11-18 10:00:00' },
        ]);

        const saved = await setServicePreferredAccount('qobuz', 8);
        expect(saved?.account_id).toBe(8);
        expect(invoke).toHaveBeenCalledWith('set_service_preferred_account', {
            serviceName: 'qobuz',
            accountId: 8,
        });

        await setServicePreferredAccount('qobuz', null);
        expect(invoke).toHaveBeenCalledWith('set_service_preferred_account', {
            serviceName: 'qobuz',
            accountId: null,
        });
    });
});

// P06b (#414): the crossfade setting is 0–12 s and 0 means gapless.
describe('crossfade settings wrappers', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    it('reads the persisted value and clamps corrupt payloads to the legal range', async () => {
        mockInvoke((cmd) => (cmd === 'get_crossfade_settings' ? { seconds: 7.5 } : null));
        await expect(getCrossfadeSettings()).resolves.toEqual({ seconds: 7.5 });

        mockInvoke((cmd) => (cmd === 'get_crossfade_settings' ? { seconds: 99 } : null));
        await expect(getCrossfadeSettings()).resolves.toEqual({ seconds: CROSSFADE_MAX_SECONDS });

        mockInvoke((cmd) => (cmd === 'get_crossfade_settings' ? { seconds: -2 } : null));
        await expect(getCrossfadeSettings()).resolves.toEqual({ seconds: 0 });

        // A missing/null payload (e.g. an older backend) means off, not a crash.
        mockInvoke((cmd) => (cmd === 'get_crossfade_settings' ? null : null));
        await expect(getCrossfadeSettings()).resolves.toEqual({ seconds: 0 });
    });

    it('persists the value through the typed command with camelCase args', async () => {
        mockInvoke((cmd, args) => (cmd === 'set_crossfade_settings'
            ? { seconds: (args as { seconds: number }).seconds }
            : null));

        await expect(setCrossfadeSettings(9.5)).resolves.toEqual({ seconds: 9.5 });
        expect(invoke).toHaveBeenCalledWith('set_crossfade_settings', { seconds: 9.5 });
    });

    it('never emits a value outside 0–12 s', async () => {
        mockInvoke((cmd, args) => (cmd === 'set_crossfade_settings'
            ? { seconds: (args as { seconds: number }).seconds }
            : null));

        await setCrossfadeSettings(20);
        expect(invoke).toHaveBeenLastCalledWith('set_crossfade_settings', { seconds: 12 });

        await setCrossfadeSettings(-3);
        expect(invoke).toHaveBeenLastCalledWith('set_crossfade_settings', { seconds: 0 });

        await setCrossfadeSettings(Number.NaN);
        expect(invoke).toHaveBeenLastCalledWith('set_crossfade_settings', { seconds: 0 });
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

    it('reads the persisted mode and target', async () => {
        mockInvoke((cmd) => (cmd === 'get_playback_gain_settings'
            ? { mode: 'album', target_lufs: -14 }
            : null));

        await expect(getPlaybackGainSettings()).resolves.toEqual({
            mode: 'album',
            target_lufs: -14,
        });
    });

    it('accepts the AGC alternative mode', async () => {
        mockInvoke((cmd) => (cmd === 'get_playback_gain_settings'
            ? { mode: 'agc', target_lufs: -16 }
            : null));

        await expect(getPlaybackGainSettings()).resolves.toEqual({
            mode: 'agc',
            target_lufs: -16,
        });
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

    it('persists through the typed command with the settings payload', async () => {
        mockInvoke((cmd, args) => (cmd === 'set_playback_gain_settings'
            ? (args as { settings: unknown }).settings
            : null));

        await expect(setPlaybackGainSettings({ mode: 'track', target_lufs: -14 }))
            .resolves.toEqual({ mode: 'track', target_lufs: -14 });
        expect(invoke).toHaveBeenCalledWith('set_playback_gain_settings', {
            settings: { mode: 'track', target_lufs: -14 },
        });

        await expect(setPlaybackGainSettings({ mode: 'agc', target_lufs: -16 }))
            .resolves.toEqual({ mode: 'agc', target_lufs: -16 });
        expect(invoke).toHaveBeenLastCalledWith('set_playback_gain_settings', {
            settings: { mode: 'agc', target_lufs: -16 },
        });
    });

    it('never emits a mode or target outside the legal range', async () => {
        mockInvoke((cmd, args) => (cmd === 'set_playback_gain_settings'
            ? (args as { settings: unknown }).settings
            : null));

        // Los tipos impiden un modo inválido; el wrapper se defiende igual.
        await setPlaybackGainSettings({ mode: 'both' as 'off', target_lufs: 30 });
        expect(invoke).toHaveBeenLastCalledWith('set_playback_gain_settings', {
            settings: { mode: 'off', target_lufs: PLAYBACK_GAIN_TARGET_MAX_LUFS },
        });

        await setPlaybackGainSettings({ mode: 'album', target_lufs: -99 });
        expect(invoke).toHaveBeenLastCalledWith('set_playback_gain_settings', {
            settings: { mode: 'album', target_lufs: PLAYBACK_GAIN_TARGET_MIN_LUFS },
        });

        await setPlaybackGainSettings({ mode: 'track', target_lufs: Number.NaN });
        expect(invoke).toHaveBeenLastCalledWith('set_playback_gain_settings', {
            settings: { mode: 'track', target_lufs: PLAYBACK_GAIN_TARGET_DEFAULT_LUFS },
        });
    });

    it('clampPlaybackGainTargetLufs covers the boundaries', () => {
        expect(clampPlaybackGainTargetLufs(PLAYBACK_GAIN_TARGET_MIN_LUFS)).toBe(-35);
        expect(clampPlaybackGainTargetLufs(PLAYBACK_GAIN_TARGET_MAX_LUFS)).toBe(-6);
        expect(clampPlaybackGainTargetLufs(-40)).toBe(-35);
        expect(clampPlaybackGainTargetLufs(-1)).toBe(-6);
        expect(clampPlaybackGainTargetLufs(Number.NaN)).toBe(PLAYBACK_GAIN_TARGET_DEFAULT_LUFS);
        expect(clampPlaybackGainTargetLufs(Number.POSITIVE_INFINITY)).toBe(
            PLAYBACK_GAIN_TARGET_DEFAULT_LUFS,
        );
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
