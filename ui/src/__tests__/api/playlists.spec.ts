/**
 * playlists.spec.ts
 * Regression tests: playlist lists and sync counters default safely.
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import {
    getPlaylists,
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
    retryPlaylistPush,
    refreshPlaylist,
    getPlaylistDuplicates,
    resolvePlaylistDuplicate,
} from '@/api/playlists';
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

    it('createPlaylist invokes create_playlist and retrieves resulting playlist', async () => {
        let createdArgs: Record<string, unknown> | null = null;
        mockInvoke((cmd, args) => {
            if (cmd === 'create_playlist') {
                createdArgs = args as Record<string, unknown>;
                return 42;
            }
            if (cmd === 'get_playlist') {
                return {
                    id: (args as { id: number }).id,
                    name: 'My New Playlist',
                    description: 'Test Desc',
                    track_count: 0,
                    owner_name: null,
                    image_url: null,
                    service_name: 'local',
                };
            }
            return null;
        });

        const playlist = await createPlaylist({ name: 'My New Playlist', description: 'Test Desc' });
        expect(createdArgs).toEqual({ accountId: 1, name: 'My New Playlist', description: 'Test Desc' });
        expect(playlist.id).toBe(42);
        expect(playlist.name).toBe('My New Playlist');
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

describe('playlist_conflict_api_test', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    it('getPlaylistConflictState normalizes the mode and pending reviews', async () => {
        let capturedArgs: any = null;
        mockInvoke((cmd, args) => {
            capturedArgs = args;
            if (cmd === 'get_playlist_conflict_state') {
                return {
                    playlist_id: 7,
                    conflict_mode: 'editable',
                    service_name: 'spotify',
                    is_remote: true,
                    requires_mode_choice: false,
                    pending_reviews: [
                        {
                            id: 3,
                            playlist_id: 7,
                            playlist_name: 'Road trip',
                            service_name: 'spotify',
                            conflict_kind: 'membership',
                            local_value: '[1,2]',
                            provider_value: '[1,3]',
                            status: 'needs_review',
                            created_at: '2026-11-27 10:00:00',
                            updated_at: '2026-11-27 10:00:00',
                            resolved_at: null,
                            local_track_ids: [1, 2],
                            provider_track_ids: [1, 3],
                        },
                    ],
                };
            }
            return null;
        });

        const state = await getPlaylistConflictState(7);
        expect(capturedArgs).toEqual({ playlistId: 7 });
        expect(state.conflict_mode).toBe('editable');
        expect(state.is_remote).toBe(true);
        expect(state.requires_mode_choice).toBe(false);
        expect(state.pending_reviews).toHaveLength(1);
        expect(state.pending_reviews[0].conflict_kind).toBe('membership');
        expect(state.pending_reviews[0].provider_track_ids).toEqual([1, 3]);
    });

    it('listPlaylistConflictReviews sends explicit filters and normalizes rows', async () => {
        let capturedArgs: any = null;
        mockInvoke((cmd, args) => {
            capturedArgs = args;
            if (cmd === 'list_playlist_conflict_reviews') {
                return [
                    {
                        id: 11,
                        playlist_id: 4,
                        playlist_name: 'Mix',
                        service_name: null,
                        conflict_kind: 'name',
                        local_value: 'Mío',
                        provider_value: 'Suyo',
                        status: 'needs_review',
                        created_at: 'now',
                        updated_at: 'now',
                        resolved_at: null,
                        local_track_ids: null,
                        provider_track_ids: null,
                    },
                ];
            }
            return null;
        });

        const reviews = await listPlaylistConflictReviews();
        expect(capturedArgs).toEqual({ playlistId: null, status: null });
        expect(reviews).toHaveLength(1);
        expect(reviews[0].local_value).toBe('Mío');
        expect(reviews[0].service_name).toBeNull();

        await listPlaylistConflictReviews({ playlistId: 4, status: 'needs_review' });
        expect(capturedArgs).toEqual({ playlistId: 4, status: 'needs_review' });
    });
});

describe('playlist_duplicates_ipc_contract_test (#75)', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    it('getPlaylistDuplicates normaliza el par y su diff', async () => {
        let captured: { cmd: string; args: any } | null = null;
        mockInvoke((cmd, args) => {
            captured = { cmd, args };
            return [
                {
                    review_id: 3,
                    playlist_id: 4,
                    other_playlist_id: 9,
                    other_playlist_name: 'Mix',
                    status: 'possible_duplicate',
                    shared_tracks: 9,
                    union_tracks: 10,
                    similarity_permille: 900,
                    only_in_playlist: [{ track_id: 1, title: 'A' }],
                    detected_at: 'now',
                },
            ];
        });

        const pairs = await getPlaylistDuplicates(4);
        expect(captured).toEqual({ cmd: 'get_playlist_duplicates', args: { playlistId: 4 } });
        expect(pairs).toHaveLength(1);
        expect(pairs[0].status).toBe('possible_duplicate');
        expect(pairs[0].similarity_permille).toBe(900);
        expect(pairs[0].only_in_playlist).toEqual([{ track_id: 1, title: 'A', artist_name: null }]);
        expect(pairs[0].only_in_other).toEqual([]);
        expect(pairs[0].other_service_name).toBeNull();
        expect(pairs[0].decided_at).toBeNull();
    });
});




describe('playlist_push_api_test (#422)', () => {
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
                    attempts: status === 'error' ? 2 : 0,
                    next_attempt_at: status === 'pending' ? '2026-11-27 10:01:00' : null,
                    orphaned: false,
                    can_retry: status === 'error',
                },
            ],
        };
    }

    it('un error huérfano no ofrece reintento aunque el backend diga lo contrario', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'get_playlist_push_state') {
                const raw = pushState('push', 'push', 'error', 'huérfana: el proveedor ya no la tiene');
                raw.sources[0].orphaned = true;
                raw.sources[0].can_retry = true;
                return raw;
            }
            return null;
        });

        const state = await getPlaylistPushState(8);
        expect(state.sources[0].orphaned).toBe(true);
        expect(state.sources[0].can_retry).toBe(false);
    });
});
