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
