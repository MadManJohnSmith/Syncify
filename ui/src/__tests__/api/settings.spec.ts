/**
 * settings.spec.ts
 * Regression tests: get_download_settings tolerates every legacy payload shape.
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { getDownloadSettings, deriveStagingRoot, determinePathStatus, getEffectiveDownloadPreferences, saveEffectiveDownloadPreferences, getSettingsByKeys, saveSetting, getServicePreferredAccounts, setServicePreferredAccount, getCrossfadeSettings, setCrossfadeSettings, clampCrossfadeSeconds, CROSSFADE_MAX_SECONDS, getPlaybackGainSettings, setPlaybackGainSettings, clampPlaybackGainTargetLufs, PLAYBACK_GAIN_TARGET_MIN_LUFS, PLAYBACK_GAIN_TARGET_MAX_LUFS, PLAYBACK_GAIN_TARGET_DEFAULT_LUFS, downloadQualityLabelForCaps } from '@/api/settings';
import type { EffectiveDownloadPreferences } from '@/api/types';
import { invoke } from '@tauri-apps/api/core';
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
        expect(settings.download_path_configured).toBe(true);
        expect(settings.temporary_root).toBe(deriveStagingRoot('E:\\Lib'));
        expect(settings.concurrent_downloads).toBe(5);
    });

    it('reports download_path_configured as false when falling back to default download path', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'get_kv_settings') return {};
            if (cmd === 'get_folder_settings') return { id: 1, base_folder: '' };
            if (cmd === 'get_default_download_path') return '/home/user/Music/Syncify';
            return null;
        });

        const settings = await getDownloadSettings();

        expect(settings.download_path).toBe('/home/user/Music/Syncify');
        expect(settings.download_path_configured).toBe(false);
    });

    it('preserves explicit download_path_configured from get_download_settings and defaults missing flag to false', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'get_download_settings') {
                return { download_path: '/music/Syncify', download_path_configured: true };
            }
            return null;
        });
        expect((await getDownloadSettings()).download_path_configured).toBe(true);

        mockInvoke((cmd) => {
            if (cmd === 'get_download_settings') {
                return { download_path: '/music/Syncify', download_path_configured: false };
            }
            return null;
        });
        expect((await getDownloadSettings()).download_path_configured).toBe(false);

        mockInvoke((cmd) => {
            if (cmd === 'get_download_settings') {
                return { download_path: '/music/Syncify' };
            }
            return null;
        });
        expect((await getDownloadSettings()).download_path_configured).toBe(false);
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

describe('download quality label (#606)', () => {
    it.each([
        { args: [] as string[], expected: 'hires' },
        { args: ['any'], expected: 'hires' },
        { args: ['hires'], expected: 'hires' },
        // Tidal's seed row (`master`) is the top tier, not lossless.
        { args: ['master'], expected: 'hires' },
        { args: ['any', 'lossless'], expected: 'lossless' },
        { args: ['lossless', 'hires'], expected: 'lossless' },
        { args: ['lossless', 'high'], expected: 'high' },
        { args: ['hires', 'inherit'], expected: 'hires' },
    ])('takes the strictest of the global and per-service caps: $args', ({ args, expected }) => {
        expect(downloadQualityLabelForCaps(...args)).toBe(expected);
    });
});

describe('animated FLAC cover embed API wrappers (#623)', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    it('routes embedAnimatedCover through effective download preferences and KV wrappers', async () => {
        const samplePrefs = {
            downloadPath: '/music',
            stagingPath: '/music/.staging',
            pathStatus: 'valid',
            freeSpaceBytes: 1024,
            maxQuality: 'hires',
            preferredFormat: 'flac',
            fallbackAction: 'try_next',
            allowDowngrade: true,
            strictQuality: false,
            preferredDownloadService: 'qobuz',
            servicePriorityOrder: ['qobuz'],
            serviceQualities: [],
            maxConcurrentDownloads: 2,
            rateLimitDelayMs: 0,
            maxRetries: 3,
            retryDelaySeconds: 5,
            generateLyricsLrc: true,
            generateCoverArt: true,
            generateAnimatedCover: true,
            embedAnimatedCover: false,
            generateBooklet: true,
            generateArtistSidecars: true,
            autoSyncEnabled: false,
            syncIntervalValue: 1,
            syncIntervalUnit: 'hours',
            syncOnStartup: false,
            backgroundDownload: false,
            pauseOnMetered: false,
            pauseOnLowBattery: false,
            folderTemplate: '{AlbumArtist}/{Album}',
            fileTemplate: '{TrackNumber:pad2}. {Title}',
            artistSeparator: ', ',
            replaceSpacesWith: null,
            maxPathLength: 255,
        } satisfies EffectiveDownloadPreferences;

        mockInvoke((cmd, args) => {
            if (cmd === 'get_effective_download_preferences') return samplePrefs;
            if (cmd === 'save_effective_download_preferences') {
                return (args as { preferences: EffectiveDownloadPreferences }).preferences;
            }
            if (cmd === 'get_kv_settings') return { dl_embed_animated_cover: 'true' };
            return null;
        });

        const loaded = await getEffectiveDownloadPreferences();
        expect(loaded.embedAnimatedCover).toBe(false);

        const saved = await saveEffectiveDownloadPreferences({ ...samplePrefs, embedAnimatedCover: true });
        expect(saved.embedAnimatedCover).toBe(true);
        expect(invoke).toHaveBeenCalledWith('save_effective_download_preferences', {
            preferences: expect.objectContaining({ embedAnimatedCover: true }),
        });

        const kv = await getSettingsByKeys(['dl_embed_animated_cover']);
        expect(kv.dl_embed_animated_cover).toBe('true');

        await saveSetting('dl_embed_animated_cover', 'true');
        expect(invoke).toHaveBeenCalledWith('save_setting', {
            key: 'dl_embed_animated_cover',
            value: 'true',
        });
    });
});
