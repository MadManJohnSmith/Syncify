/**
 * playlists.spec.ts
 * Regression tests: playlist lists and sync counters default safely.
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import {
    aggregatePlaylists,
    displayPlaylistName,
    UNTITLED_PLAYLIST_NAME,
} from '@/utils/playlistCatalog';
import {
    getPlaylists,
    getPlaylist,
    getPendingPlaylistDuplicates,
    getPlaylistTracks,
    syncPlaylists,
    searchPlaylists,
    createPlaylist,
    addTracksToPlaylist,
    removeTracksFromPlaylist,
    reorderPlaylistTracks,
    importPlaylists,
    previewSmartPlaylistCount,
    previewSmartPlaylist,
    createSmartPlaylist,
    updateSmartPlaylist,
    getPlaylistConflictState,
    setPlaylistConflictMode,
    listPlaylistConflictReviews,
    resolvePlaylistConflictReview,
    getPlaylistPushState,
    setPlaylistPushMode,
    setPlaylistSourcePushMode,
    listPlaylistSendAccounts,
    refreshPlaylist,
    getPlaylistDuplicates,
    resolvePlaylistDuplicate,
    clonePlaylist,
    mergePlaylists,
    splitPlaylist,
    sortPlaylistTracks,
    playlistsApi,
} from '@/api/playlists';
import { onLibraryPagesInvalidated } from '@/composables/libraryCacheInvalidation';
import { mockInvoke, resetMocks } from '../setup';

describe('playlists_handles_missing_fields_test', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    it('searchPlaylists filters playlists by query matching name or description', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'get_playlists') {
                return [
                    { id: 1, name: 'Rock Classics', description: 'Best 70s and 80s' },
                    { id: 2, name: 'Jazz Chill', description: 'Relaxing jazz vibes' },
                    { id: 3, name: 'Electronic', description: 'Classics and modern synth' },
                ];
            }
            return null;
        });

        const all = await searchPlaylists('');
        expect(all).toHaveLength(3);

        const rock = await searchPlaylists('rock');
        expect(rock).toHaveLength(1);
        expect(rock[0].name).toBe('Rock Classics');

        const classics = await searchPlaylists('classics');
        expect(classics).toHaveLength(2);
    });

    it('importPlaylists routes every supported service to a registered command', async () => {
        const calledCmds: string[] = [];
        mockInvoke((cmd) => {
            calledCmds.push(cmd);
            return { imported: 5, skipped: 1, errors: [] };
        });

        const spotRes = await importPlaylists('spotify');
        expect(spotRes.imported).toBe(5);
        expect(calledCmds).toContain('import_spotify_playlists');

        const qobRes = await importPlaylists('QOBUZ');
        expect(qobRes.imported).toBe(5);
        expect(calledCmds).toContain('import_qobuz_playlists');

        const tidalRes = await importPlaylists('tidal');
        expect(tidalRes.imported).toBe(5);
        expect(calledCmds).toContain('import_tidal_library');

        const deezerRes = await importPlaylists('deezer');
        expect(deezerRes.imported).toBe(5);
        expect(calledCmds).toContain('import_deezer_library');
    });

    it('TASK-38: getPlaylistTracks passes playlistId, offset, limit and normalizes LibraryPage', async () => {
        let passedArgs: Record<string, unknown> | null = null;
        mockInvoke((cmd, args) => {
            if (cmd === 'get_playlist_tracks') {
                passedArgs = args as Record<string, unknown>;
                return {
                    tracks: [
                        {
                            id: 101,
                            title: 'Track A',
                            artist_name: 'Artist A',
                            album_name: 'Album A',
                            position: 1,
                            track_number: 1,
                        },
                        {
                            id: 102,
                            title: 'Track B',
                            artist_name: null,
                            album_name: null,
                            position: 2,
                            track_number: 2,
                        },
                    ],
                    total: 2,
                    offset: 0,
                    limit: 50,
                    has_more: false,
                };
            }
            return null;
        });

        const tracks = await getPlaylistTracks(7, 0, 50);
        expect(passedArgs).toEqual({ playlistId: 7, offset: 0, limit: 50 });
        expect(tracks).toHaveLength(2);
        expect(tracks[0]).toEqual({
            id: 101,
            track_id: 101,
            position: 1,
            title: 'Track A',
            artist_name: 'Artist A',
            album_name: 'Album A',
        });
        expect(tracks[1]).toEqual({
            id: 102,
            track_id: 102,
            position: 2,
            title: 'Track B',
            artist_name: 'Unknown Artist',
            album_name: null,
        });
    });

    it('TASK-38: getPlaylistTracks handles direct array payload', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'get_playlist_tracks') {
                return [
                    {
                        id: 201,
                        track_id: 201,
                        position: 1,
                        title: 'Direct Track',
                        artist_name: 'Direct Artist',
                        album_name: 'Direct Album',
                    },
                ];
            }
            return null;
        });

        const tracks = await getPlaylistTracks(12);
        expect(tracks).toHaveLength(1);
        expect(tracks[0].title).toBe('Direct Track');
    });
});






describe('playlist_push_api_test (#422, #888)', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    function pushState(mode = 'off', sourceMode = 'off', status = 'idle', lastError: string | null = null) {
        return {
            playlist_id: 8,
            playlist_mode: mode,
            conflict_mode: 'editable',
            is_remote: true,
            read_only: false,
            sources: [
                {
                    account_id: 3,
                    service_name: 'spotify',
                    account_label: 'Cuenta principal',
                    push_mode: sourceMode,
                    status,
                    last_synced_at: status === 'synced' ? '2026-11-27 10:00:00' : null,
                    last_error: lastError,
                    linked: true,
                    orphaned: false,
                },
            ],
        };
    }

    it('una copia que ya no está en el servicio llega marcada, y sin `linked` se toma por fuente', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'get_playlist_push_state') {
                const raw = pushState('push', 'push', 'error', 'the provider no longer has it');
                raw.sources[0].orphaned = true;
                delete (raw.sources[0] as { linked?: boolean }).linked;
                return raw;
            }
            return null;
        });

        const state = await getPlaylistPushState(8);
        expect(state.sources[0]).toMatchObject({
            orphaned: true,
            linked: true,
            status: 'error',
            last_error: 'the provider no longer has it',
        });
    });

    it('una cuenta sin motivo de bloqueo llega como disponible', async () => {
        mockInvoke((cmd) => cmd === 'list_playlist_send_accounts'
            ? [{ account_id: 4, service_name: 'qobuz', account_label: 'Main', blocked_reason: null, status: 'raro' }]
            : null);

        expect(await listPlaylistSendAccounts(8)).toEqual([{
            account_id: 4,
            service_name: 'qobuz',
            account_label: 'Main',
            blocked_reason: null,
            status: 'idle',
            last_sent_at: null,
            last_error: null,
        }]);
    });
});

describe('playlist manipulation tools (clone, merge, split, sort)', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    it('clonePlaylist invokes clone_playlist with payload and invalidates playlist cache', async () => {
        const calls: Array<{ cmd: string; args: unknown }> = [];
        const invalidated: string[] = [];
        const stop = onLibraryPagesInvalidated((reason) => invalidated.push(reason));
        try {
            mockInvoke((cmd, args) => {
                calls.push({ cmd, args });
                return { playlistId: 42, name: 'Roadtrip (Copy)', trackCount: 12 };
            });

            const res = await clonePlaylist(7, 'Roadtrip (Copy)');
            expect(res).toEqual({ playlistId: 42, name: 'Roadtrip (Copy)', trackCount: 12 });
            expect(calls).toEqual([
                { cmd: 'clone_playlist', args: { playlistId: 7, newName: 'Roadtrip (Copy)' } },
            ]);
            expect(invalidated).toEqual(['playlist']);
            expect(playlistsApi.clonePlaylist).toBe(clonePlaylist);
        } finally {
            stop();
        }
    });

    it('mergePlaylists invokes merge_playlists for append and join and invalidates playlist cache', async () => {
        const calls: Array<{ cmd: string; args: unknown }> = [];
        const invalidated: string[] = [];
        const stop = onLibraryPagesInvalidated((reason) => invalidated.push(reason));
        try {
            mockInvoke((cmd, args) => {
                calls.push({ cmd, args });
                return {
                    playlistId: 99,
                    name: 'Combined',
                    trackCount: 15,
                    addedCount: 15,
                    duplicatesSkipped: 2,
                };
            });

            const res = await mergePlaylists({
                mode: 'join',
                sourcePlaylistIds: [1, 2],
                newName: 'Combined',
                deduplicate: true,
            });
            expect(res).toEqual({
                playlistId: 99,
                name: 'Combined',
                trackCount: 15,
                addedCount: 15,
                duplicatesSkipped: 2,
            });
            expect(calls).toEqual([
                {
                    cmd: 'merge_playlists',
                    args: {
                        mode: 'join',
                        sourcePlaylistIds: [1, 2],
                        targetPlaylistId: null,
                        newName: 'Combined',
                        deduplicate: true,
                    },
                },
            ]);
            expect(invalidated).toEqual(['playlist']);
            expect(playlistsApi.mergePlaylists).toBe(mergePlaylists);
        } finally {
            stop();
        }
    });

    it('splitPlaylist invokes split_playlist with mode and value and invalidates playlist cache', async () => {
        const calls: Array<{ cmd: string; args: unknown }> = [];
        const invalidated: string[] = [];
        const stop = onLibraryPagesInvalidated((reason) => invalidated.push(reason));
        try {
            mockInvoke((cmd, args) => {
                calls.push({ cmd, args });
                return {
                    parts: [
                        { playlistId: 101, name: 'Set (Part 1/2)', trackCount: 10 },
                        { playlistId: 102, name: 'Set (Part 2/2)', trackCount: 10 },
                    ],
                };
            });

            const res = await splitPlaylist({
                playlistId: 5,
                mode: 'by_part_count',
                value: 2,
                namePrefix: 'Set',
            });
            expect(res.parts).toEqual([
                { playlistId: 101, name: 'Set (Part 1/2)', trackCount: 10 },
                { playlistId: 102, name: 'Set (Part 2/2)', trackCount: 10 },
            ]);
            expect(calls).toEqual([
                {
                    cmd: 'split_playlist',
                    args: {
                        playlistId: 5,
                        mode: 'by_part_count',
                        value: 2,
                        namePrefix: 'Set',
                    },
                },
            ]);
            expect(invalidated).toEqual(['playlist']);
            expect(playlistsApi.splitPlaylist).toBe(splitPlaylist);
        } finally {
            stop();
        }
    });

    it('sortPlaylistTracks invokes sort_playlist_tracks and invalidates playlist cache', async () => {
        const calls: Array<{ cmd: string; args: unknown }> = [];
        const invalidated: string[] = [];
        const stop = onLibraryPagesInvalidated((reason) => invalidated.push(reason));
        try {
            mockInvoke((cmd, args) => {
                calls.push({ cmd, args });
                return {
                    playlistId: 7,
                    trackCount: 25,
                    previousOrder: [
                        { trackId: 11, newPosition: 0 },
                        { trackId: 22, newPosition: 1 },
                    ],
                };
            });

            const res = await sortPlaylistTracks(7, 'duration', 'desc');
            expect(res).toEqual({
                playlistId: 7,
                trackCount: 25,
                previousOrder: [
                    { trackId: 11, newPosition: 0 },
                    { trackId: 22, newPosition: 1 },
                ],
            });
            expect(calls).toEqual([
                {
                    cmd: 'sort_playlist_tracks',
                    args: { playlistId: 7, sortBy: 'duration', direction: 'desc' },
                },
            ]);
            expect(invalidated).toEqual(['playlist']);
            expect(playlistsApi.sortPlaylistTracks).toBe(sortPlaylistTracks);
        } finally {
            stop();
        }
    });

    it('resolves empty, whitespace-only, and missing playlist names to Untitled playlist', async () => {
        expect(displayPlaylistName('')).toBe(UNTITLED_PLAYLIST_NAME);
        expect(displayPlaylistName('   \t\n ')).toBe(UNTITLED_PLAYLIST_NAME);
        expect(displayPlaylistName(null)).toBe(UNTITLED_PLAYLIST_NAME);
        expect(displayPlaylistName(undefined)).toBe(UNTITLED_PLAYLIST_NAME);
        expect(displayPlaylistName('  Late Night  ')).toBe('Late Night');

        mockInvoke((cmd) => {
            if (cmd === 'get_playlists') {
                return [
                    { id: 1, name: '', track_count: 2 },
                    { id: 2, name: '   ', track_count: 1, source_service: 'tidal' },
                ];
            }
            if (cmd === 'get_playlist') {
                return { id: 1, name: '   ', track_count: 2 };
            }
            if (cmd === 'get_pending_playlist_duplicates') {
                return [
                    {
                        review_id: 10,
                        playlist_id: 1,
                        playlist_name: '',
                        other_playlist_name: '   ',
                        shared_tracks: 2,
                        union_tracks: 2,
                    },
                ];
            }
            if (cmd === 'list_playlist_conflict_reviews') {
                return [
                    {
                        id: 20,
                        playlist_id: 1,
                        playlist_name: '   ',
                        service_name: 'tidal',
                        conflict_kind: 'membership',
                        local_value: '[]',
                        provider_value: '[]',
                        status: 'needs_review',
                        created_at: '2026-01-01',
                        updated_at: '2026-01-01',
                        resolved_at: null,
                    },
                ];
            }
            return [];
        });

        const playlists = await getPlaylists();
        expect(playlists.map((p) => p.name)).toEqual([
            UNTITLED_PLAYLIST_NAME,
            UNTITLED_PLAYLIST_NAME,
        ]);

        const single = await getPlaylist(1);
        expect(single.name).toBe(UNTITLED_PLAYLIST_NAME);

        const catalog = aggregatePlaylists([{ id: 3, name: '  ', description: null, track_count: 0 }], {});
        expect(catalog.local[0].name).toBe(UNTITLED_PLAYLIST_NAME);

        const dupes = await getPendingPlaylistDuplicates();
        expect(dupes[0].playlist_name).toBe(UNTITLED_PLAYLIST_NAME);
        expect(dupes[0].other_playlist_name).toBe(UNTITLED_PLAYLIST_NAME);

        const reviews = await listPlaylistConflictReviews();
        expect(reviews[0].playlist_name).toBe(UNTITLED_PLAYLIST_NAME);
    });
});
