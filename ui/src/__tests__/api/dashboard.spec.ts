/**
 * dashboard.spec.ts
 * Regression tests: missing fields in dashboard command responses must default safely.
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import {
    getDashboardStats,
    getHealthChecks,
    getServiceHealth,
    getLibrarySnapshots,
    getDuplicateStats,
    autoResolveDuplicates,
    getListeningOverview,
} from '@/api/dashboard';
import { mockInvoke, resetMocks } from '../setup';
import {
    getStorageStats,
    invalidateStorageStatsCache,
    STORAGE_STATS_CACHE_TTL_MS,
} from '@/api/storage';

describe('dashboard_handles_missing_fields_test', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    it('normalizes auto_resolve_duplicates counters', async () => {
        mockInvoke((cmd) => (cmd === 'auto_resolve_duplicates' ? { groups_resolved: 3, tracksRemoved: 5 } : null));
        const res = await autoResolveDuplicates();
        expect(res.groups_resolved).toBe(3);
        expect(res.tracks_removed).toBe(5);

        mockInvoke(() => null);
        const empty = await autoResolveDuplicates();
        expect(empty.groups_resolved).toBe(0);
        expect(empty.tracks_removed).toBe(0);
    });

    it('sends the limit and normalizes the listening overview, dropping rows without an id', async () => {
        const calls: unknown[] = [];
        mockInvoke((cmd, args) => {
            if (cmd !== 'get_listening_overview') return null;
            calls.push(args);
            return {
                total_plays: 20,
                top_tracks: [
                    { track_id: 2, title: 'Two', artist_name: 'Ana', album_id: 0, album_title: null, cover_art_url: 'x.jpg', play_count: 9, last_played: '2026-12-01 10:00:00' },
                    { track_id: 0, title: 'Ghost', play_count: 1 },
                ],
                topArtists: [
                    { artistId: 7, name: 'Ana', imageUrl: null, playCount: 13, trackCount: 2 },
                    { artist_id: -1, name: 'Nobody' },
                ],
                recently_played: [{ trackId: 3, title: 'Three', playCount: 1, lastPlayed: '2026-12-02 08:00:00', albumId: 30 }],
            };
        });

        const res = await getListeningOverview(5);
        expect(calls).toEqual([{ limit: 5 }]);
        expect(res.total_plays).toBe(20);
        expect(res.top_tracks).toEqual([
            { track_id: 2, title: 'Two', artist_name: 'Ana', album_id: null, album_title: null, cover_art_url: 'x.jpg', play_count: 9, last_played: '2026-12-01 10:00:00' },
        ]);
        expect(res.top_artists).toEqual([{ artist_id: 7, name: 'Ana', image_url: null, play_count: 13, track_count: 2 }]);
        expect(res.recently_played.map((t) => [t.track_id, t.album_id, t.last_played])).toEqual([[3, 30, '2026-12-02 08:00:00']]);
        expect(res.rediscover).toEqual([]);
    });

    it('returns empty lists when the listening command answers nothing', async () => {
        mockInvoke(() => null);
        const res = await getListeningOverview();
        expect(res).toEqual({ total_plays: 0, top_tracks: [], top_artists: [], recently_played: [], rediscover: [] });
    });
});

describe('storage.ts in-flight coalescing and short-lived cache', () => {
    beforeEach(() => {
        resetMocks();
        invalidateStorageStatsCache();
        vi.clearAllMocks();
    });

    it('coalesces simultaneous getStorageStats calls into one IPC invocation and caches within TTL', async () => {
        vi.useFakeTimers();
        try {
            let invokeCount = 0;
            let resolvePayload!: (val: unknown) => void;
            mockInvoke((cmd) => {
                if (cmd !== 'get_storage_stats') return null;
                invokeCount += 1;
                if (invokeCount === 1) {
                    return new Promise((resolve) => {
                        resolvePayload = resolve;
                    });
                }
                return {
                    used_bytes: 2048,
                    total_bytes: 10000,
                    available_bytes: 7952,
                    path: '/music',
                    breakdown: [{ format: 'FLAC', size_bytes: 2048 }],
                };
            });

            // Simultaneous reads from StatusBar + DashboardView + diagnosticReport share one IPC call.
            const p1 = getStorageStats();
            const p2 = getStorageStats();
            const p3 = getStorageStats();
            expect(invokeCount).toBe(1);

            resolvePayload({
                used_bytes: 1024,
                total_bytes: 10000,
                available_bytes: 8976,
                path: '/music',
                breakdown: [{ format: 'FLAC', size_bytes: 1024 }],
            });
            const [r1, r2, r3] = await Promise.all([p1, p2, p3]);
            expect(r1).toEqual(r2);
            expect(r2).toEqual(r3);
            expect(r1.used_bytes).toBe(1024);

            // Follow-up read within short TTL hits frontend cache without IPC.
            const cached = await getStorageStats();
            expect(invokeCount).toBe(1);
            expect(cached.used_bytes).toBe(1024);

            // Explicit invalidation forces a fresh IPC call immediately.
            invalidateStorageStatsCache();
            const afterInvalidate = await getStorageStats();
            expect(invokeCount).toBe(2);
            expect(afterInvalidate.used_bytes).toBe(2048);

            // Advancing past TTL triggers a fresh IPC call.
            await vi.advanceTimersByTimeAsync(STORAGE_STATS_CACHE_TTL_MS + 10);
            const afterExpiry = await getStorageStats();
            expect(invokeCount).toBe(3);
            expect(afterExpiry.used_bytes).toBe(2048);
        } finally {
            vi.useRealTimers();
        }
    });
});
