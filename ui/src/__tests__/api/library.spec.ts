/**
 * library.spec.ts
 * API wrapper tests for library.ts
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { invoke } from '@tauri-apps/api/core';
import {
    getLibrary,
    getFavoriteTracks,
    getPlaylists,
    addToPlaylist,
    createPlaylist,
    searchTracks,
    enqueueTracks,
    reconcileQueue,
    getLibraryStats,
    getFavoritesTracks,
    syncFavorites,
    normalizeQualityPreference,
    syncLocalLibrary,
    getTrackMetadata,
    queryLibrary,
    queryLibraryAlbums,
    queryLibraryArtists,
    queryLibraryArtistTracks,
    restoreTrackFromQuarantine,
    getArtist,
    previewLibraryMetadataEdit,
    runLibraryMetadataEdit,
    resetLibraryDatabase
} from '@/api/library';
import { onLibraryPagesInvalidated } from '@/composables/libraryCacheInvalidation';
import { resetMocks, mockInvoke } from '../setup';

describe('libraryApi', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    describe('getLibrary', () => {
        it('calls get_library command', async () => {
            const mockPage = { tracks: [], total: 0, offset: 0, limit: 50, has_more: false };
            mockInvoke((cmd) => {
                if (cmd === 'get_library') return mockPage;
                return null;
            });

            const result = await getLibrary();

            expect(invoke).toHaveBeenCalled();
            expect(result.tracks).toEqual([]);
        });

        it('returns tracks with all fields', async () => {
            const mockTracks = [{
                id: 1,
                title: 'Test',
                artist_name: 'Artist',
                album_name: 'Album',
                duration_ms: 180000,
                isrc: 'TEST123',
                services: 'Spotify',
                quality: '320kbps',
                download_status: 'downloaded',
                metadata_score: 80,
                lyrics_type: 'synced',
                cover_art_url: 'https://example.com/art.jpg'
            }];

            const mockPage = { tracks: mockTracks, total: 1, offset: 0, limit: 50, has_more: false };
            mockInvoke((cmd) => {
                if (cmd === 'get_library') return mockPage;
                return null;
            });

            const result = await getLibrary();

            expect(result.tracks).toHaveLength(1);
            const track = result.tracks[0];
            expect(track.metadata_score).toBe(80);
            expect(track.lyrics_type).toBe('synced');
        });
    });

    describe('getPlaylists', () => {
        it('calls get_playlists command', async () => {
            mockInvoke((cmd) => {
                if (cmd === 'get_playlists') return [];
                return null;
            });

            const result = await getPlaylists();

            expect(invoke).toHaveBeenCalled();
            expect(result).toEqual([]);
        });

        it('returns playlists with track count', async () => {
            const mockPlaylists = [{
                id: 1,
                name: 'My Playlist',
                description: 'Test playlist',
                owner_name: 'User',
                track_count: 10,
                image_url: null,
                service_name: 'Spotify'
            }];

            mockInvoke((cmd) => {
                if (cmd === 'get_playlists') return mockPlaylists;
                return null;
            });

            const result = await getPlaylists();

            expect(result[0].track_count).toBe(10);
        });
    });

    describe('addToPlaylist', () => {
        it('calls add_to_playlist with correct args', async () => {
            mockInvoke((cmd, args) => {
                if (cmd === 'add_to_playlist') {
                    return 'Added 2 tracks to playlist';
                }
                return null;
            });

            const result = await addToPlaylist(1, [10, 20]);

            expect(invoke).toHaveBeenCalledWith('add_to_playlist', {
                playlistId: 1,
                trackIds: [10, 20]
            });
            expect(result).toContain('Added');
        });
    });

    describe('createPlaylist', () => {
        it('calls create_playlist and returns new id', async () => {
            mockInvoke((cmd, args) => {
                if (cmd === 'create_playlist') return 42;
                return null;
            });

            const result = await createPlaylist(1, 'New Playlist', 'Description');

            expect(invoke).toHaveBeenCalledWith('create_playlist', {
                accountId: 1,
                name: 'New Playlist',
                description: 'Description'
            });
            expect(result).toBe(42);
        });

        it('works without description', async () => {
            mockInvoke((cmd) => {
                if (cmd === 'create_playlist') return 1;
                return null;
            });

            const result = await createPlaylist(1, 'No Desc');

            expect(result).toBe(1);
        });
    });

    describe('searchTracks', () => {
        it('calls search_tracks with query', async () => {
            mockInvoke((cmd, args) => {
                if (cmd === 'search_tracks') return [];
                return null;
            });

            const result = await searchTracks('test query');

            expect(invoke).toHaveBeenCalledWith('search_tracks', { query: 'test query' });
        });
    });

    describe('enqueueTracks', () => {
        it('library_handles_missing_fields_test: does not throw when excluded_preflight or skip_reasons are missing and defaults safely', async () => {
            // Simulate minimal backend response without excluded_preflight, skip_reasons, tracks
            mockInvoke((cmd) => {
                if (cmd === 'enqueue_tracks') {
                    return {
                        selected: 100,
                        eligible: 100,
                        enqueued: 100
                    };
                }
                return null;
            });

            const res = await enqueueTracks([1, 2, 3]);

            expect(res).toBeDefined();
            expect(res.selected).toBe(100);
            expect(res.eligible).toBe(100);
            expect(res.enqueued).toBe(100);
            expect(res.excluded_preflight).toBe(0);
            expect(res.skip_reasons).toEqual([]);
            expect(res.tracks).toEqual([]);
            expect(res.skipped).toBe(0);
            expect(res.deduplicated).toBe(0);
        });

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

        it('library_handles_missing_fields_test: returns safe defaults when the command resolves null', async () => {
            mockInvoke(() => null);

            const res = await enqueueTracks([7, 8]);

            expect(res.selected).toBe(2); // falls back to trackIds.length
            expect(res.eligible).toBe(2);
            expect(res.enqueued).toBe(0);
            expect(res.excluded_preflight).toBe(0);
            expect(res.skip_reasons).toEqual([]);
            expect(res.tracks).toEqual([]);
        });

        it('enqueue_shows_counts_test: correctly normalizes and reports selected, eligible, excluded, enqueued, and skip_reasons', async () => {
            mockInvoke((cmd) => {
                if (cmd === 'enqueue_tracks') {
                    return {
                        selected: 100,
                        eligible: 95,
                        enqueued: 95,
                        skipped: 5,
                        deduplicated: 0,
                        excluded_preflight: [
                            { track_id: 101, title: 'Excluded Song 1', artist: 'Artist', status: 'no_download_provider', skip_reason: 'No download provider configured' },
                            { track_id: 102, title: 'Excluded Song 2', artist: 'Artist', status: 'already_downloaded', skip_reason: 'Track is already downloaded in local library' }
                        ],
                        skip_reasons: [
                            'No download provider configured',
                            'Track is already downloaded in local library'
                        ],
                        tracks: [
                            { track_id: 1, is_eligible: true },
                            { track_id: 2, is_eligible: true }
                        ]
                    };
                }
                return null;
            });

            const res = await enqueueTracks([1, 2]);

            expect(res.selected).toBe(100);
            expect(res.eligible).toBe(95);
            expect(res.enqueued).toBe(95);
            expect(res.excluded_preflight).toBe(2);
            expect(res.skip_reasons).toEqual([
                'No download provider configured',
                'Track is already downloaded in local library'
            ]);
            expect(res.tracks).toHaveLength(2);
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

    describe('library_handles_missing_fields_test: paginated pages and stats', () => {
        it('returns a complete LibraryPage when the backend omits fields or resolves null', async () => {
            mockInvoke((cmd) => {
                if (cmd === 'get_library') return { tracks: [{ id: 1, title: 'T' }] };
                if (cmd === 'get_favorite_tracks') return null;
                return null;
            });

            const page = await getLibrary(20, 50);
            expect(page.tracks).toHaveLength(1);
            expect(page.total).toBe(0);
            expect(page.offset).toBe(20); // falls back to the requested offset
            expect(page.limit).toBe(50);
            expect(page.has_more).toBe(false);

            const emptyPage = await getFavoriteTracks(0, 50);
            expect(emptyPage.tracks).toEqual([]);
            expect(emptyPage.total).toBe(0);
            expect(emptyPage.has_more).toBe(false);
        });

        it('defaults every rendered counter of getLibraryStats to 0 when missing', async () => {
            mockInvoke((cmd) => (cmd === 'get_library_stats' ? { total_tracks: 5 } : null));

            const stats = await getLibraryStats();

            expect(stats.total_tracks).toBe(5);
            expect(stats.total_artists).toBe(0);
            expect(stats.total_albums).toBe(0);
            expect(stats.total_downloads).toBe(0);
            expect(stats.queued_downloads).toBe(0);
            expect(stats.active_downloads).toBe(0);
            expect(stats.library_entries).toBe(0);
            expect(stats.playlists).toBe(0);
            expect(stats.services_with_data).toBe(0);
        });

        it('coerces non-array list responses to empty arrays', async () => {
            mockInvoke(() => null);

            expect(await getPlaylists()).toEqual([]);
            expect(await getFavoritesTracks()).toEqual([]);
        });

        it('normalizes sync_favorites result counters', async () => {
            mockInvoke((cmd) => (cmd === 'sync_favorites' ? { service: 'tidal', itemType: 'track', totalFound: 10, imported: 4, cached: 6 } : null));

            const res = await syncFavorites('tidal', 'tracks');

            expect(res.service).toBe('tidal');
            expect(res.item_type).toBe('track');
            expect(res.total_found).toBe(10);
            expect(res.imported).toBe(4);
            expect(res.cached).toBe(6);
            expect(res.message).toBe('');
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

        it('library_handles_missing_fields_test: resolves to a full zeroed report on null', async () => {
            mockInvoke(() => null);

            const report = await reconcileQueue();

            expect(report.selected).toBe(0);
            expect(report.eligible).toBe(0);
            expect(report.excluded_preflight).toBe(0);
            expect(report.exclusions).toEqual([]);
            expect(report.breakdown_by_reason).toEqual({});
        });
    });

    describe('syncLocalLibrary (F-01 / F-02)', () => {
        it('synchronizes a local music directory and normalizes the report', async () => {
            mockInvoke((cmd) => {
                if (cmd === 'sync_local_library_cmd') {
                    return {
                        success: true,
                        directory: '/home/music',
                        total_scanned: 42,
                        imported: 5,
                        duplicates_matched: 5,
                        duplicates_skipped: 10,
                        errors: [],
                    };
                }
                if (cmd === 'reconcile_library_physical_state') {
                    return {
                        executedActions: [],
                        plannedActions: [],
                        beforeStats: { physicalAudioFiles: 42, totalDownloadRecords: 10 },
                        afterStats: { physicalAudioFiles: 42, totalDownloadRecords: 15 },
                        missingFiles: [],
                        orphanFiles: [],
                        ambiguousOrphans: [],
                        relinkedOrphans: 5,
                        cleanedStagingResiduals: 0,
                        failures: []
                    };
                }
                if (cmd === 'auto_resolve_duplicates') {
                    return { total_clusters_scanned: 1, tracks_merged: 0 };
                }
                return null;
            });

            const res = await syncLocalLibrary('/home/music', { autoResolveDuplicates: true });

            expect(res.success).toBe(true);
            expect(res.directory).toBe('/home/music');
            expect(res.total_scanned).toBe(42);
            expect(res.imported).toBe(5);
            expect(res.duplicates_matched).toBe(5);
            expect(res.duplicates_skipped).toBe(10);
            expect(res.errors).toEqual([]);
        });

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

    describe('getTrackMetadata', () => {
        it('maps the camelCase wire format of TrackMetadata', async () => {
            mockInvoke((cmd) => {
                if (cmd === 'get_track_metadata') {
                    return {
                        trackId: 5266,
                        title: '#icanteven',
                        artistName: 'Unknown Artist',
                        artistId: 12,
                        albumName: 'Some Album',
                        albumId: 34,
                        durationMs: 229773,
                        trackNumber: 1,
                        discNumber: 1,
                        isrc: 'USUM71700001',
                        explicit: false,
                        genre: 'Pop',
                        bpm: 120,
                        musicalKey: 'C#',
                        releaseYear: 2017,
                        musicbrainzId: 'mbid',
                        coverArtUrl: 'https://example.test/cover.jpg',
                        filePath: '/music/track.flac',
                        sources: [{ service: 'qobuz', available: true }],
                    };
                }
                return null;
            });

            const meta = await getTrackMetadata(5266);

            expect(meta.track_id).toBe(5266);
            expect(meta.artist_name).toBe('Unknown Artist');
            expect(meta.album_name).toBe('Some Album');
            expect(meta.duration_ms).toBe(229773);
            expect(meta.cover_art_url).toBe('https://example.test/cover.jpg');
            expect(meta.file_path).toBe('/music/track.flac');
            expect(meta.musical_key).toBe('C#');
            expect(meta.release_year).toBe(2017);
            expect(meta.explicit).toBe(false);
            expect(meta.sources).toHaveLength(1);
        });

        it('still accepts snake_case payloads', async () => {
            mockInvoke(() => ({ track_id: 7, title: 'T', file_path: '/x.flac' }));

            const meta = await getTrackMetadata(7);

            expect(meta.track_id).toBe(7);
            expect(meta.title).toBe('T');
            expect(meta.file_path).toBe('/x.flac');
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
                    return { tracks: [], total: 27918, offset: 0, limit: 100, hasMore: true, counts: null };
                }
                return null;
            });
            const result = await queryLibrary(query);
            expect(result.has_more).toBe(true);
            expect(result.total).toBe(27918);
        });

        it('normaliza el contador de cuarentena de la cabecera', async () => {
            mockInvoke((cmd) => {
                if (cmd === 'query_library') {
                    return {
                        tracks: [],
                        total: 2,
                        offset: 0,
                        limit: 100,
                        has_more: false,
                        counts: {
                            total: 2,
                            favorites: 0,
                            downloaded: 0,
                            inPlaylists: 0,
                            albums: 0,
                            artists: 0,
                            duplicates: 0,
                            quarantine: 5,
                            byService: [],
                            byAccount: [],
                        },
                    };
                }
                return null;
            });

            const result = await queryLibrary(query);

            expect(result.counts?.quarantine).toBe(5);
            expect(invoke).toHaveBeenCalledWith('query_library', { query });
        });

        it('restaura por pista con confirmación explícita y normaliza el resumen', async () => {
            mockInvoke((cmd, args) => {
                if (cmd === 'restore_track_from_quarantine') {
                    expect(args).toEqual({ trackId: 42, confirm: true });
                    return {
                        trackId: 42,
                        membershipsRestored: 2,
                        playlistSourcesRestored: 1,
                    };
                }
                return null;
            });

            const result = await restoreTrackFromQuarantine({ trackId: 42, confirm: true });

            expect(result).toEqual({
                trackId: 42,
                membershipsRestored: 2,
                playlistSourcesRestored: 1,
            });
        });
    });

    describe('queryLibraryAlbums', () => {
        const query = {
            text: null,
            serviceIds: [],
            accountIds: [],
            coverage: [],
            sort: 'dateAdded' as const,
            direction: 'desc' as const,
            offset: 0,
            limit: 100,
        };

        it('calls query_library_albums and normalizes the album page', async () => {
            mockInvoke((cmd) => {
                if (cmd === 'query_library_albums') {
                    return {
                        albums: [{
                            albumId: 7,
                            title: 'Nightfall',
                            artistName: 'Alpha Band',
                            releaseYear: 1999,
                            trackCount: 3,
                            downloadedCount: 1,
                            queuedCount: 1,
                            downloadingCount: 0,
                            failedCount: 0,
                            notDownloadedCount: 1,
                            coverage: 1 / 3,
                            accounts: [{ accountId: 1, displayName: 'A1', serviceName: 'spotify' }],
                            services: [{ serviceId: 2, serviceName: 'qobuz' }],
                            dateAdded: '2026-03-01T10:00:00Z',
                            coverArtUrl: null,
                        }],
                        total: 1,
                        offset: 0,
                        limit: 100,
                        hasMore: false,
                    };
                }
                return null;
            });

            const result = await queryLibraryAlbums(query);

            expect(invoke).toHaveBeenCalledWith('query_library_albums', { query });
            expect(result.total).toBe(1);
            expect(result.hasMore).toBe(false);
            const album = result.albums[0];
            expect(album.albumId).toBe(7);
            expect(album.artistName).toBe('Alpha Band');
            expect(album.trackCount).toBe(3);
            expect(album.queuedCount).toBe(1);
            expect(album.downloadingCount).toBe(0);
            expect(album.failedCount).toBe(0);
            expect(album.notDownloadedCount).toBe(1);
            expect(album.accounts[0].displayName).toBe('A1');
            expect(album.services[0].serviceName).toBe('qobuz');
        });

        it('keeps coverage null when the server reports no total', async () => {
            mockInvoke((cmd) => {
                if (cmd === 'query_library_albums') {
                    return {
                        albums: [{ albumId: 1, title: 'Empty', trackCount: 0, downloadedCount: 0, coverage: null }],
                        total: 1,
                        offset: 0,
                        limit: 100,
                        hasMore: false,
                    };
                }
                return null;
            });

            const result = await queryLibraryAlbums(query);

            expect(result.albums[0].coverage).toBeNull();
            expect(result.albums[0].trackCount).toBe(0);
        });
    });

    describe('queryLibraryArtists', () => {
        const query = {
            text: null,
            serviceIds: [],
            accountIds: [],
            sort: 'name' as const,
            direction: 'asc' as const,
            offset: 0,
            limit: 100,
        };

        it('calls query_library_artists and normalizes the artist page', async () => {
            mockInvoke((cmd) => {
                if (cmd === 'query_library_artists') {
                    return {
                        artists: [{
                            artistId: 3,
                            name: 'Alpha Band',
                            imageUrl: null,
                            trackCount: 8,
                            albumCount: 3,
                            collaborationCount: 1,
                            accounts: [{ accountId: 1, displayName: 'A1', serviceName: 'spotify' }],
                            services: [{ serviceId: 2, serviceName: 'qobuz' }],
                            dateAdded: '2026-05-01T10:00:00Z',
                        }],
                        total: 1,
                        offset: 0,
                        limit: 100,
                        hasMore: false,
                    };
                }
                return null;
            });

            const result = await queryLibraryArtists(query);

            expect(invoke).toHaveBeenCalledWith('query_library_artists', { query });
            expect(result.total).toBe(1);
            expect(result.hasMore).toBe(false);
            const artist = result.artists[0];
            expect(artist.artistId).toBe(3);
            expect(artist.trackCount).toBe(8);
            expect(artist.albumCount).toBe(3);
            expect(artist.collaborationCount).toBe(1);
            expect(artist.accounts[0].displayName).toBe('A1');
            expect(artist.services[0].serviceName).toBe('qobuz');
        });
    });

    describe('queryLibraryArtistTracks', () => {
        const query = { artistId: 1, offset: 0, limit: 100 };

        it('calls query_library_artist_tracks and normalizes collaborators and sources', async () => {
            mockInvoke((cmd) => {
                if (cmd === 'query_library_artist_tracks') {
                    return {
                        tracks: [{
                            id: 11,
                            title: 'Joint',
                            album: 'Guest Album',
                            albumId: 4,
                            durationMs: 240000,
                            collaborators: ['Guest Vocalist'],
                            sources: [
                                { serviceId: 2, serviceName: 'qobuz' },
                                { serviceId: 1, serviceName: 'spotify' },
                            ],
                        }],
                        total: 8,
                        offset: 0,
                        limit: 100,
                        hasMore: true,
                    };
                }
                return null;
            });

            const result = await queryLibraryArtistTracks(query);

            expect(invoke).toHaveBeenCalledWith('query_library_artist_tracks', { query });
            expect(result.total).toBe(8);
            expect(result.hasMore).toBe(true);
            const track = result.tracks[0];
            expect(track.title).toBe('Joint');
            expect(track.collaborators).toEqual(['Guest Vocalist']);
            expect(track.sources.map((s) => s.serviceName)).toEqual(['qobuz', 'spotify']);
        });

        it('never invents collaborators when the server omits them', async () => {
            mockInvoke((cmd) => {
                if (cmd === 'query_library_artist_tracks') {
                    return {
                        tracks: [{ id: 1, title: 'Solo', durationMs: 1000 }],
                        total: 1,
                        offset: 0,
                        limit: 100,
                        hasMore: false,
                    };
                }
                return null;
            });

            const result = await queryLibraryArtistTracks(query);

            expect(result.tracks[0].collaborators).toEqual([]);
            expect(result.tracks[0].sources).toEqual([]);
        });
    });

    describe('getArtist', () => {
        // #336: `top_tracks` pasa por el MISMO normalizador que
        // `query_library_artist_tracks`; el backend serializa camelCase en
        // este release, así que un alias snake_case ya no se interpreta.
        it('normalizes top_tracks with the shared track normalizer', async () => {
            mockInvoke((cmd) => {
                if (cmd === 'get_artist') {
                    return {
                        id: 42,
                        name: 'The Beatles',
                        bio: null,
                        image_url: null,
                        album_count: 1,
                        albums: [],
                        top_tracks: [{
                            id: 101,
                            title: 'Come Together',
                            album: 'Abbey Road',
                            albumId: 10,
                            durationMs: 259000,
                            collaborators: ['Guest'],
                            sources: [{ serviceId: 1, serviceName: 'spotify' }],
                        }],
                        tracks_total: 7,
                    };
                }
                return null;
            });

            const detail = await getArtist(42);

            expect(detail.tracks_total).toBe(7);
            expect(detail.top_tracks).toEqual([{
                id: 101,
                title: 'Come Together',
                album: 'Abbey Road',
                albumId: 10,
                durationMs: 259000,
                collaborators: ['Guest'],
                sources: [{ serviceId: 1, serviceName: 'spotify' }],
            }]);
        });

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

    describe('edición de metadatos por lotes (L06, #465)', () => {
        it('previsualiza edit_metadata con solo los campos elegidos', async () => {
            mockInvoke((cmd) => {
                if (cmd === 'preview_library_action') {
                    return {
                        action: 'edit_metadata',
                        label: 'Edit metadata',
                        selectionMode: 'ids',
                        total: 2,
                        eligible: 1,
                        omitted: 1,
                        omissions: [
                            { reason: 'no_field_to_edit', message: 'No field to edit', count: 1 },
                        ],
                    };
                }
                return null;
            });

            const preview = await previewLibraryMetadataEdit(
                { mode: 'ids', ids: [1, 2] },
                { title: 'New title', year: 1999 }
            );

            expect(preview.eligible).toBe(1);
            expect(preview.omissions[0].reason).toBe('no_field_to_edit');
            expect(invoke).toHaveBeenCalledWith('preview_library_action', {
                selection: { mode: 'ids', ids: [1, 2] },
                action: {
                    action: 'edit_metadata',
                    fields: { title: 'New title', year: 1999 },
                },
            });
        });

        it('ejecuta por bloques y devuelve el resumen de L05 con los recuentos esperados', async () => {
            mockInvoke((cmd) => {
                if (cmd === 'run_library_action') {
                    return {
                        action: 'edit_metadata',
                        label: 'Edit metadata',
                        selectionMode: 'ids',
                        total: 2,
                        processed: 2,
                        eligible: 2,
                        succeeded: 1,
                        failed: 1,
                        skipped: 0,
                        omissions: [],
                        blocks: 1,
                        blocksFailed: 1,
                        errors: [{ block: 1, message: 'boom', tracks: 1 }],
                        recalculated: false,
                    };
                }
                return null;
            });

            const summary = await runLibraryMetadataEdit(
                { mode: 'ids', ids: [1, 2] },
                { explicit: true },
                2,
                2
            );

            expect(summary.blocks).toBe(1);
            expect(summary.blocksFailed).toBe(1);
            expect(invoke).toHaveBeenCalledWith('run_library_action', {
                selection: { mode: 'ids', ids: [1, 2] },
                action: { action: 'edit_metadata', fields: { explicit: true } },
                expectedTotal: 2,
                expectedEligible: 2,
            });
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
