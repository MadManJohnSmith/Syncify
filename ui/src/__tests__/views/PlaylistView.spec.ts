/**
 * PlaylistView.spec.ts
 * Tests for PlaylistView.vue download actions and IPC payloads
 *
 * S201: the «Descargar playlist» action opens a two-mode dialog:
 *  - Modo A «Solo las que ya tengo»: save-dialog + export_playlist_m3u (stat real, sin red)
 *  - Modo B «Descargar las pistas faltantes»: enqueue_downloads solo con ids sin descarga vigente
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { mount, flushPromises } from '@vue/test-utils';
import PlaylistView from '@/views/PlaylistView.vue';
import { mockInvoke, resetMocks } from '../setup';
import { useDialog, useToast } from '@/composables/useToast';
import { DENSITY_ROW_HEIGHTS } from '@/design/system';

const ROW = DENSITY_ROW_HEIGHTS.playlistTrack.cozy;

describe('PlaylistView', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
        document.body.innerHTML = '';
    });

    const mockPlaylists = [
        { id: 1, name: 'Chill Vibes', track_count: 2, is_favorite: false, account_id: 1 }
    ];

    function makePage(tracks: any[]) {
        return { tracks, total: tracks.length, offset: 0, limit: 500, has_more: false };
    }

    const mockPlaylistTracks = makePage([
        { id: 301, position: 1, title: 'Chill Track 1', artist_name: 'Artist 1', album_name: 'Album 1', duration_ms: 180000 },
        { id: 302, position: 2, title: 'Chill Track 2', artist_name: 'Artist 2', album_name: 'Album 2', duration_ms: 200000 }
    ]);

    /** The two-mode modal lives inside <Teleport to="body"> — query the DOM. */
    function bodyButtons(): HTMLButtonElement[] {
        return Array.from(document.body.querySelectorAll('button'));
    }

    async function openPlaylistAndDownloadDialog(wrapper: any) {
        await flushPromises();
        const playlistItem = wrapper.findAll('.group').find((el: any) => el.text().includes('Chill Vibes'));
        expect(playlistItem).toBeDefined();
        await playlistItem!.trigger('click');
        await flushPromises();
        // Header action opens the two-mode dialog
        const openBtn = wrapper.findAll('button').find((b: any) => b.text().includes('Download Playlist'));
        expect(openBtn).toBeDefined();
        await openBtn!.trigger('click');
        await flushPromises();
    }

    it('P-04: the header and rows show real duration, size, sync, linked services and added date', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'get_playlists') {
                return [{
                    ...mockPlaylists[0],
                    total_duration_ms: 3_900_000,
                    downloaded_size_bytes: 30 * 1024 * 1024,
                    last_synced: '2026-12-20 09:00:00',
                    linked_services: 'tidal,qobuz',
                }];
            }
            if (cmd === 'get_local_playlist_tracks') {
                return makePage([
                    { id: 301, position: 1, title: 'T1', duration_ms: 1000, playlist_added_at: '2026-12-01 10:00:00' },
                    { id: 302, position: 2, title: 'T2', duration_ms: 2000 },
                ]);
            }
            return null;
        });
        const wrapper = mount(PlaylistView);
        await flushPromises();
        const item = wrapper.findAll('.group').find((el: any) => el.text().includes('Chill Vibes'));
        await item!.trigger('click');
        await flushPromises();

        expect(wrapper.find('[data-testid="playlist-duration"]').text()).toBe('1 h 05 min');
        expect(wrapper.find('[data-testid="playlist-size"]').text()).toBe('30 MB downloaded');
        expect(wrapper.find('[data-testid="playlist-last-synced"]').exists()).toBe(true);
        const logos = wrapper.findAll('[data-testid="playlist-linked-services"] [data-service-logo]');
        expect(logos.map(l => l.attributes('data-service-logo'))).toEqual(['tidal', 'qobuz']);
        expect(wrapper.text().includes(new Date(Date.UTC(2026, 11, 1, 10)).toLocaleDateString())).toBe(true);
    });

    it('Modo B queues only non-downloaded tracks through enqueue_downloads with Library defaults', async () => {
        const invokeCalls: { cmd: string; args: any }[] = [];
        mockInvoke((cmd, args) => {
            invokeCalls.push({ cmd, args });
            if (cmd === 'get_playlists') return mockPlaylists;
            if (cmd === 'get_local_playlist_tracks') {
                return makePage([
                    { id: 301, title: 'T1', duration_ms: 1000, download_status: 'downloaded', file_path: '/a.flac' },
                    { id: 302, title: 'T2', duration_ms: 2000, download_status: 'not_downloaded' },
                    { id: 303, title: 'T3', duration_ms: 3000, download_status: 'queued' }
                ]);
            }
            if (cmd === 'get_playlist_missing_download_track_ids') {
                return [302, 303];
            }
            if (cmd === 'enqueue_downloads') {
                return { jobId: 1, selected: 2, enqueued: 2, deduplicated: 0, skipped: 0 };
            }
            return null;
        });

        const wrapper = mount(PlaylistView);
        await openPlaylistAndDownloadDialog(wrapper);

        // Two modes are offered, explained in Spanish
        const modalText = document.body.textContent ?? '';
        expect(modalText).toContain('Only the ones I already have');
        expect(modalText).toContain('Exports an .m3u file');
        expect(modalText).toContain('Download missing tracks');

        const modeB = bodyButtons().find(b => b.textContent?.includes('missing tracks'));
        expect(modeB).toBeDefined();
        modeB!.click();
        await flushPromises();

        expect(invokeCalls.filter(c => c.cmd === 'get_playlist_missing_download_track_ids')).toHaveLength(1);
        const batchCall = invokeCalls.find(c => c.cmd === 'enqueue_downloads');
        expect(batchCall).toBeDefined();
        expect(batchCall?.args).toEqual({
            request: {
                target: 'tracks',
                trackIds: [302, 303],
                priority: 50,
                qualityPreference: 'hires',
                allowFallback: true,
                jobKind: 'playlist',
                // #874: the job remembers its playlist so closing it writes the .m3u8.
                playlistId: expect.any(Number),
            },
        });

        // Banner shows the engine summary as-is
        expect(wrapper.text()).toContain('Download queue: 2 queued');
        expect(invokeCalls.find(c => c.cmd === 'write_playlist_m3u8')).toBeUndefined();
    });

    it('Modo B writes the library .m3u8 when every track is already downloaded', async () => {
        const invokeCalls: { cmd: string; args: any }[] = [];
        mockInvoke((cmd, args) => {
            invokeCalls.push({ cmd, args });
            if (cmd === 'get_playlists') return mockPlaylists;
            if (cmd === 'get_local_playlist_tracks') {
                return makePage([
                    { id: 301, title: 'T1', duration_ms: 1000, download_status: 'downloaded', file_path: '/a.flac' },
                    { id: 302, title: 'T2', duration_ms: 2000, download_status: 'downloaded', file_path: '/b.flac' }
                ]);
            }
            if (cmd === 'write_playlist_m3u8') return '/library/Playlists/Chill Vibes.m3u8';
            return null;
        });

        const wrapper = mount(PlaylistView);
        await openPlaylistAndDownloadDialog(wrapper);

        const modeB = bodyButtons().find(b => b.textContent?.includes('missing tracks'));
        expect(modeB).toBeDefined();
        modeB!.click();
        await flushPromises();

        const writeCalls = invokeCalls.filter(c => c.cmd === 'write_playlist_m3u8');
        expect(writeCalls).toHaveLength(1);
        expect(writeCalls[0].args).toEqual({ playlistId: 1 });
        expect(invokeCalls.find(c => c.cmd === 'enqueue_downloads')).toBeUndefined();
    });

    it('Play follows the view sort when only the first page is loaded', async () => {
        const invokeCalls: { cmd: string; args?: Record<string, unknown> }[] = [];
        mockInvoke((cmd, args) => {
            invokeCalls.push({ cmd, args: args as Record<string, unknown> });
            if (cmd === 'get_playlists') return mockPlaylists;
            if (cmd === 'get_local_playlist_tracks') {
                const limit = (args as { limit?: number }).limit;
                return { ...mockPlaylistTracks, total: 501, has_more: limit === 100 };
            }
            return null;
        });

        const wrapper = mount(PlaylistView);
        await flushPromises();
        await wrapper.findAll('.group').find((el) => el.text().includes('Chill Vibes'))!.trigger('click');
        await flushPromises();
        await wrapper.get('[data-testid="playlist-sort-title"]').trigger('click');
        await flushPromises();
        await wrapper.findAll('button').find((el) => el.text().includes('Play All'))!.trigger('click');
        await flushPromises();

        expect(invokeCalls.filter(c => c.cmd === 'get_local_playlist_tracks').pop()?.args)
            .toMatchObject({ limit: 500, sortBy: 'title', direction: 'asc' });
        expect(invokeCalls.some(c => c.cmd === 'get_playlist_queue_tracks')).toBe(false);
    });

    it('Modo A exports the complete M3U even when only the first page is loaded', async () => {
        const invokeCalls: { cmd: string; args: any }[] = [];
        mockInvoke((cmd, args) => {
            invokeCalls.push({ cmd, args });
            if (cmd === 'get_playlists') return mockPlaylists;
            if (cmd === 'get_local_playlist_tracks') {
                return { ...mockPlaylistTracks, total: 501, has_more: true };
            }
            if (cmd === 'pick_save_file_path') {
                return { path: '/Users/tardis/Music/Chill Vibes.m3u', grantToken: 'grant-m3u-1' };
            }
            if (cmd === 'export_playlist_m3u') {
                return {
                    playlist_id: 1,
                    playlist_name: 'Chill Vibes',
                    total_tracks: 501,
                    verified_count: 500,
                    missing_count: 1,
                    missing_tracks: [
                        { track_id: 404, title: 'Ghost Song', artist_name: 'Artist X', reason: 'archivo_no_encontrado' }
                    ],
                    file_path: '/Users/tardis/Music/Chill Vibes.m3u',
                    bytes_written: 120,
                    m3u_content: '#EXTM3U\n'
                };
            }
            return null;
        });

        const wrapper = mount(PlaylistView);
        await openPlaylistAndDownloadDialog(wrapper);

        const modeA = bodyButtons().find(b => b.textContent?.includes('Only the ones I already have'));
        expect(modeA).toBeDefined();
        modeA!.click();
        await flushPromises();

        // Backend save dialog command was used, then export received playlistId + filePath + grantToken
        expect(invokeCalls.find(c => c.cmd === 'pick_save_file_path')).toBeDefined();
        const exportCall = invokeCalls.find(c => c.cmd === 'export_playlist_m3u');
        expect(exportCall).toBeDefined();
        expect(exportCall?.args).toEqual({
            playlistId: 1,
            filePath: '/Users/tardis/Music/Chill Vibes.m3u',
            grantToken: 'grant-m3u-1',
        });
        expect(invokeCalls.find(c => c.cmd === 'enqueue_downloads')).toBeUndefined();
        expect(invokeCalls.filter(c => c.cmd === 'get_local_playlist_tracks' && c.args.limit === 100)).toHaveLength(1);
        expect(invokeCalls.filter(c => c.cmd === 'get_local_playlist_tracks' && c.args.limit === 4)).toHaveLength(1);

        // Honest counts banner + collapsible missing list
        expect(wrapper.text()).toContain('M3U exported · 500/501 tracks verified');
        const missingToggle = wrapper.findAll('button').find((b: any) => b.text().includes('Missing (1)'));
        expect(missingToggle).toBeDefined();
        await missingToggle!.trigger('click');
        await flushPromises();
        expect(wrapper.text()).toContain('Ghost Song');
        expect(wrapper.text()).toContain('File not found');
    });

    it('quitar una repetición deja la otra ocurrencia en la lista', async () => {
        // PL02 (#155): la misma pista dos veces en posiciones distintas; quitar
        // una fila no puede borrar las demás repeticiones del mismo track id.
        const invokeCalls: { cmd: string; args: any }[] = [];
        let removed = false;
        const duplicatePage = makePage([
            { id: 301, position: 1, title: 'Chill Track 1', artist_name: 'Artist 1', album_name: 'Album 1', duration_ms: 180000 },
            { id: 301, position: 3, title: 'Chill Track 1', artist_name: 'Artist 1', album_name: 'Album 1', duration_ms: 180000 }
        ]);
        mockInvoke((cmd, args) => {
            invokeCalls.push({ cmd, args });
            if (cmd === 'get_playlists') return mockPlaylists;
            if (cmd === 'get_local_playlist_tracks') {
                if (args?.limit === 4) return duplicatePage;
                return removed
                    ? makePage([{ id: 301, position: 1, title: 'Chill Track 1', artist_name: 'Artist 1', album_name: 'Album 1', duration_ms: 180000 }])
                    : duplicatePage;
            }
            if (cmd === 'remove_from_playlist') {
                removed = true;
                return 1;
            }
            return null;
        });

        const wrapper = mount(PlaylistView);
        await flushPromises();
        await wrapper.findAll('.group').find((el: any) => el.text().includes('Chill Vibes'))!.trigger('click');
        await flushPromises();
        expect(wrapper.findAll('.track-row')).toHaveLength(2);

        const removeButtons = wrapper.findAll('button[aria-label="Remove Chill Track 1 from playlist"]');
        await removeButtons[1].trigger('click');
        await flushPromises();

        expect(invokeCalls).toContainEqual({
            cmd: 'remove_from_playlist',
            args: { playlistId: 1, occurrences: [{ trackId: 301, position: 3 }] }
        });
        expect(wrapper.findAll('.track-row')).toHaveLength(1);
    });

    it('PL03: loads only the first 100-track page and virtualizes rendered rows', async () => {
        const tracks = Array.from({ length: 1200 }, (_, index) => ({
            id: index + 1,
            position: index + 1,
            title: `Track ${index + 1}`,
            artist_name: 'Artist',
            album_name: 'Album',
            duration_ms: 180_000,
        }));
        const calls: { cmd: string; args: any }[] = [];
        mockInvoke((cmd, args) => {
            calls.push({ cmd, args });
            if (cmd === 'get_playlists') return mockPlaylists;
            if (cmd === 'get_local_playlist_tracks') {
                const offset = Number(args?.offset ?? 0);
                const limit = Number(args?.limit ?? 0);
                const pageTracks = tracks.slice(offset, offset + limit);
                return {
                    tracks: pageTracks,
                    total: tracks.length,
                    offset,
                    limit,
                    has_more: offset + pageTracks.length < tracks.length,
                };
            }
            return null;
        });

        const wrapper = mount(PlaylistView);
        await flushPromises();
        await wrapper.findAll('.playlist-item').find((el: any) => el.text().includes('Chill Vibes'))!.trigger('click');
        await flushPromises();

        expect(calls.filter(c => c.cmd === 'get_local_playlist_tracks')).toEqual([
            { cmd: 'get_local_playlist_tracks', args: { playlistId: 1, offset: 0, limit: 4 } },
            { cmd: 'get_local_playlist_tracks', args: { playlistId: 1, offset: 0, limit: 100 } },
        ]);
        expect(wrapper.findAll('.track-row').length).toBeGreaterThan(0);
        expect(wrapper.findAll('.track-row').length).toBeLessThan(100);
        expect(wrapper.text()).toContain('Track 1');
        expect(wrapper.find('[data-testid="playlist-tracks-truncated"]').exists()).toBe(false);
    });

    const pl03Cases: Array<{ name: string; scenario: () => Promise<void> }> = [
        {
            name: 'appends pages on scroll and can reach the final track beyond 500',
            scenario: async () => {
                const tracks = Array.from({ length: 750 }, (_, index) => ({
                    id: index === 99 ? 7 : index + 1,
                    position: index + 1,
                    title: `Track ${index + 1}`,
                    artist_name: 'Artist',
                    album_name: 'Album',
                    duration_ms: 180_000,
                }));
                const offsets: number[] = [];
                mockInvoke((cmd, args) => {
                    if (cmd === 'get_playlists') return mockPlaylists;
                    if (cmd === 'get_local_playlist_tracks') {
                        const offset = Number(args?.offset ?? 0);
                        const limit = Number(args?.limit ?? 0);
                        if (Number(args?.limit) === 100) offsets.push(offset);
                        const pageTracks = tracks.slice(offset, offset + limit);
                        return {
                            tracks: pageTracks,
                            total: tracks.length,
                            offset,
                            limit,
                            has_more: offset + pageTracks.length < tracks.length,
                        };
                    }
                    return null;
                });

                const wrapper = mount(PlaylistView);
                await flushPromises();
                await wrapper.findAll('.playlist-item').find((el: any) => el.text().includes('Chill Vibes'))!.trigger('click');
                await flushPromises();
                expect(offsets).toEqual([0]);

                for (const loadedCount of [100, 200, 300, 400, 500, 600, 750]) {
                    const scroller = wrapper.get('[data-testid="playlist-tracks-scroller"]');
                    const element = scroller.element as HTMLElement;
                    Object.defineProperty(element, 'clientHeight', { value: 600, configurable: true });
                    Object.defineProperty(element, 'scrollHeight', { value: loadedCount * ROW + 600, configurable: true });
                    Object.defineProperty(element, 'scrollTop', { value: loadedCount * ROW, writable: true, configurable: true });
                    await scroller.trigger('scroll');
                    await flushPromises();
                }

                expect(offsets).toEqual([0, 100, 200, 300, 400, 500, 600, 700]);
                expect((wrapper.vm as any).$.setupState.playlistTracks).toHaveLength(750);
                expect(wrapper.findAll('.track-row').length).toBeLessThan(750);
                expect(wrapper.text()).toContain('Track 750');
                expect(wrapper.text()).toContain('Showing all 750 tracks');
            },
        },
        {
            name: 'discards a late page from the previous playlist and keeps the new one loadable',
            scenario: async () => {
                let resolveOldPage!: (value: any) => void;
                const calls: { cmd: string; args: any }[] = [];
                const playlists = [
                    { id: 1, name: 'First Playlist', track_count: 200 },
                    { id: 2, name: 'Second Playlist', track_count: 200 },
                ];
                mockInvoke((cmd, args) => {
                    calls.push({ cmd, args });
                    if (cmd === 'get_playlists') return playlists;
                    if (cmd === 'get_local_playlist_tracks') {
                        const playlistId = Number(args?.playlistId);
                        const offset = Number(args?.offset ?? 0);
                        if (playlistId === 1 && offset === 100) {
                            return new Promise(resolve => { resolveOldPage = resolve; });
                        }
                        const baseId = playlistId === 1 ? 1000 : 2000;
                        const tracks = Array.from({ length: 100 }, (_, index) => ({
                            id: baseId + offset + index + 1,
                            position: offset + index + 1,
                            title: `Playlist ${playlistId} Track ${offset + index + 1}`,
                            artist_name: 'Artist',
                            album_name: 'Album',
                            duration_ms: 180_000,
                        }));
                        return { tracks, total: 200, offset, limit: 100, has_more: offset === 0 };
                    }
                    return null;
                });

                const wrapper = mount(PlaylistView);
                await flushPromises();
                await wrapper.findAll('.playlist-item').find((el: any) => el.text().includes('First Playlist'))!.trigger('click');
                await flushPromises();

                const scrollToEnd = async (loadedCount: number) => {
                    const scroller = wrapper.get('[data-testid="playlist-tracks-scroller"]');
                    const element = scroller.element as HTMLElement;
                    Object.defineProperty(element, 'clientHeight', { value: 600, configurable: true });
                    Object.defineProperty(element, 'scrollHeight', { value: loadedCount * ROW + 600, configurable: true });
                    Object.defineProperty(element, 'scrollTop', { value: loadedCount * ROW, writable: true, configurable: true });
                    await scroller.trigger('scroll');
                    await flushPromises();
                };

                await scrollToEnd(100);
                await wrapper.findAll('.playlist-item').find((el: any) => el.text().includes('Second Playlist'))!.trigger('click');
                await flushPromises();

                resolveOldPage({
                    tracks: [{ id: 1101, position: 101, title: 'Stale Track', duration_ms: 1000 }],
                    total: 200,
                    offset: 100,
                    limit: 100,
                    has_more: false,
                });
                await flushPromises();

                const state = (wrapper.vm as any).$.setupState;
                expect(state.playlistTracks).toHaveLength(100);
                expect(state.playlistTracks[0].title).toBe('Playlist 2 Track 1');
                expect(state.isLoadingMore).toBe(false);

                await scrollToEnd(100);
                expect(calls).toContainEqual({ cmd: 'get_local_playlist_tracks', args: { playlistId: 2, offset: 100, limit: 100 } });
                expect(state.playlistTracks).toHaveLength(200);
            },
        },
        {
            name: 'deleting a playlist invalidates its pending track response',
            scenario: async () => {
                let resolvePage!: (value: any) => void;
                mockInvoke((cmd) => {
                    if (cmd === 'get_playlists') return mockPlaylists;
                    if (cmd === 'get_local_playlist_tracks') {
                        return new Promise(resolve => { resolvePage = resolve; });
                    }
                    if (cmd === 'delete_playlist') return null;
                    return null;
                });

                const wrapper = mount(PlaylistView);
                await flushPromises();
                await wrapper.findAll('.playlist-item').find((el: any) => el.text().includes('Chill Vibes'))!.trigger('click');
                await flushPromises();
                expect(wrapper.find('[data-testid="playlist-tracks-loading"]').exists()).toBe(true);

                await wrapper.find('button[aria-label="Delete playlist"]').trigger('click');
                await flushPromises();
                const { resolveDialog } = useDialog();
                resolveDialog('confirm');
                await flushPromises();

                resolvePage({
                    tracks: [{ id: 301, position: 1, title: 'Deleted playlist track', duration_ms: 1000 }],
                    total: 1,
                    offset: 0,
                    limit: 100,
                    has_more: false,
                });
                await flushPromises();

                const state = (wrapper.vm as any).$.setupState;
                expect(state.selectedPlaylist).toBeNull();
                expect(state.playlistTracks).toHaveLength(0);
                expect(state.isLoading).toBe(false);
            },
        },
    ];

    it.each(pl03Cases)('PL03: $name', async ({ scenario }) => {
        await scenario();
    });

    it('PL03: keeps loaded rows and offers retry when a later page fails', async () => {
        let failSecondPage = true;
        const offsets: number[] = [];
        mockInvoke((cmd, args) => {
            if (cmd === 'get_playlists') return mockPlaylists;
            if (cmd === 'get_local_playlist_tracks') {
                const offset = Number(args?.offset ?? 0);
                if (Number(args?.limit) === 100) offsets.push(offset);
                if (offset === 100 && failSecondPage) throw new Error('page two is unavailable');
                const pageTracks = Array.from({ length: 100 }, (_, index) => ({
                    id: offset + index + 1,
                    position: offset + index + 1,
                    title: `Track ${offset + index + 1}`,
                    artist_name: 'Artist',
                    album_name: 'Album',
                    duration_ms: 180_000,
                }));
                return {
                    tracks: pageTracks,
                    total: 200,
                    offset,
                    limit: 100,
                    has_more: offset === 0,
                };
            }
            return null;
        });

        const wrapper = mount(PlaylistView);
        await flushPromises();
        await wrapper.findAll('.playlist-item').find((el: any) => el.text().includes('Chill Vibes'))!.trigger('click');
        await flushPromises();

        const scroller = wrapper.get('[data-testid="playlist-tracks-scroller"]');
        const element = scroller.element as HTMLElement;
        Object.defineProperty(element, 'clientHeight', { value: 600, configurable: true });
        Object.defineProperty(element, 'scrollHeight', { value: 6200, configurable: true });
        Object.defineProperty(element, 'scrollTop', { value: 5600, writable: true, configurable: true });
        await scroller.trigger('scroll');
        await flushPromises();

        expect(wrapper.find('[data-testid="playlist-tracks-load-more-error"]').text()).toContain('page two is unavailable');
        expect(wrapper.find('[data-testid="playlist-tracks-error"]').exists()).toBe(false);
        expect((wrapper.vm as any).$.setupState.playlistTracks).toHaveLength(100);

        failSecondPage = false;
        await wrapper.find('[data-testid="playlist-tracks-load-more-error"] button').trigger('click');
        await flushPromises();

        expect(offsets).toEqual([0, 100, 100]);
        expect((wrapper.vm as any).$.setupState.playlistTracks).toHaveLength(200);
        expect(wrapper.find('[data-testid="playlist-tracks-load-more-error"]').exists()).toBe(false);
        expect(wrapper.text()).toContain('Showing all 200 tracks');
    });

    it('does not delete when the confirmation is cancelled', async () => {
        const invokeCalls: { cmd: string; args: any }[] = [];
        mockInvoke((cmd, args) => {
            invokeCalls.push({ cmd, args });
            if (cmd === 'get_playlists') return mockPlaylists;
            if (cmd === 'get_local_playlist_tracks') return makePage([]);
            return null;
        });

        const wrapper = mount(PlaylistView);
        await flushPromises();

        const playlistItem = wrapper.findAll('.playlist-item').find((el: any) => el.text().includes('Chill Vibes'));
        expect(playlistItem).toBeDefined();
        await playlistItem!.trigger('click');
        await flushPromises();

        const deleteButton = wrapper.find('button[aria-label="Delete playlist"]');
        expect(deleteButton.exists()).toBe(true);
        await deleteButton.trigger('click');
        await flushPromises();

        // Cancelar el diálogo R13: la playlist se queda y no hay IPC de borrado.
        const { resolveDialog } = useDialog();
        resolveDialog('cancel');
        await flushPromises();

        expect(invokeCalls.some(c => c.cmd === 'delete_playlist')).toBe(false);
        expect(wrapper.text()).toContain('Chill Vibes');
    });

});

describe('PlaylistView tarjeta de filtros y orden (Stitch 03)', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
        document.body.innerHTML = '';
    });

    const names = (wrapper: any): string[] =>
        wrapper.findAll('.playlist-sidebar .playlist-item p.font-medium').map((p: any) => p.text())
            .filter((n: string) => n !== 'Favorites');

    it('el filtro vive fuera del panel izquierdo y el orden reordena la lista', async () => {
        const counts: Record<number, number> = { 1: 9, 2: 3, 3: 5 };
        mockInvoke((cmd, args) => {
            // La vista reescribe track_count con el total de la primera página.
            if (cmd === 'get_local_playlist_tracks') {
                const n = counts[(args as { playlistId: number }).playlistId] ?? 0;
                const tracks = Array.from({ length: n }, (_, i) => ({ id: i + 1, title: `T${i}`, duration_ms: 1000 }));
                return { tracks, total: n, offset: 0, limit: 4, has_more: false };
            }
            if (cmd === 'get_playlists') {
                return [
                    { id: 1, name: 'Zulu', track_count: 9, is_favorite: false, account_id: 1 },
                    { id: 2, name: 'Alpha', track_count: 3, is_favorite: false, account_id: 1 },
                    { id: 3, name: 'Mike', track_count: 5, is_favorite: false, account_id: 1 },
                ];
            }
            return null;
        });
        const wrapper = mount(PlaylistView);
        await flushPromises();

        expect(wrapper.find('.playlist-sidebar [role="tablist"], .playlist-sidebar input[type="search"]').exists()).toBe(false);
        expect(names(wrapper)).toEqual(['Zulu', 'Alpha', 'Mike']);

        await wrapper.find('[data-testid="playlist-sort"]').setValue('name');
        expect(names(wrapper)).toEqual(['Alpha', 'Mike', 'Zulu']);

        await wrapper.find('[data-testid="playlist-sort"]').setValue('tracks');
        await flushPromises();
        expect(names(wrapper)).toEqual(['Zulu', 'Mike', 'Alpha']);
        await wrapper.find('[data-testid="playlist-sort"]').setValue('default');
        expect(names(wrapper)).toEqual(['Zulu', 'Alpha', 'Mike']);
        await wrapper.find('input[type="search"]').setValue('ali');
        expect(names(wrapper)).toEqual([]);
        await wrapper.find('input[type="search"]').setValue('alp');
        expect(names(wrapper)).toEqual(['Alpha']);
    });
});

describe('PlaylistView smart playlist builder (#430)', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
        document.body.innerHTML = '';
    });

    const smartPlaylist = {
        id: 99,
        name: 'Old Smart',
        track_count: 2,
        is_smart: true,
        rules_json: JSON.stringify([
            { field: 'genre', operator: 'contains', value: 'Rock' },
            { field: 'year', operator: 'greaterThan', value: '1980' },
        ]),
    };

    it('abre una v1 como AND plano y guarda el mismo JSON que previsualiza', async () => {
        const invokeCalls: { cmd: string; args: any }[] = [];
        let previewArgs: any = null;

        mockInvoke((cmd, args) => {
            invokeCalls.push({ cmd, args });
            if (cmd === 'get_playlists') return [smartPlaylist];
            if (cmd === 'get_local_playlist_tracks') {
                return { tracks: [], total: 0, offset: 0, limit: 100, has_more: false };
            }
            if (cmd === 'preview_smart_playlist') {
                previewArgs = args;
                return {
                    count: 2,
                    offset: 0,
                    limit: 20,
                    tracks: [{ id: 1, title: 'Previewed', artistName: 'Queen', playCount: 4 }],
                };
            }
            if (cmd === 'update_smart_playlist') {
                return { ...smartPlaylist, name: (args as any).name, rules_json: (args as any).rulesJson };
            }
            return null;
        });

        const wrapper = mount(PlaylistView);
        await flushPromises();

        const smartItem = wrapper.findAll('.playlist-item').find((el: any) => el.text().includes('Old Smart'));
        expect(smartItem).toBeDefined();
        await smartItem!.trigger('click');
        await flushPromises();

        const editButton = wrapper.find('[data-testid="smart-playlist-edit"]');
        expect(editButton.exists()).toBe(true);
        await editButton.trigger('click');
        await flushPromises();

        const nameInput = document.body.querySelector('[data-testid="smart-playlist-name"]') as HTMLInputElement;
        expect(nameInput.value).toBe('Old Smart');

        // v1 se ve como un único grupo AND plano.
        expect(document.body.querySelectorAll('[data-testid="smart-rule-group"]')).toHaveLength(1);
        expect(document.body.querySelectorAll('[data-testid="smart-rule-row"]')).toHaveLength(2);

        // Añade un grupo anidado OR con una condición.
        const root = document.body.querySelector('[data-testid="smart-rule-group"]') as HTMLElement;
        (root.querySelector('[data-testid="smart-add-group"]') as HTMLButtonElement).click();
        await flushPromises();

        const groups = Array.from(document.body.querySelectorAll('[data-testid="smart-rule-group"]'));
        expect(groups).toHaveLength(2);
        (groups[1].querySelector('[data-testid="smart-add-rule"]') as HTMLButtonElement).click();
        await flushPromises();

        const nestedMatch = document.body.querySelectorAll('[data-testid="smart-group-match"]')[1] as HTMLSelectElement;
        nestedMatch.value = 'any';
        nestedMatch.dispatchEvent(new Event('change'));
        await flushPromises();

        nameInput.value = 'Edited Smart';
        nameInput.dispatchEvent(new Event('input'));
        await flushPromises();

        (document.body.querySelector('[data-testid="smart-preview-refresh"]') as HTMLButtonElement).click();
        await flushPromises();

        const previewed = JSON.parse(previewArgs.rulesJson);
        expect(previewed.version).toBe(2);
        expect(previewed.match).toBe('all');
        expect(previewed.rules).toHaveLength(3);
        expect(previewed.rules[2].match).toBe('any');

        (document.body.querySelector('[data-testid="smart-playlist-save"]') as HTMLButtonElement).click();
        await flushPromises();

        const updateCall = invokeCalls.find(call => call.cmd === 'update_smart_playlist');
        expect(updateCall).toBeDefined();
        expect(updateCall!.args).toMatchObject({ playlistId: 99, name: 'Edited Smart' });
        expect(updateCall!.args.rulesJson).toBe(previewArgs.rulesJson);
    });

    it('guards Smart Playlist modal on backdrop click, Escape, and Cancel when dirty, and closes immediately when clean', async () => {
        const { activeDialog, dialogQueue, resolveDialog } = useDialog();

        mockInvoke((cmd) => {
            if (cmd === 'get_playlists') return [smartPlaylist];
            if (cmd === 'get_local_playlist_tracks') {
                return { tracks: [], total: 0, offset: 0, limit: 100, has_more: false };
            }
            if (cmd === 'preview_smart_playlist') {
                return { count: 0, offset: 0, limit: 20, tracks: [] };
            }
            return null;
        });

        const wrapper = mount(PlaylistView, { attachTo: document.body });
        await flushPromises();

        const smartItem = wrapper.findAll('.playlist-item').find((el) => el.text().includes('Old Smart'));
        await smartItem!.trigger('click');
        await flushPromises();

        // Open and close immediately on backdrop click when clean
        await wrapper.find('[data-testid="smart-playlist-edit"]').trigger('click');
        await flushPromises();
        expect(document.body.querySelector('[data-testid="smart-playlist-unsaved-indicator"]')).toBeNull();

        let backdrop = document.body.querySelector('.modal-backdrop') as HTMLElement;
        backdrop.dispatchEvent(new MouseEvent('click', { bubbles: true }));
        await flushPromises();
        expect(dialogQueue.value).toHaveLength(0);
        expect(document.body.querySelector('[data-testid="smart-playlist-name"]')).toBeNull();

        // Re-open, edit name, verify unsaved indicator and guard on backdrop, Escape, and Cancel
        await wrapper.find('[data-testid="smart-playlist-edit"]').trigger('click');
        await flushPromises();
        const nameInput = document.body.querySelector('[data-testid="smart-playlist-name"]') as HTMLInputElement;
        nameInput.value = 'Chill Mix Updated';
        nameInput.dispatchEvent(new Event('input'));
        await flushPromises();
        expect(document.body.querySelector('[data-testid="smart-playlist-unsaved-indicator"]')).not.toBeNull();

        backdrop = document.body.querySelector('.modal-backdrop') as HTMLElement;
        backdrop.dispatchEvent(new MouseEvent('click', { bubbles: true }));
        await flushPromises();
        expect(activeDialog.value?.confirmLabel).toBe('Discard changes');
        resolveDialog(null);
        await flushPromises();
        expect(document.body.querySelector('[data-testid="smart-playlist-name"]')).not.toBeNull();

        backdrop.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
        await flushPromises();
        expect(activeDialog.value?.confirmLabel).toBe('Discard changes');
        resolveDialog(null);
        await flushPromises();
        expect(document.body.querySelector('[data-testid="smart-playlist-name"]')).not.toBeNull();

        const cancelBtn = Array.from(document.body.querySelectorAll('.modal-footer button')).find(
            (b) => b.textContent?.trim() === 'Cancel',
        ) as HTMLButtonElement;
        cancelBtn.click();
        await flushPromises();
        expect(activeDialog.value?.confirmLabel).toBe('Discard changes');
        resolveDialog('confirm');
        await flushPromises();
        expect(document.body.querySelector('[data-testid="smart-playlist-name"]')).toBeNull();

        wrapper.unmount();
    });

    it('exports portable CSV, JSON, and TXT playlists and ignores cancelled save dialogs', async () => {
        const invokeCalls: { cmd: string; args: unknown }[] = [];
        const playlists = [{ id: 1, name: 'Chill Vibes', track_count: 2, is_favorite: false, account_id: 1 }];
        const tracksPage = {
            tracks: [
                { id: 301, position: 1, title: 'Chill Track 1', artist_name: 'Artist 1', album_name: 'Album 1', duration_ms: 180000 },
                { id: 302, position: 2, title: 'Chill Track 2', artist_name: 'Artist 2', album_name: 'Album 2', duration_ms: 200000 },
            ],
            total: 2,
            offset: 0,
            limit: 500,
            has_more: false,
        };
        let saveResponse: { path: string; grantToken: string } | null = {
            path: '/tmp/Chill Vibes.csv',
            grantToken: 'grant-csv-1',
        };
        mockInvoke((cmd, args) => {
            invokeCalls.push({ cmd, args });
            if (cmd === 'get_playlists') return playlists;
            if (cmd === 'get_local_playlist_tracks') return tracksPage;
            if (cmd === 'pick_save_file_path') return saveResponse;
            if (cmd === 'export_playlist_file') {
                const rec = (args ?? {}) as Record<string, unknown>;
                const filePath = String(rec.filePath ?? '');
                return {
                    playlist_id: Number(rec.playlistId ?? 1),
                    playlist_name: 'Chill Vibes',
                    format: filePath.split('.').pop() ?? 'csv',
                    track_count: 2,
                    file_path: filePath,
                    bytes_written: 128,
                };
            }
            return null;
        });

        const wrapper = mount(PlaylistView);
        await flushPromises();
        const playlistItem = wrapper.findAll('.group').find((el) => el.text().includes('Chill Vibes'));
        expect(playlistItem).toBeDefined();
        await playlistItem!.trigger('click');
        await flushPromises();

        // Download Playlist modal no longer houses portable CSV/JSON/TXT export.
        const openDownloadBtn = wrapper.findAll('button').find((b) => b.text().includes('Download Playlist'));
        expect(openDownloadBtn).toBeDefined();
        await openDownloadBtn!.trigger('click');
        await flushPromises();
        expect(document.body.querySelector('[data-testid="portable-playlist-export"]')).toBeNull();
        const closeDownloadBtn = Array.from(document.body.querySelectorAll('button')).find((b) => b.textContent?.trim() === 'Close');
        closeDownloadBtn?.click();
        await flushPromises();

        // Open portable export from the Tools menu.
        const toolsBtn = wrapper.find('[data-testid="playlist-tools-button"]');
        expect(toolsBtn.exists()).toBe(true);
        await toolsBtn.trigger('click');
        await flushPromises();
        const exportMenuItem = document.body.querySelector('[data-testid="playlist-tools-export"]') as HTMLButtonElement | null;
        expect(exportMenuItem).not.toBeNull();
        exportMenuItem!.click();
        await flushPromises();

        const csvBtn = document.body.querySelector('[data-testid="export-playlist-csv"]') as HTMLButtonElement | null;
        const jsonBtn = document.body.querySelector('[data-testid="export-playlist-json"]') as HTMLButtonElement | null;
        const txtBtn = document.body.querySelector('[data-testid="export-playlist-txt"]') as HTMLButtonElement | null;
        expect(csvBtn).not.toBeNull();
        expect(jsonBtn).not.toBeNull();
        expect(txtBtn).not.toBeNull();

        csvBtn!.click();
        await flushPromises();

        const exportCall = invokeCalls.find(c => c.cmd === 'export_playlist_file');
        expect(exportCall?.args).toEqual({
            playlistId: 1,
            filePath: '/tmp/Chill Vibes.csv',
            grantToken: 'grant-csv-1',
        });

        // Re-open export modal via Tools menu and cancel save dialog -> export_playlist_file must not be called again.
        await toolsBtn.trigger('click');
        await flushPromises();
        const exportMenuItem2 = document.body.querySelector('[data-testid="playlist-tools-export"]') as HTMLButtonElement | null;
        expect(exportMenuItem2).not.toBeNull();
        exportMenuItem2!.click();
        await flushPromises();

        saveResponse = null;
        const jsonBtn2 = document.body.querySelector('[data-testid="export-playlist-json"]') as HTMLButtonElement | null;
        jsonBtn2!.click();
        await flushPromises();

        expect(invokeCalls.filter(c => c.cmd === 'export_playlist_file')).toHaveLength(1);
    });

    it('exposes aria-pressed and direction-aware aria-label on track sort buttons', async () => {
        const playlists = [{ id: 1, name: 'Chill Vibes', track_count: 2, is_favorite: false, account_id: 1 }];
        const tracksPage = {
            tracks: [
                { id: 301, position: 1, title: 'Chill Track 1', artist_name: 'Artist 1', album_name: 'Album 1', duration_ms: 180000 },
                { id: 302, position: 2, title: 'Chill Track 2', artist_name: 'Artist 2', album_name: 'Album 2', duration_ms: 200000 },
            ],
            total: 2,
            offset: 0,
            limit: 500,
            has_more: false,
        };
        mockInvoke((cmd) => {
            if (cmd === 'get_playlists') return playlists;
            if (cmd === 'get_local_playlist_tracks') return tracksPage;
            if (cmd === 'sort_playlist_tracks') return true;
            return null;
        });

        const wrapper = mount(PlaylistView);
        await flushPromises();
        const playlistItem = wrapper.findAll('.group').find((el) => el.text().includes('Chill Vibes'));
        expect(playlistItem).toBeDefined();
        await playlistItem!.trigger('click');
        await flushPromises();

        const titleBtn = wrapper.get('[data-testid="playlist-sort-title"]');
        const artistBtn = wrapper.get('[data-testid="playlist-sort-artist"]');
        const albumBtn = wrapper.get('[data-testid="playlist-sort-album"]');
        const addedBtn = wrapper.get('[data-testid="playlist-sort-added"]');
        const durationBtn = wrapper.get('[data-testid="playlist-sort-duration"]');

        expect(titleBtn.attributes('aria-pressed')).toBe('false');
        expect(titleBtn.attributes('aria-label')).toBe('Sort by Title');
        expect(artistBtn.attributes('aria-pressed')).toBe('false');
        expect(artistBtn.attributes('aria-label')).toBe('Sort by Artist');
        expect(albumBtn.attributes('aria-pressed')).toBe('false');
        expect(albumBtn.attributes('aria-label')).toBe('Sort by Album');
        expect(addedBtn.attributes('aria-pressed')).toBe('false');
        expect(addedBtn.attributes('aria-label')).toBe('Sort by Added');
        expect(durationBtn.attributes('aria-pressed')).toBe('false');
        expect(durationBtn.attributes('aria-label')).toBe('Sort by Duration');

        // First click on Title sorts ascending
        await titleBtn.trigger('click');
        await flushPromises();
        expect(titleBtn.attributes('aria-pressed')).toBe('true');
        expect(titleBtn.attributes('aria-label')).toBe('Sort by Title, ascending');
        expect(artistBtn.attributes('aria-pressed')).toBe('false');
        expect(artistBtn.attributes('aria-label')).toBe('Sort by Artist');

        // Second click on Title toggles to descending
        await titleBtn.trigger('click');
        await flushPromises();
        expect(titleBtn.attributes('aria-pressed')).toBe('true');
        expect(titleBtn.attributes('aria-label')).toBe('Sort by Title, descending');

        // Clicking Duration switches active column and resets Title
        await durationBtn.trigger('click');
        await flushPromises();
        expect(durationBtn.attributes('aria-pressed')).toBe('true');
        expect(durationBtn.attributes('aria-label')).toBe('Sort by Duration, ascending');
        expect(titleBtn.attributes('aria-pressed')).toBe('false');
        expect(titleBtn.attributes('aria-label')).toBe('Sort by Title');

        wrapper.unmount();
    });

    it('exposes role=group, aria-pressed, and fieldset/legend semantics in Merge and Split modals', async () => {
        const playlists = [
            { id: 1, name: 'Chill Vibes', track_count: 4, is_favorite: false, account_id: 1 },
            { id: 2, name: 'Road Trip', track_count: 3, is_favorite: false, account_id: 1 },
            { id: 3, name: 'Smart Mix', track_count: 4, is_favorite: false, is_smart: true, account_id: null },
        ];
        const tracksPage = {
            tracks: [
                { id: 301, position: 1, title: 'Chill Track 1', artist_name: 'Artist 1', album_name: 'Album 1', duration_ms: 180000 },
                { id: 302, position: 2, title: 'Chill Track 2', artist_name: 'Artist 2', album_name: 'Album 2', duration_ms: 200000 },
            ],
            total: 2,
            offset: 0,
            limit: 500,
            has_more: false,
        };
        mockInvoke((cmd) => {
            if (cmd === 'get_playlists') return playlists;
            if (cmd === 'get_local_playlist_tracks') return tracksPage;
            if (cmd === 'get_smart_playlist_tracks') return tracksPage;
            return null;
        });

        const wrapper = mount(PlaylistView);
        await flushPromises();
        const regularItem = wrapper.findAll('.group').find((el) => el.text().includes('Chill Vibes'));
        expect(regularItem).toBeDefined();
        await regularItem!.trigger('click');
        await flushPromises();

        // Open Merge modal via playlist tools menu
        await wrapper.get('[data-testid="playlist-tools-button"]').trigger('click');
        await flushPromises();
        const mergeMenuItem = document.body.querySelector('[data-testid="playlist-tools-merge"]') as HTMLButtonElement | null;
        expect(mergeMenuItem).not.toBeNull();
        mergeMenuItem!.click();
        await flushPromises();

        const mergeModal = document.body.querySelector('[data-testid="merge-playlists-modal"]') as HTMLElement | null;
        expect(mergeModal).not.toBeNull();

        const mergeGroup = mergeModal!.querySelector('[role="group"][aria-label="Merge mode"]');
        expect(mergeGroup).not.toBeNull();

        const appendBtn = mergeGroup!.querySelector('[data-testid="merge-mode-append"]') as HTMLButtonElement;
        const joinBtn = mergeGroup!.querySelector('[data-testid="merge-mode-join"]') as HTMLButtonElement;
        expect(appendBtn.getAttribute('aria-pressed')).toBe('true');
        expect(joinBtn.getAttribute('aria-pressed')).toBe('false');

        // Checklist is wrapped in <fieldset> with <legend class="form-label">
        const fieldset = mergeModal!.querySelector('fieldset');
        expect(fieldset).not.toBeNull();
        const legend = fieldset!.querySelector('legend.form-label');
        expect(legend).not.toBeNull();
        expect(legend!.textContent?.trim()).toBe('Select playlists to append');
        expect(fieldset!.querySelector('[data-testid="merge-source-2"]')).not.toBeNull();

        // Switching to Join mode updates aria-pressed and legend text
        joinBtn.click();
        await flushPromises();
        expect(appendBtn.getAttribute('aria-pressed')).toBe('false');
        expect(joinBtn.getAttribute('aria-pressed')).toBe('true');
        expect(legend!.textContent?.trim()).toBe('Select playlists to join (at least 2)');

        // Close Merge modal and open Split modal
        const cancelMerge = Array.from(document.body.querySelectorAll('.modal-footer button')).find(
            (b) => b.textContent?.trim() === 'Cancel',
        ) as HTMLButtonElement;
        cancelMerge.click();
        await flushPromises();

        await wrapper.get('[data-testid="playlist-tools-button"]').trigger('click');
        await flushPromises();
        const splitMenuItem = document.body.querySelector('[data-testid="playlist-tools-split"]') as HTMLButtonElement | null;
        expect(splitMenuItem).not.toBeNull();
        splitMenuItem!.click();
        await flushPromises();

        const splitModal = document.body.querySelector('[data-testid="split-playlist-modal"]') as HTMLElement | null;
        expect(splitModal).not.toBeNull();

        const splitGroup = splitModal!.querySelector('[role="group"][aria-label="Split mode"]');
        expect(splitGroup).not.toBeNull();
        const partsBtn = splitGroup!.querySelector('[data-testid="split-mode-parts"]') as HTMLButtonElement;
        const tracksBtn = splitGroup!.querySelector('[data-testid="split-mode-tracks"]') as HTMLButtonElement;
        expect(partsBtn.getAttribute('aria-pressed')).toBe('true');
        expect(tracksBtn.getAttribute('aria-pressed')).toBe('false');

        tracksBtn.click();
        await flushPromises();
        expect(partsBtn.getAttribute('aria-pressed')).toBe('false');
        expect(tracksBtn.getAttribute('aria-pressed')).toBe('true');

        // Close Split modal and test smart playlist edge case (cannot append -> append disabled + aria-pressed="false")
        const cancelSplit = Array.from(document.body.querySelectorAll('.modal-footer button')).find(
            (b) => b.textContent?.trim() === 'Cancel',
        ) as HTMLButtonElement;
        cancelSplit.click();
        await flushPromises();

        const smartItem = wrapper.findAll('.group').find((el) => el.text().includes('Smart Mix'));
        expect(smartItem).toBeDefined();
        await smartItem!.trigger('click');
        await flushPromises();

        // Column sort is view-only, so it is offered here too; saving an order is not.
        await wrapper.get('[data-testid="playlist-sort-title"]').trigger('click');
        await flushPromises();
        expect(wrapper.find('[data-testid="playlist-sort-save-order"]').exists()).toBe(false);

        await wrapper.get('[data-testid="playlist-tools-button"]').trigger('click');
        await flushPromises();
        const smartMergeItem = document.body.querySelector('[data-testid="playlist-tools-merge"]') as HTMLButtonElement | null;
        expect(smartMergeItem).not.toBeNull();
        smartMergeItem!.click();
        await flushPromises();

        const smartAppendBtn = document.body.querySelector('[data-testid="merge-mode-append"]') as HTMLButtonElement;
        const smartJoinBtn = document.body.querySelector('[data-testid="merge-mode-join"]') as HTMLButtonElement;
        expect(smartAppendBtn.disabled).toBe(true);
        expect(smartAppendBtn.getAttribute('aria-pressed')).toBe('false');
        expect(smartJoinBtn.getAttribute('aria-pressed')).toBe('true');

        wrapper.unmount();
    });

    it('cycles view-only column sort asc/desc/saved without mutating SQLite and disables manual reorder', async () => {
        const invokeCalls: { cmd: string; args?: Record<string, unknown> }[] = [];
        const twoPlaylists = [
            { id: 1, name: 'Chill Vibes', track_count: 2, is_favorite: false, account_id: 1 },
            { id: 2, name: 'Road Trip', track_count: 2, is_favorite: false, account_id: 1 },
        ];
        const tracksPage = {
            tracks: [
                { id: 301, position: 1, title: 'Chill Track 1', artist_name: 'Artist 1', album_name: 'Album 1', duration_ms: 180000 },
                { id: 302, position: 2, title: 'Chill Track 2', artist_name: 'Artist 2', album_name: 'Album 2', duration_ms: 200000 },
            ],
            total: 2,
            offset: 0,
            limit: 500,
            has_more: false,
        };
        mockInvoke((cmd, args) => {
            invokeCalls.push({ cmd, args });
            if (cmd === 'get_playlists') return twoPlaylists;
            if (cmd === 'get_local_playlist_tracks') return tracksPage;
            if (cmd === 'get_playlist_conflict_state') {
                return { playlist_id: args?.playlistId ?? 1, conflict_mode: 'editable', is_remote: false, requires_mode_choice: false, pending_reviews: [] };
            }
            return null;
        });

        const wrapper = mount(PlaylistView);
        await flushPromises();
        const firstPl = wrapper.findAll('.group').find((el) => el.text().includes('Chill Vibes'));
        await firstPl!.trigger('click');
        await flushPromises();

        // Initially no sort banner and rows are draggable.
        expect(wrapper.find('[data-testid="playlist-sort-banner"]').exists()).toBe(false);
        expect(wrapper.find('.track-row').attributes('draggable')).toBe('true');

        // 1st click on Artist -> asc
        await wrapper.find('[data-testid="playlist-sort-artist"]').trigger('click');
        await flushPromises();
        expect(wrapper.find('[data-testid="playlist-sort-arrow-artist"]').exists()).toBe(true);
        expect(wrapper.find('[data-testid="playlist-sort-banner"]').exists()).toBe(true);
        expect(wrapper.find('[data-testid="playlist-sort-save-order"]').exists()).toBe(true);
        expect(wrapper.find('.track-row').attributes('draggable')).toBe('false');
        expect(wrapper.find('[data-reorder-control="prev"]').attributes('disabled')).toBeDefined();

        const fetchCallsAfterAsc = invokeCalls.filter(c => c.cmd === 'get_local_playlist_tracks');
        expect(fetchCallsAfterAsc[fetchCallsAfterAsc.length - 1]?.args).toMatchObject({
            playlistId: 1,
            sortBy: 'artist',
            direction: 'asc',
        });

        // 2nd click on Artist -> desc
        await wrapper.find('[data-testid="playlist-sort-artist"]').trigger('click');
        await flushPromises();
        expect(wrapper.find('[data-testid="playlist-sort-arrow-artist"]').exists()).toBe(true);
        const fetchCallsAfterDesc = invokeCalls.filter(c => c.cmd === 'get_local_playlist_tracks');
        expect(fetchCallsAfterDesc[fetchCallsAfterDesc.length - 1]?.args).toMatchObject({
            playlistId: 1,
            sortBy: 'artist',
            direction: 'desc',
        });

        // Zero persistent sort writes occurred.
        expect(invokeCalls.filter(c => c.cmd === 'sort_playlist_tracks')).toHaveLength(0);

        // Switching to a different playlist clears activeTrackSort.
        const secondPl = wrapper.findAll('.group').find((el) => el.text().includes('Road Trip'));
        await secondPl!.trigger('click');
        await flushPromises();
        expect(wrapper.find('[data-testid="playlist-sort-banner"]').exists()).toBe(false);
        expect(wrapper.find('[data-testid="playlist-sort-arrow-artist"]').exists()).toBe(false);

        // Re-select first playlist, sort Title asc -> desc -> null (saved order).
        await firstPl!.trigger('click');
        await flushPromises();
        await wrapper.find('[data-testid="playlist-sort-title"]').trigger('click');
        await flushPromises();
        await wrapper.find('[data-testid="playlist-sort-title"]').trigger('click');
        await flushPromises();
        await wrapper.find('[data-testid="playlist-sort-title"]').trigger('click');
        await flushPromises();
        expect(wrapper.find('[data-testid="playlist-sort-banner"]').exists()).toBe(false);
        expect(wrapper.find('.track-row').attributes('draggable')).toBe('true');
        expect(invokeCalls.filter(c => c.cmd === 'sort_playlist_tracks')).toHaveLength(0);
    });

    it('Save current order persists sort, clears banner, and Undo toast restores previous order', async () => {
        const invokeCalls: { cmd: string; args?: Record<string, unknown> }[] = [];
        const singlePlaylist = [
            { id: 1, name: 'Chill Vibes', track_count: 2, is_favorite: false, account_id: 1 },
        ];
        const tracksPage = {
            tracks: [
                { id: 301, position: 1, title: 'Chill Track 1', artist_name: 'Artist 1', album_name: 'Album 1', duration_ms: 180000 },
                { id: 302, position: 2, title: 'Chill Track 2', artist_name: 'Artist 2', album_name: 'Album 2', duration_ms: 200000 },
            ],
            total: 2,
            offset: 0,
            limit: 500,
            has_more: false,
        };
        const previousOrder = [
            { trackId: 301, newPosition: 0 },
            { trackId: 302, newPosition: 1 },
        ];
        mockInvoke((cmd, args) => {
            invokeCalls.push({ cmd, args });
            if (cmd === 'get_playlists') return singlePlaylist;
            if (cmd === 'get_local_playlist_tracks') return tracksPage;
            if (cmd === 'get_playlist_conflict_state') {
                return { playlist_id: 1, conflict_mode: 'editable', is_remote: false, requires_mode_choice: false, pending_reviews: [] };
            }
            if (cmd === 'sort_playlist_tracks') {
                return { playlistId: 1, trackCount: 2, previousOrder };
            }
            if (cmd === 'reorder_playlist_tracks') return null;
            return null;
        });

        const { toasts } = useToast();
        const wrapper = mount(PlaylistView);
        await flushPromises();
        const pl = wrapper.findAll('.group').find((el) => el.text().includes('Chill Vibes'));
        await pl!.trigger('click');
        await flushPromises();

        await wrapper.find('[data-testid="playlist-sort-duration"]').trigger('click');
        await flushPromises();
        expect(wrapper.find('[data-testid="playlist-sort-banner"]').exists()).toBe(true);

        await wrapper.find('[data-testid="playlist-sort-save-order"]').trigger('click');
        await flushPromises();

        expect(wrapper.find('[data-testid="playlist-sort-banner"]').exists()).toBe(false);
        const sortCall = invokeCalls.find(c => c.cmd === 'sort_playlist_tracks');
        expect(sortCall?.args).toEqual({
            playlistId: 1,
            sortBy: 'duration',
            direction: 'asc',
        });

        const undoAction = toasts.value[0]?.actions?.find(a => a.label === 'Undo');
        expect(undoAction).toBeDefined();
        await undoAction!.handler();
        await flushPromises();

        const reorderCall = invokeCalls.find(c => c.cmd === 'reorder_playlist_tracks');
        expect(reorderCall?.args).toEqual({
            playlistId: 1,
            positions: previousOrder,
        });
    });

    it('Shuffle requires confirmation before persisting and offers Undo toast after confirmation', async () => {
        const invokeCalls: { cmd: string; args?: Record<string, unknown> }[] = [];
        const singlePlaylist = [
            { id: 1, name: 'Chill Vibes', track_count: 2, is_favorite: false, account_id: 1 },
        ];
        const tracksPage = {
            tracks: [
                { id: 301, position: 1, title: 'Chill Track 1', artist_name: 'Artist 1', album_name: 'Album 1', duration_ms: 180000 },
                { id: 302, position: 2, title: 'Chill Track 2', artist_name: 'Artist 2', album_name: 'Album 2', duration_ms: 200000 },
            ],
            total: 2,
            offset: 0,
            limit: 500,
            has_more: false,
        };
        const previousOrder = [
            { trackId: 301, newPosition: 0 },
            { trackId: 302, newPosition: 1 },
        ];
        mockInvoke((cmd, args) => {
            invokeCalls.push({ cmd, args });
            if (cmd === 'get_playlists') return singlePlaylist;
            if (cmd === 'get_local_playlist_tracks') return tracksPage;
            if (cmd === 'get_playlist_conflict_state') {
                return { playlist_id: 1, conflict_mode: 'editable', is_remote: false, requires_mode_choice: false, pending_reviews: [] };
            }
            if (cmd === 'sort_playlist_tracks') {
                return { playlistId: 1, trackCount: 2, previousOrder };
            }
            if (cmd === 'reorder_playlist_tracks') return null;
            return null;
        });

        const { activeDialog, resolveDialog } = useDialog();
        const { toasts } = useToast();
        const wrapper = mount(PlaylistView);
        await flushPromises();
        const pl = wrapper.findAll('.group').find((el) => el.text().includes('Chill Vibes'));
        await pl!.trigger('click');
        await flushPromises();

        // Click shuffle header button -> cancel dialog -> no mutation.
        await wrapper.find('[data-testid="playlist-sort-shuffle"]').trigger('click');
        await flushPromises();
        expect(activeDialog.value?.kind).toBe('confirm');
        resolveDialog(null);
        await flushPromises();
        expect(invokeCalls.filter(c => c.cmd === 'sort_playlist_tracks')).toHaveLength(0);

        // Click shuffle again -> confirm dialog -> persists shuffle and shows Undo toast.
        await wrapper.find('[data-testid="playlist-sort-shuffle"]').trigger('click');
        await flushPromises();
        expect(activeDialog.value?.kind).toBe('confirm');
        resolveDialog('confirm');
        await flushPromises();

        const sortCalls = invokeCalls.filter(c => c.cmd === 'sort_playlist_tracks');
        expect(sortCalls).toHaveLength(1);
        expect(sortCalls[0].args).toEqual({
            playlistId: 1,
            sortBy: 'shuffle',
            direction: 'asc',
        });

        const undoAction = toasts.value[0]?.actions?.find(a => a.label === 'Undo');
        expect(undoAction).toBeDefined();
        await undoAction!.handler();
        await flushPromises();

        const reorderCall = invokeCalls.find(c => c.cmd === 'reorder_playlist_tracks');
        expect(reorderCall?.args).toEqual({
            playlistId: 1,
            positions: previousOrder,
        });
    });

    it('Smart playlists allow view-only sorting without showing Save current order', async () => {
        const smartPlaylists = [
            { id: 9, name: 'Smart Mix', track_count: 2, is_favorite: false, is_smart: true, account_id: 1 },
        ];
        const tracksPage = {
            tracks: [
                { id: 301, position: 1, title: 'Chill Track 1', artist_name: 'Artist 1', album_name: 'Album 1', duration_ms: 180000 },
                { id: 302, position: 2, title: 'Chill Track 2', artist_name: 'Artist 2', album_name: 'Album 2', duration_ms: 200000 },
            ],
            total: 2,
            offset: 0,
            limit: 500,
            has_more: false,
        };
        mockInvoke((cmd) => {
            if (cmd === 'get_playlists') return smartPlaylists;
            if (cmd === 'get_local_playlist_tracks') return tracksPage;
            return null;
        });

        const wrapper = mount(PlaylistView);
        await flushPromises();
        const pl = wrapper.findAll('.group').find((el) => el.text().includes('Smart Mix'));
        await pl!.trigger('click');
        await flushPromises();

        await wrapper.find('[data-testid="playlist-sort-title"]').trigger('click');
        await flushPromises();

        expect(wrapper.find('[data-testid="playlist-sort-banner"]').exists()).toBe(true);
        expect(wrapper.find('[data-testid="playlist-sort-reset-order"]').exists()).toBe(true);
        expect(wrapper.find('[data-testid="playlist-sort-save-order"]').exists()).toBe(false);
    });
});
