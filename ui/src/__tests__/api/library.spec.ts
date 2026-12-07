/**
 * library.spec.ts
 * API wrapper tests for library.ts
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { invoke } from '@tauri-apps/api/core';
import {
    enqueueTracks,
    reconcileQueue,
    normalizeQualityPreference,
    syncLocalLibrary,
    queryLibrary,
    getArtist,
    resetLibraryDatabase
} from '@/api/library';
import { onLibraryPagesInvalidated } from '@/composables/libraryCacheInvalidation';
import { resetMocks, mockInvoke } from '../setup';

describe('libraryApi', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    describe('enqueueTracks', () => {
        it('library_handles_missing_fields_test: normalizes the real camelCase backend payload (excludedPreflight/skipReasons)', async () => {
            // The Rust EnqueueTracksResponse serializes camelCase via serde rename_all;
            // counts must not silently become 0 with a live backend.
            mockInvoke((cmd) => {
                if (cmd === 'enqueue_tracks') {
                    return {
                        selected: 3,
                        eligible: 2,
                        enqueued: 2,
                        skipped: 1,
                        deduplicated: 0,
                        excludedPreflight: [
                            { trackId: 101, title: 'Song A', artist: null, status: 'NoDownloadProvider', skipReason: 'No download provider configured' },
                            { trackId: 102, title: 'Song B', artist: 'Artist', status: 'AlreadyDownloaded', skipReason: 'Already downloaded' },
                            { trackId: 103, title: 'Song C', artist: 'Artist', status: 'StaleSource', skipReason: 'Source missing' }
                        ],
                        skipReasons: ['No download provider configured', 'Already downloaded', 'Source missing'],
                        tracks: [
                            { track_id: 1, title: 'T1', is_eligible: true, reason: '' },
                            { track_id: 2, title: 'T2', is_eligible: true, reason: '' }
                        ],
                        summary: { selected: 3, eligible: 2, enqueued: 2, skipped: 1, deduplicated: 0, alreadyDownloaded: 1, alreadyQueued: 0, noDownloadProvider: 1, rejectedQuality: 0, requiresAuth: 0, staleSource: 1 }
                    };
                }
                return null;
            });

            const res = await enqueueTracks([1, 2, 3]);

            expect(res.excluded_preflight).toBe(3);
            expect(res.skip_reasons).toHaveLength(3);
            expect(res.skipped).toBe(1);
            expect(res.deduplicated).toBe(0);
            expect(res.tracks).toHaveLength(2);
            expect(res.summary).toBeDefined();
        });
    });

    describe('normalizeQualityPreference', () => {
        it('maps quality settings constants and raw strings to canonical DB CHECK values', () => {
            expect(normalizeQualityPreference('HI_RES_LOSSLESS')).toBe('hires');
            expect(normalizeQualityPreference('hires')).toBe('hires');
            expect(normalizeQualityPreference('HI_RES')).toBe('hires');
            expect(normalizeQualityPreference('hi-res')).toBe('hires');
            expect(normalizeQualityPreference('LOSSLESS')).toBe('lossless');
            expect(normalizeQualityPreference('lossless')).toBe('lossless');
            expect(normalizeQualityPreference('flac')).toBe('lossless');
            expect(normalizeQualityPreference('HIGH')).toBe('high');
            expect(normalizeQualityPreference('320')).toBe('high');
            expect(normalizeQualityPreference('ANY')).toBe('any');
            expect(normalizeQualityPreference('auto')).toBe('any');
            expect(normalizeQualityPreference(undefined)).toBeUndefined();
            expect(normalizeQualityPreference('')).toBeUndefined();
            expect(normalizeQualityPreference('unknown_garbage')).toBeUndefined();
        });
    });

    describe('reconcileQueue', () => {
        it('library_handles_missing_fields_test: normalizes camelCase reconcile payload with safe defaults', async () => {
            mockInvoke((cmd) => {
                if (cmd === 'reconcile_queue') {
                    return {
                        selected: 10,
                        eligible: 8,
                        excludedPreflight: 2,
                        pending: 1,
                        active: 1,
                        completed: 5,
                        failed: 1,
                        skipped: 0,
                        exclusions: [
                            { trackId: 9, title: 'X', artist: null, status: 'StaleSource', skipReason: 'gone' }
                        ],
                        breakdownByReason: { stale_source: 1, no_download_provider: 1 }
                    };
                }
                return null;
            });

            const report = await reconcileQueue([9]);

            expect(report.excluded_preflight).toBe(2);
            expect(report.pending).toBe(1);
            expect(report.completed).toBe(5);
            expect(report.exclusions).toHaveLength(1);
            expect(report.exclusions[0].track_id).toBe(9);
            expect(report.exclusions[0].skip_reason).toBe('gone');
            expect(report.breakdown_by_reason['stale_source']).toBe(1);
        });
    });

    describe('syncLocalLibrary (F-01 / F-02)', () => {
        it('returns failure report on invocation rejection', async () => {
            mockInvoke((cmd) => {
                if (cmd === 'sync_local_library_cmd') {
                    throw new Error('Directory not found');
                }
                return null;
            });

            const res = await syncLocalLibrary('/non/existent');

            expect(res.success).toBe(false);
            expect(res.total_scanned).toBe(0);
            expect(res.errors).toContain('Directory not found');
        });
    });

    describe('queryLibrary (L09 #457/#466)', () => {
        const query = {
            text: null,
            serviceIds: [],
            accountIds: [],
            collections: [],
            favoritesOnly: false,
            downloadStatuses: [],
            qualityBuckets: [],
            inPlaylists: null,
            duplicates: null,
            quarantine: 'exclude' as const,
            genre: [],
            sort: 'dateAdded' as const,
            direction: 'desc' as const,
            offset: 0,
            limit: 100,
        };

        it('lee hasMore tal como lo serializa el backend (camelCase)', async () => {
            // `LibraryQueryResult` va con `rename_all = "camelCase"`: leer solo
            // `has_more` dejaba la biblioteca en la primera página (100 pistas).
            mockInvoke((cmd) => {
                if (cmd === 'query_library') {
                    return { tracks: [], total: 27918, offset: 0, limit: 100, hasMore: true };
                }
                return null;
            });
            const result = await queryLibrary(query);
            expect(result.has_more).toBe(true);
            expect(result.total).toBe(27918);
        });
    });

    describe('getArtist', () => {
        it('does not resurrect snake_case aliases for detail tracks', async () => {
            mockInvoke((cmd) => {
                if (cmd === 'get_artist') {
                    return {
                        id: 42,
                        name: 'The Beatles',
                        album_count: 0,
                        albums: [],
                        top_tracks: [{
                            id: 101,
                            title: 'Come Together',
                            album: null,
                            album_id: 10,
                            duration_ms: 259000,
                            collaborators: null,
                            sources: [{ service_id: 1, service_name: 'spotify' }],
                        }],
                        tracks_total: 1,
                    };
                }
                return null;
            });

            const detail = await getArtist(42);
            const track = detail.top_tracks[0];

            expect(track.albumId).toBeNull();
            expect(track.durationMs).toBeNull();
            expect(track.sources).toEqual([{ serviceId: 0, serviceName: '' }]);
        });
    });

    describe('resetLibraryDatabase (#490)', () => {
        it('invokes reset_database and invalidates the library pages', async () => {
            mockInvoke((cmd) => (cmd === 'reset_database' ? 'Library data has been reset.' : null));
            const reasons: string[] = [];
            const stop = onLibraryPagesInvalidated(reason => reasons.push(reason));

            const message = await resetLibraryDatabase();
            stop();

            expect(vi.mocked(invoke).mock.calls[0]?.[0]).toBe('reset_database');
            expect(message).toBe('Library data has been reset.');
            expect(reasons).toEqual(['library-reset']);
        });
    });
});
