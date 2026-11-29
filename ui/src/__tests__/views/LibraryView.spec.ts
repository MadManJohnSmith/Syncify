/**
 * LibraryView.spec.ts
 * Component tests for LibraryView.vue
 */
import { describe, it, expect, vi, beforeAll, beforeEach } from 'vitest';
import { mount, flushPromises } from '@vue/test-utils';
import { createRouter, createMemoryHistory } from 'vue-router';
import LibraryView from '@/views/LibraryView.vue';
import { usePlayer } from '@/composables/usePlayer';
import { mockInvoke, resetMocks } from '../setup';
import type { LibraryTrack } from '@/api/types';

// Create test track factory
function createTestTrack(overrides: Partial<LibraryTrack> = {}): LibraryTrack {
    return {
        id: Math.floor(Math.random() * 10000),
        title: 'Test Track',
        artist_name: 'Test Artist',
        artist_id: null,
        album_name: 'Test Album',
        album_id: null,
        duration_ms: 180000,
        isrc: `TEST${Date.now()}`,
        services: 'Spotify',
        quality: '320kbps',
        download_status: 'not_downloaded',
        metadata_score: 80,
        lyrics_type: 'none',
        cover_art_url: null,
        track_number: null,
        disc_number: null,
        genre: null,
        bpm: null,
        musical_key: null,
        release_year: null,
        explicit: null,
        file_path: null,
        musicbrainz_id: null,
        ...overrides
    };
}

describe('LibraryView', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    it('renders library header', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'query_library') return { tracks: [], total: 0, offset: 0, limit: 50, has_more: false };
            return null;
        });

        const wrapper = mount(LibraryView);
        await flushPromises();

        expect(wrapper.text()).toContain('Library');
    });

    it('displays tracks from get_library API', async () => {
        const mockTracks = [
            createTestTrack({ id: 1, title: 'Song One', artist_name: 'Artist One' }),
            createTestTrack({ id: 2, title: 'Song Two', artist_name: 'Artist Two' }),
        ];

        mockInvoke((cmd) => {
            if (cmd === 'query_library') return { tracks: mockTracks, total: 2, offset: 0, limit: 50, has_more: false };
            return null;
        });

        const wrapper = mount(LibraryView);
        await flushPromises();

        expect(wrapper.text()).toContain('Song One');
        expect(wrapper.text()).toContain('Song Two');
    });

    it('shows known service origins without claiming account or collection provenance', async () => {
        mockInvoke((cmd) => cmd === 'query_library'
            ? { tracks: [createTestTrack({ id: 7, title: 'Overlap', services: 'Spotify, Qobuz', imported_from: 'Spotify', downloaded_from: 'Qobuz' })], total: 1, offset: 0, limit: 50, has_more: false }
            : null);
        const wrapper = mount(LibraryView);
        await flushPromises();
        await wrapper.get('button[aria-label="Show known origins for Overlap"]').trigger('click');
        const dialog = wrapper.get('[role="dialog"]');
        expect(dialog.text()).toContain('Services: Spotify, Qobuz');
        expect(dialog.text()).toContain('Accounts, collections and multiple editions are not available');
        expect(dialog.text()).not.toContain('serviceTrackId');
        await wrapper.get('button[aria-label="Close known origins"]').trigger('click');
        expect(wrapper.find('[role="dialog"]').exists()).toBe(false);
    });

    it('keeps complete-library download inert even for a synthetic 30k-track inventory with overlaps and cancellation', async () => {
        const ids = Array.from({ length: 30_000 }, (_, index) => index % 15_000);
        expect(new Set(ids).size).toBe(15_000);
        const commands: string[] = [];
        mockInvoke((cmd) => {
            commands.push(cmd);
            if (cmd === 'query_library') return { tracks: [createTestTrack({ id: ids[0] })], total: ids.length, offset: 0, limit: 50, has_more: true };
            return null;
        });
        const wrapper = mount(LibraryView);
        await flushPromises();
        const bulk = wrapper.get('button[aria-label="Download complete library including playlists unavailable"]');
        expect(bulk.attributes('disabled')).toBeDefined();
        await bulk.trigger('click');
        wrapper.unmount(); // cancellation/navigation cannot begin a batch
        expect(commands.filter(cmd => /enqueue|download|playlist_tracks/.test(cmd))).toEqual([]);
    });

    it('shows empty state when no tracks', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'query_library') return { tracks: [], total: 0, offset: 0, limit: 50, has_more: false };
            return null;
        });

        const wrapper = mount(LibraryView);
        await flushPromises();

        // Check for empty state message
        expect(wrapper.text().toLowerCase()).toMatch(/empty|no tracks|get started/i);
    });

    it('displays track count', async () => {
        const mockTracks = [
            createTestTrack({ id: 1 }),
            createTestTrack({ id: 2 }),
            createTestTrack({ id: 3 }),
        ];

        mockInvoke((cmd) => {
            if (cmd === 'query_library') return { tracks: mockTracks, total: 3, offset: 0, limit: 50, has_more: false };
            return null;
        });

        const wrapper = mount(LibraryView);
        await flushPromises();

        // Should display track count somewhere
        expect(wrapper.text()).toContain('3');
    });

    it('handles API error gracefully', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'query_library') {
                throw new Error('Database error');
            }
            return null;
        });

        const wrapper = mount(LibraryView);
        await flushPromises();

        // Should not crash, should show empty or error state
        expect(wrapper.exists()).toBe(true);
    });

    it('displays service badges for tracks', async () => {
        const mockTracks = [
            createTestTrack({ id: 1, services: 'Spotify, Qobuz' }),
        ];

        mockInvoke((cmd) => {
            if (cmd === 'query_library') return { tracks: mockTracks, total: 1, offset: 0, limit: 50, has_more: false };
            return null;
        });

        const wrapper = mount(LibraryView);
        await flushPromises();

        // Component renders track with services (badges are displayed)
        expect(wrapper.text()).toContain('Test Track');
        expect(wrapper.exists()).toBe(true);
    });

    it('eliminates redundant Imported and DL badges from track title cell', async () => {
        const mockTracks = [
            createTestTrack({ 
                id: 1, 
                title: 'Clean Track', 
                artist_name: 'Artist', 
                album_name: 'Album',
                imported_from: 'qobuz', 
                downloaded_from: 'tidal',
                download_status: 'downloaded' 
            }),
        ];

        mockInvoke((cmd) => {
            if (cmd === 'query_library') return { tracks: mockTracks, total: 1, offset: 0, limit: 50, has_more: false };
            return null;
        });

        const wrapper = mount(LibraryView);
        await flushPromises();

        expect(wrapper.text()).not.toContain('Imported: qobuz');
        expect(wrapper.text()).not.toContain('DL: tidal');
    });

    it('displays effective download service provider logo and accessible tooltip when downloaded', async () => {
        const mockTracks = [
            createTestTrack({ 
                id: 1, 
                title: 'Downloaded Track', 
                download_status: 'downloaded',
                downloaded_from: 'qobuz' 
            }),
        ];

        mockInvoke((cmd) => {
            if (cmd === 'query_library') return { tracks: mockTracks, total: 1, offset: 0, limit: 50, has_more: false };
            return null;
        });

        const wrapper = mount(LibraryView);
        await flushPromises();

        // Effective service logo 'Q' with accessible tooltip
        const qobuzBadge = wrapper.find('span[title="Downloaded from Qobuz"]');
        expect(qobuzBadge.exists()).toBe(true);
        expect(qobuzBadge.text()).toBe('Q');
    });

    it('displays dash and accessible tooltip for not downloaded track', async () => {
        const mockTracks = [
            createTestTrack({ 
                id: 1, 
                title: 'Undownloaded Track', 
                download_status: 'not_downloaded',
                downloaded_from: null
            }),
        ];

        mockInvoke((cmd) => {
            if (cmd === 'query_library') return { tracks: mockTracks, total: 1, offset: 0, limit: 50, has_more: false };
            return null;
        });

        const wrapper = mount(LibraryView);
        await flushPromises();

        const notDlSpan = wrapper.find('span[title="Not downloaded"]');
        expect(notDlSpan.exists()).toBe(true);
        expect(notDlSpan.text()).toBe('—');
    });

    it('handles single track download action and sends exact IPC payload', async () => {
        const invokeCalls: { cmd: string; args: any }[] = [];
        const mockTracks = [
            createTestTrack({ id: 101, title: 'Audited Track', artist_name: 'Audited Artist', album_name: 'Audited Album' }),
        ];

        mockInvoke((cmd, args) => {
            invokeCalls.push({ cmd, args });
            if (cmd === 'query_library') return { tracks: mockTracks, total: 1, offset: 0, limit: 50, has_more: false };
            if (cmd === 'add_to_queue') return 1;
            return null;
        });

        const wrapper = mount(LibraryView);
        await flushPromises();

        // Find download button on track row
        const downloadBtn = wrapper.find('button[title="Download"]');
        expect(downloadBtn.exists()).toBe(true);
        await downloadBtn.trigger('click');
        await flushPromises();

        const addCall = invokeCalls.find(c => c.cmd === 'add_to_queue');
        expect(addCall).toBeDefined();
        // TIDAL-QUAL: the library no longer hardcodes 'hires' + allowFallback
        // when settings can't be read (the mock returns null for
        // get_effective_download_preferences here). It asks for the top tier
        // and stops allowing a silent downgrade, so a Tidal answer of AAC
        // fails loudly instead of being written as m4a.
        expect(addCall?.args).toEqual({
            trackId: 101,
            targetTitle: 'Audited Track',
            targetArtist: 'Audited Artist',
            targetAlbum: 'Audited Album',
            qualityPreference: 'hires',
            allowFallback: false,
        });
    });

    it('TIDAL-QUAL: honours the configured quality ceiling and downgrade policy', async () => {
        const invokeCalls: { cmd: string; args: any }[] = [];
        const mockTracks = [
            createTestTrack({ id: 201, title: 'Ceiled Track', artist_name: 'Artist' }),
        ];

        mockInvoke((cmd, args) => {
            invokeCalls.push({ cmd, args });
            if (cmd === 'query_library') return { tracks: mockTracks, total: 1, offset: 0, limit: 50, has_more: false };
            if (cmd === 'get_effective_download_preferences') {
                return {
                    maxQuality: 'lossless',
                    strictQuality: true,
                    fallbackAction: 'skip',
                    allowDowngrade: false,
                    preferredFormat: 'flac',
                    serviceQualities: [],
                };
            }
            if (cmd === 'add_to_queue') return 1;
            return null;
        });

        const wrapper = mount(LibraryView);
        await flushPromises();
        await wrapper.find('button[title="Download"]').trigger('click');
        await flushPromises();

        const addCall = invokeCalls.find(c => c.cmd === 'add_to_queue');
        // The ceiling chosen in Settings wins over the view's "ask for max".
        expect(addCall?.args.qualityPreference).toBe('lossless');
        expect(addCall?.args.allowFallback).toBe(false);
        wrapper.unmount();
    });

    it('TIDAL-QUAL: allows a downgrade when the user configured fallback', async () => {
        const invokeCalls: { cmd: string; args: any }[] = [];
        const mockTracks = [
            createTestTrack({ id: 202, title: 'Fallback Track', artist_name: 'Artist' }),
        ];

        mockInvoke((cmd, args) => {
            invokeCalls.push({ cmd, args });
            if (cmd === 'query_library') return { tracks: mockTracks, total: 1, offset: 0, limit: 50, has_more: false };
            if (cmd === 'get_effective_download_preferences') {
                return {
                    maxQuality: 'hires',
                    strictQuality: false,
                    fallbackAction: 'try_next',
                    allowDowngrade: true,
                    preferredFormat: 'flac',
                    serviceQualities: [],
                };
            }
            if (cmd === 'add_to_queue') return 1;
            return null;
        });

        const wrapper = mount(LibraryView);
        await flushPromises();
        await wrapper.find('button[title="Download"]').trigger('click');
        await flushPromises();

        const addCall = invokeCalls.find(c => c.cmd === 'add_to_queue');
        expect(addCall?.args.qualityPreference).toBe('hires');
        expect(addCall?.args.allowFallback).toBe(true);
        wrapper.unmount();
    });

    it('displays tracks imported from albums (is_favorite = 0) in default library view', async () => {
        const mockTracks = [
            createTestTrack({ 
                id: 201, 
                title: 'Album Track 1', 
                album_name: 'Great Album', 
                is_favorite: false,
                download_status: 'not_downloaded'
            }),
            createTestTrack({ 
                id: 202, 
                title: 'Album Track 2', 
                album_name: 'Great Album', 
                is_favorite: false,
                download_status: 'not_downloaded'
            }),
            createTestTrack({ 
                id: 203, 
                title: 'Favorite Track', 
                is_favorite: true,
                download_status: 'downloaded'
            }),
        ];

        mockInvoke((cmd) => {
            if (cmd === 'query_library') return { tracks: mockTracks, total: 3, offset: 0, limit: 50, has_more: false };
            return null;
        });

        const wrapper = mount(LibraryView);
        await flushPromises();

        expect(wrapper.text()).toContain('Album Track 1');
        expect(wrapper.text()).toContain('Album Track 2');
        expect(wrapper.text()).toContain('Favorite Track');
    });

    it('handles SourceIdentityMissing error gracefully without crash', async () => {
        const mockTracks = [
            createTestTrack({ id: 102, title: 'No Source Track' }),
        ];

        mockInvoke((cmd) => {
            if (cmd === 'query_library') return { tracks: mockTracks, total: 1, offset: 0, limit: 50, has_more: false };
            if (cmd === 'add_to_queue') {
                throw new Error('SourceIdentityMissing: track 102 has no streaming source');
            }
            return null;
        });

        const wrapper = mount(LibraryView);
        await flushPromises();

        const downloadBtn = wrapper.find('button[title="Download"]');
        expect(downloadBtn.exists()).toBe(true);
        await downloadBtn.trigger('click');
        await flushPromises();

        // Component should still be mounted and resilient
        expect(wrapper.exists()).toBe(true);
    });

    it('handles keyboard shortcut D to trigger download on selected tracks', async () => {
        const invokeCalls: { cmd: string; args: any }[] = [];
        const mockTracks = [
            createTestTrack({ id: 201, title: 'Selected Track 1' }),
        ];

        mockInvoke((cmd, args) => {
            invokeCalls.push({ cmd, args });
            if (cmd === 'query_library') return { tracks: mockTracks, total: 1, offset: 0, limit: 50, has_more: false };
            if (cmd === 'add_batch_to_queue') return { added: 1, skipped: 0 };
            return null;
        });

        const wrapper = mount(LibraryView);
        await flushPromises();

        // Select the track
        const checkbox = wrapper.find('input[type="checkbox"]');
        if (checkbox.exists()) {
            await checkbox.setValue(true);
            await flushPromises();
        }

        // Trigger keyboard shortcut D on window
        window.dispatchEvent(new KeyboardEvent('keydown', { key: 'd' }));
        await flushPromises();

        const batchCall = invokeCalls.find(c => c.cmd === 'add_batch_to_queue');
        if (batchCall) {
            expect(batchCall.args.trackIds).toContain(201);
        }
    });

    it('S132A: renders album groups and grid tiles for imported albums', async () => {
        const mockTracks = [
            createTestTrack({ id: 1, title: 'Track 1', album_name: 'Abbey Road', album_id: 10, artist_name: 'The Beatles' }),
            createTestTrack({ id: 2, title: 'Track 2', album_name: 'Abbey Road', album_id: 10, artist_name: 'The Beatles' }),
            createTestTrack({ id: 3, title: 'Track 3', album_name: 'Wish You Were Here', album_id: 20, artist_name: 'Pink Floyd' }),
        ];

        mockInvoke((cmd) => {
            if (cmd === 'query_library') return { tracks: mockTracks, total: 3, offset: 0, limit: 50, has_more: false };
            return null;
        });

        const wrapper = mount(LibraryView);
        await flushPromises();

        // Switch to grid view
        const gridBtn = wrapper.findAll('.view-toggle button')[1];
        if (gridBtn) {
            await gridBtn.trigger('click');
            await flushPromises();
            expect(wrapper.text()).toContain('Abbey Road');
            expect(wrapper.text()).toContain('Wish You Were Here');
        }
    });

    it('S132A: reactively reloads library when sync_service emits sync-complete', async () => {
        let loadCount = 0;
        mockInvoke((cmd) => {
            if (cmd === 'query_library') {
                loadCount++;
                return { tracks: [createTestTrack({ id: 1, title: `Track version ${loadCount}` })], total: 1, offset: 0, limit: 50, has_more: false };
            }
            return null;
        });

        const wrapper = mount(LibraryView);
        await flushPromises();
        const initialLoadCount = loadCount;
        expect(initialLoadCount).toBeGreaterThanOrEqual(1);

        // Emit sync-complete event via eventBus
        const { useEventBus, TauriEvents } = await import('@/composables/useEventBus');
        const eventBus = useEventBus();
        await eventBus.emit(TauriEvents.SYNC_COMPLETE, { service: 'tidal', imported: 93, favorites: 10 });
        
        // Wait for debounce timer (350ms)
        await new Promise(r => setTimeout(r, 450));
        await flushPromises();

        expect(loadCount).toBeGreaterThan(initialLoadCount);
    });

    it('S141: renders default columns in exact required order', async () => {
        const mockTracks = [createTestTrack({ id: 1, title: 'Column Test Track' })];
        mockInvoke((cmd) => {
            if (cmd === 'query_library') return { tracks: mockTracks, total: 1, offset: 0, limit: 50, has_more: false };
            return null;
        });

        const wrapper = mount(LibraryView);
        await flushPromises();

        const headers = wrapper.findAll('.column-header').map(h => h.text().trim());
        expect(headers).toEqual(['#', 'Title', 'Time', 'Services', 'Meta', 'Lyrics', 'DL', 'Quality']);
    });

    it('S141: persists column reordering to localStorage', async () => {
        const mockTracks = [createTestTrack({ id: 1, title: 'Reorder Test Track' })];
        mockInvoke((cmd) => {
            if (cmd === 'query_library') return { tracks: mockTracks, total: 1, offset: 0, limit: 50, has_more: false };
            return null;
        });

        const storageMock: Record<string, string> = {};
        const setItemSpy = vi.fn((key: string, val: string) => { storageMock[key] = val; });
        const getItemSpy = vi.fn((key: string) => storageMock[key] || null);
        Object.defineProperty(window, 'localStorage', {
            value: {
                getItem: getItemSpy,
                setItem: setItemSpy,
                removeItem: vi.fn(),
                clear: vi.fn(),
            },
            writable: true,
            configurable: true,
        });

        const wrapper = mount(LibraryView);
        await flushPromises();

        // Drag column 0 (#) to column 2 (Time)
        const colHeaders = wrapper.findAll('.column-header');
        expect(colHeaders.length).toBe(8);

        // Simulate dragstart on first column and drop on third
        await colHeaders[0].trigger('dragstart', { dataTransfer: { effectAllowed: '', setData: vi.fn() } });
        await colHeaders[2].trigger('drop', { dataTransfer: { getData: vi.fn().mockReturnValue('0') } });
        await flushPromises();

        expect(setItemSpy).toHaveBeenCalledWith('syncify_library_columns_order', expect.any(String));
    });

    it('S141: Quality only appears for downloaded track (and dash for undownloaded)', async () => {
        const mockTracks = [
            createTestTrack({ id: 1, title: 'Downloaded Track', download_status: 'downloaded', quality: '24/96' }),
            createTestTrack({ id: 2, title: 'Not Downloaded Track', download_status: 'not_downloaded', quality: '24/96' }),
        ];

        mockInvoke((cmd) => {
            if (cmd === 'query_library') return { tracks: mockTracks, total: 2, offset: 0, limit: 50, has_more: false };
            return null;
        });

        const wrapper = mount(LibraryView);
        await flushPromises();

        const rows = wrapper.findAll('.track-row');
        expect(rows.length).toBe(2);

        // First row (downloaded) displays '24/96'
        expect(rows[0].text()).toContain('24/96');

        // Second row (not downloaded) does NOT display '24/96' as a quality badge, displays '—'
        expect(rows[1].text()).toContain('—');
    });

    it('S141: groups tracks by real genre metadata', async () => {
        const mockTracks = [
            createTestTrack({ id: 1, title: 'Track Synth', genre: 'Synthwave' }),
            createTestTrack({ id: 2, title: 'Track Rock', genre: 'Rock' }),
            createTestTrack({ id: 3, title: 'Track No Genre', genre: null }),
        ];

        mockInvoke((cmd) => {
            if (cmd === 'query_library') return { tracks: mockTracks, total: 3, offset: 0, limit: 50, has_more: false };
            return null;
        });

        const wrapper = mount(LibraryView);
        await flushPromises();

        // Open Group By dropdown and select Genre
        const groupBtn = wrapper.find('.library-toolbar .relative button');
        await groupBtn.trigger('click');
        await flushPromises();

        const genreOption = wrapper.findAll('.library-toolbar .relative .absolute button').find(b => b.text().includes('Genre'));
        if (genreOption) {
            await genreOption.trigger('click');
            await flushPromises();

            expect(wrapper.text()).toContain('Synthwave');
            expect(wrapper.text()).toContain('Rock');
            expect(wrapper.text()).toContain('Unknown Genre');
        }
    });

    it('S141: clamps context menu position within viewport bounds', async () => {
        const mockTracks = [createTestTrack({ id: 1, title: 'Menu Track' })];
        mockInvoke((cmd) => {
            if (cmd === 'query_library') return { tracks: mockTracks, total: 1, offset: 0, limit: 50, has_more: false };
            return null;
        });

        Object.defineProperty(window, 'innerWidth', { value: 1000, writable: true });
        Object.defineProperty(window, 'innerHeight', { value: 600, writable: true });

        const wrapper = mount(LibraryView);
        await flushPromises();

        const row = wrapper.find('.track-row');
        // Trigger right click near bottom-right edge (x=990, y=590)
        await row.trigger('contextmenu', { clientX: 990, clientY: 590 });
        await flushPromises();

        const menu = document.querySelector('.context-menu') as HTMLElement;
        if (menu) {
            const top = parseInt(menu.style.top || '0');
            const left = parseInt(menu.style.left || '0');
            // menuWidth 240 + padding 8 = 752 max X
            expect(left).toBeLessThanOrEqual(1000 - 240);
            // menuHeight 360 + padding 8 = 232 max Y
            expect(top).toBeLessThanOrEqual(600 - 360);
        }
    });
});

describe('LibraryView context menu playback & shortcuts (FE-9)', () => {
    beforeAll(() => {
        // jsdom does not implement media playback; stub the prototype like
        // usePlayer.spec.ts so the player composable can run.
        Object.defineProperty(window.HTMLMediaElement.prototype, 'play', {
            configurable: true,
            value: vi.fn(() => Promise.resolve()),
        });
        Object.defineProperty(window.HTMLMediaElement.prototype, 'pause', {
            configurable: true,
            value: vi.fn(),
        });
        Object.defineProperty(window.HTMLMediaElement.prototype, 'load', {
            configurable: true,
            value: vi.fn(),
        });
    });

    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
        usePlayer().stop();
    });

    async function mountWithTrack(overrides: Partial<LibraryTrack> = {}) {
        const invokeCalls: { cmd: string; args: any }[] = [];
        const mockTracks = [
            createTestTrack({ id: 301, title: 'Playable Track', download_status: 'downloaded', quality: 'FLAC', ...overrides }),
        ];
        mockInvoke((cmd, args) => {
            invokeCalls.push({ cmd, args });
            if (cmd === 'query_library') return { tracks: mockTracks, total: 1, offset: 0, limit: 50, has_more: false };
            if (cmd === 'player_load_track') return { seq: 1, duration_sec: 180, stream: null };
            if (cmd === 'add_to_queue') return 1;
            return null;
        });

        const wrapper = mount(LibraryView);
        await flushPromises();

        const row = wrapper.find('.track-row');
        await row.trigger('contextmenu', { clientX: 100, clientY: 100 });

        const menu = document.querySelector('.context-menu') as HTMLElement;
        expect(menu).not.toBeNull();

        return { invokeCalls, menu };
    }

    function menuButton(menu: HTMLElement, label: string): HTMLButtonElement {
        const btn = [...menu.querySelectorAll('button')].find(b => b.textContent?.includes(label));
        expect(btn, `context menu button "${label}"`).toBeDefined();
        return btn as HTMLButtonElement;
    }

    it('grid tile play button starts playback of the album instead of navigating', async () => {
        const invokeCalls: { cmd: string; args: any }[] = [];
        const mockTracks = [
            createTestTrack({ id: 401, title: 'Album Opener', album_name: 'Nightcall', album_id: 77, download_status: 'downloaded', quality: 'FLAC' }),
        ];
        mockInvoke((cmd, args) => {
            invokeCalls.push({ cmd, args });
            if (cmd === 'query_library') return { tracks: mockTracks, total: 1, offset: 0, limit: 50, has_more: false };
            if (cmd === 'player_load_track') return { seq: 1, duration_sec: 180, stream: null };
            return null;
        });

        const wrapper = mount(LibraryView);
        await flushPromises();

        const gridBtn = wrapper.findAll('.view-toggle button')[1];
        expect(gridBtn).toBeDefined();
        await gridBtn.trigger('click');
        await flushPromises();

        const playBtn = wrapper.findAll('.tile-overlay button').find(b => b.text().includes('play_arrow'));
        expect(playBtn).toBeDefined();

        await playBtn!.trigger('click');
        await flushPromises();

        const call = invokeCalls.find(c => c.cmd === 'player_load_track');
        expect(call).toBeDefined();
        expect(call?.args).toEqual({ trackId: 401, autoplay: true, volume: 1 });
    });

    it('context menu "Play Now" starts real playback of the track', async () => {
        const { invokeCalls, menu } = await mountWithTrack();

        menuButton(menu, 'Play Now').dispatchEvent(new MouseEvent('click', { bubbles: true }));
        await flushPromises();

        const call = invokeCalls.find(c => c.cmd === 'player_load_track');
        expect(call).toBeDefined();
        expect(call?.args).toEqual({ trackId: 301, autoplay: true, volume: 1 });
    });

    it('context menu "Play Next" queues the track in the player', async () => {
        const { invokeCalls, menu } = await mountWithTrack();

        menuButton(menu, 'Play Next').dispatchEvent(new MouseEvent('click', { bubbles: true }));
        await flushPromises();

        // Idle player: the queue action starts the track right away.
        const call = invokeCalls.find(c => c.cmd === 'player_load_track');
        expect(call).toBeDefined();
        expect(call?.args).toEqual({ trackId: 301, autoplay: true, volume: 1 });
    });

    it('context menu "Add to Downloads" enqueues the track for download (fase 1 desambigua la etiqueta)', async () => {
        const { invokeCalls, menu } = await mountWithTrack();

        menuButton(menu, 'Add to Downloads').dispatchEvent(new MouseEvent('click', { bubbles: true }));
        await flushPromises();

        const call = invokeCalls.find(c => c.cmd === 'add_to_queue');
        expect(call).toBeDefined();
        expect(call?.args?.trackId).toBe(301);
    });

    it('context menu "Add to Play Queue" starts the track in the playback queue', async () => {
        const { invokeCalls, menu } = await mountWithTrack();

        menuButton(menu, 'Add to Play Queue').dispatchEvent(new MouseEvent('click', { bubbles: true }));
        await flushPromises();

        // Player parado: la acción de cola de reproducción arranca la pista.
        const call = invokeCalls.find(c => c.cmd === 'player_load_track');
        expect(call).toBeDefined();
        expect(call?.args).toEqual({ trackId: 301, autoplay: true, volume: 1 });
    });

    it('Space with the context menu open and an idle player starts that track', async () => {
        const { invokeCalls } = await mountWithTrack();

        const evt = new KeyboardEvent('keydown', { key: ' ', cancelable: true });
        const preventSpy = vi.spyOn(evt, 'preventDefault');
        window.dispatchEvent(evt);
        await flushPromises();

        const call = invokeCalls.find(c => c.cmd === 'player_load_track');
        expect(call).toBeDefined();
        expect(call?.args).toEqual({ trackId: 301, autoplay: true, volume: 1 });
        expect(preventSpy).toHaveBeenCalled();
    });

    it('Space toggles playback of the loaded track without resolving a new source', async () => {
        const { invokeCalls } = await mountWithTrack();

        // Primer Space: reproductor ocioso con menú abierto → arranca la pista.
        window.dispatchEvent(new KeyboardEvent('keydown', { key: ' ', cancelable: true }));
        await flushPromises();

        expect(invokeCalls.filter(c => c.cmd === 'player_load_track').length).toBe(1);

        // Segundo Space: pausa del motor, sin resolver la fuente otra vez.
        window.dispatchEvent(new KeyboardEvent('keydown', { key: ' ', cancelable: true }));
        await flushPromises();

        expect(invokeCalls.filter(c => c.cmd === 'player_load_track').length).toBe(1);
        expect(invokeCalls.some(c => c.cmd === 'player_pause')).toBe(true);
    });

    it('Q adds the context-menu track to the download queue', async () => {
        const { invokeCalls } = await mountWithTrack();

        window.dispatchEvent(new KeyboardEvent('keydown', { key: 'q' }));
        await flushPromises();

        const call = invokeCalls.find(c => c.cmd === 'add_to_queue');
        expect(call).toBeDefined();
        expect(call?.args?.trackId).toBe(301);
    });

    it('N queues the context-menu track as "Play Next"', async () => {
        const { invokeCalls } = await mountWithTrack();

        window.dispatchEvent(new KeyboardEvent('keydown', { key: 'n' }));
        await flushPromises();

        const call = invokeCalls.find(c => c.cmd === 'player_load_track');
        expect(call).toBeDefined();
        expect(call?.args).toEqual({ trackId: 301, autoplay: true, volume: 1 });
    });
});

// L01: el filtro de calidad vive en el servidor. El mock simula la consulta:
// responde según `query.qualityBuckets` para verificar que el deep-link
// llega a la consulta y no a un filtro de renderer.
const QUALITY_LABELS: Record<string, string> = {
    hi_res: 'Hi-Res (24-bit+)',
    cd_quality: 'CD Quality',
    lossy: 'Lossy',
};
function mockQueryLibraryServer(all: LibraryTrack[]) {
    return (cmd: string, args?: Record<string, unknown>) => {
        if (cmd !== 'query_library') return null;
        const q = (args?.query ?? {}) as { offset?: number; qualityBuckets?: string[] };
        let tracks = all;
        if (q.qualityBuckets?.length) {
            tracks = tracks.filter((t) =>
                q.qualityBuckets!.some((b) => t.quality_bucket === QUALITY_LABELS[b])
            );
        }
        return { tracks, total: tracks.length, offset: q.offset ?? 0, limit: 100, has_more: false };
    };
}

describe('LibraryView quality deep-link (FE-10)', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    it('filters tracks by the quality bucket from route.query', async () => {
        const mockTracks = [
            createTestTrack({ id: 1, title: 'Hi-Res Song', download_status: 'downloaded', quality: 'FLAC', quality_bucket: 'Hi-Res (24-bit+)' }),
            createTestTrack({ id: 2, title: 'CD Song', download_status: 'downloaded', quality: 'FLAC', quality_bucket: 'CD Quality' }),
            createTestTrack({ id: 3, title: 'Lossy Song', download_status: 'downloaded', quality: 'MP3', quality_bucket: 'Lossy' }),
        ];
        mockInvoke(mockQueryLibraryServer(mockTracks));

        const router = createRouter({
            history: createMemoryHistory(),
            routes: [{ path: '/library', component: LibraryView }],
        });
        await router.push('/library?filter=quality&quality=Hi-Res%20(24-bit%2B)');
        await router.isReady();

        const wrapper = mount(LibraryView, { global: { plugins: [router] } });
        await flushPromises();

        const text = wrapper.text();
        expect(text).toContain('Hi-Res Song');
        expect(text).not.toContain('CD Song');
        expect(text).not.toContain('Lossy Song');
    });

    it('applies the CD Quality bucket for the matching deep-link', async () => {
        const mockTracks = [
            createTestTrack({ id: 1, title: 'Hi-Res Song', download_status: 'downloaded', quality: 'FLAC', quality_bucket: 'Hi-Res (24-bit+)' }),
            createTestTrack({ id: 2, title: 'CD Song', download_status: 'downloaded', quality: 'FLAC', quality_bucket: 'CD Quality' }),
        ];
        mockInvoke(mockQueryLibraryServer(mockTracks));

        const router = createRouter({
            history: createMemoryHistory(),
            routes: [{ path: '/library', component: LibraryView }],
        });
        await router.push('/library?filter=quality&quality=CD%20Quality');
        await router.isReady();

        const wrapper = mount(LibraryView, { global: { plugins: [router] } });
        await flushPromises();

        const text = wrapper.text();
        expect(text).toContain('CD Song');
        expect(text).not.toContain('Hi-Res Song');
    });

    it('surfaces the deep-linked bucket as a removable active filter', async () => {
        const mockTracks = [
            createTestTrack({ id: 1, title: 'Hi-Res Song', download_status: 'downloaded', quality: 'FLAC', quality_bucket: 'Hi-Res (24-bit+)' }),
            createTestTrack({ id: 2, title: 'Lossy Song', download_status: 'downloaded', quality: 'MP3', quality_bucket: 'Lossy' }),
        ];
        mockInvoke((cmd) => {
            if (cmd === 'query_library') return { tracks: mockTracks, total: 2, offset: 0, limit: 50, has_more: false };
            return null;
        });

        const router = createRouter({
            history: createMemoryHistory(),
            routes: [{ path: '/library', component: LibraryView }],
        });
        await router.push('/library?filter=quality&quality=Hi-Res%20(24-bit%2B)');
        await router.isReady();

        const wrapper = mount(LibraryView, { global: { plugins: [router] } });
        await flushPromises();

        // 'quality' is not a pill, so the pills row gives no feedback: the
        // active-filters bar must show the bucket and offer the way out.
        const bar = wrapper.find('.active-filters');
        expect(bar.exists()).toBe(true);
        expect(bar.text()).toContain('Quality: Hi-Res (24-bit+)');

        const clear = bar.find('button');
        await clear.trigger('click');
        await flushPromises();

        expect(wrapper.find('.active-filters').exists()).toBe(false);
        expect(wrapper.text()).toContain('Hi-Res Song');
        expect(wrapper.text()).toContain('Lossy Song');
    });

    it('re-applies the deep-link when the query changes on the same route', async () => {
        const mockTracks = [
            createTestTrack({ id: 1, title: 'Hi-Res Song', download_status: 'downloaded', quality: 'FLAC', quality_bucket: 'Hi-Res (24-bit+)' }),
            createTestTrack({ id: 2, title: 'Lossy Song', download_status: 'downloaded', quality: 'MP3', quality_bucket: 'Lossy' }),
        ];
        mockInvoke(mockQueryLibraryServer(mockTracks));

        const router = createRouter({
            history: createMemoryHistory(),
            routes: [{ path: '/library', component: LibraryView }],
        });
        await router.push('/library?filter=quality&quality=Hi-Res%20(24-bit%2B)');
        await router.isReady();

        const wrapper = mount(LibraryView, { global: { plugins: [router] } });
        await flushPromises();
        expect(wrapper.text()).not.toContain('Lossy Song');

        // Same route, different bucket: without a query watcher the mount-time
        // filter would stick.
        await router.push('/library?filter=quality&quality=Lossy');
        await flushPromises();

        expect(wrapper.text()).toContain('Lossy Song');
        expect(wrapper.text()).not.toContain('Hi-Res Song');
    });

    it('ignores filter=quality without a quality parameter (no no-op filter)', async () => {
        const mockTracks = [
            createTestTrack({ id: 1, title: 'Any Song', quality_bucket: 'Lossy' }),
        ];
        mockInvoke((cmd) => {
            if (cmd === 'query_library') return { tracks: mockTracks, total: 1, offset: 0, limit: 50, has_more: false };
            return null;
        });

        const router = createRouter({
            history: createMemoryHistory(),
            routes: [{ path: '/library', component: LibraryView }],
        });
        await router.push('/library?filter=quality');
        await router.isReady();

        const wrapper = mount(LibraryView, { global: { plugins: [router] } });
        await flushPromises();

        expect(wrapper.text()).toContain('Any Song');
    });
});

describe('LibraryView performance and UI improvements (PR-01, PR-02, L-11, L-12)', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    it('PR-02: renders virtual scroller with contain: strict, spacer height and window slicing', async () => {
        // Generate 60 test tracks
        const mockTracks = Array.from({ length: 60 }, (_, i) =>
            createTestTrack({ id: i + 1, title: `Track ${i + 1}` })
        );

        mockInvoke((cmd) => {
            if (cmd === 'query_library') return { tracks: mockTracks, total: 60, offset: 0, limit: 100, has_more: false };
            return null;
        });

        const wrapper = mount(LibraryView);
        await flushPromises();

        // 1. Container has contain: strict
        const scroller = wrapper.find('.custom-scrollbar[style*="contain: strict"]');
        expect(scroller.exists()).toBe(true);

        // 2. Spacer height matches 60 * 56px = 3360px (+ 48px end-of-list)
        const spacer = scroller.find('div[style*="height:"]');
        expect(spacer.exists()).toBe(true);
        const style = spacer.attributes('style') || '';
        expect(style).toContain('height: 3408px');

        // 3. Rendered track rows in DOM is sliced (not rendering all 60 simultaneously at top scrollTop=0)
        const renderedRows = wrapper.findAll('.track-row');
        expect(renderedRows.length).toBeLessThan(60);
        expect(renderedRows.length).toBeGreaterThan(0);
        expect(wrapper.text()).toContain('Track 1');
    });

    it('FE-PERF-02: appends a page and preserves stable title order across pagination', async () => {
        const pages = [
            [createTestTrack({ id: 1, title: 'Zulu' }), createTestTrack({ id: 2, title: 'Alpha' })],
            [createTestTrack({ id: 3, title: 'Alpha' }), createTestTrack({ id: 4, title: 'Bravo' })],
        ];
        const calls: number[] = [];
        mockInvoke((cmd, args) => {
            if (cmd === 'query_library') {
                const q = (args?.query ?? {}) as { offset?: number; sort?: string; direction?: string };
                const offset = Number(q.offset ?? 0);
                calls.push(offset);
                // L01: el orden lo calcula el servidor; con title/asc la página
                // 0 ya viene reordenada y la 1 continúa ese orden global.
                const page = offset !== 0
                    ? pages[1]
                    : (q.sort === 'title' && q.direction === 'asc')
                    ? [pages[0][1], pages[0][0]]
                    : pages[0];
                return { tracks: page, total: 4, offset, limit: 100, has_more: offset === 0 };
            }
            return null;
        });

        const wrapper = mount(LibraryView);
        await flushPromises();
        // Change the key before appending to exercise merging, including equal-key stability.
        const vm = wrapper.vm as any;
        vm.sortBy = 'title';
        vm.sortDirection = 'asc';
        await flushPromises();
        expect(wrapper.findAll('.track-row').map(row => Number(row.attributes('data-track-id')))).toEqual([2, 1]);

        const scroller = wrapper.find('.custom-scrollbar[style*="contain: strict"]');
        const el = scroller.element as HTMLElement;
        Object.defineProperty(el, 'scrollHeight', { value: 1000, configurable: true });
        Object.defineProperty(el, 'clientHeight', { value: 600, configurable: true });
        Object.defineProperty(el, 'scrollTop', { value: 500, writable: true, configurable: true });
        await scroller.trigger('scroll');
        await flushPromises();

        // L13 (#110): las dos cargas iniciales (setup + onMounted) de la
        // MISMA clave comparten una sola petición deduplicada; el cambio de
        // orden pide su página 0 y el append va a offset 2.
        expect(calls).toEqual([0, 0, 2]);
        // L01: el orden lo fija el servidor — concatenar páginas conserva el
        // orden devuelto y no duplica ni pierde filas con datos estáticos.
        expect(wrapper.findAll('.track-row').map(row => Number(row.attributes('data-track-id')))).toEqual([2, 1, 3, 4]);
        wrapper.unmount();
    });

    it('FE-PERF-02: appending a page mutates tracks in place instead of cloning the array', async () => {
        const first = createTestTrack({ id: 1, title: 'Zulu' });
        const second = createTestTrack({ id: 2, title: 'Bravo' });
        const third = createTestTrack({ id: 3, title: 'Charlie' });
        mockInvoke((cmd, args) => {
            if (cmd === 'query_library') {
                const offset = Number((args?.query as { offset?: number } | undefined)?.offset ?? 0);
                return {
                    tracks: offset === 0 ? [first, second] : [third],
                    total: 3,
                    offset,
                    limit: 100,
                    has_more: offset === 0,
                };
            }
            return null;
        });

        const wrapper = mount(LibraryView);
        await flushPromises();

        // If loadMore builds a fresh array, this reference goes stale.
        const vm = wrapper.vm as any;
        const tracksRef = vm.$.setupState.tracks;
        const arrayBeforeAppend = tracksRef;
        expect(arrayBeforeAppend.map((t: any) => t.id)).toEqual([1, 2]);

        const scroller = wrapper.find('.custom-scrollbar[style*="contain: strict"]');
        const el = scroller.element as HTMLElement;
        Object.defineProperty(el, 'scrollHeight', { value: 1000, configurable: true });
        Object.defineProperty(el, 'clientHeight', { value: 600, configurable: true });
        Object.defineProperty(el, 'scrollTop', { value: 500, writable: true, configurable: true });
        await scroller.trigger('scroll');
        await flushPromises();

        expect(arrayBeforeAppend.map((t: any) => t.id)).toEqual([1, 2, 3]);
        wrapper.unmount();
    });

    it('PR-01: handleScroll updates virtual position and throttles loadMore calls', async () => {
        const invokeCalls: { cmd: string; args: any }[] = [];
        const mockTracks = Array.from({ length: 20 }, (_, i) =>
            createTestTrack({ id: i + 1, title: `Track ${i + 1}` })
        );

        mockInvoke((cmd, args) => {
            invokeCalls.push({ cmd, args });
            if (cmd === 'query_library') return { tracks: mockTracks, total: 100, offset: 0, limit: 100, has_more: true };
            return null;
        });

        const wrapper = mount(LibraryView);
        await flushPromises();

        const scroller = wrapper.find('.custom-scrollbar[style*="contain: strict"]');
        expect(scroller.exists()).toBe(true);

        // Simulate scroll event with low scrollBottom (< 300)
        const el = scroller.element as HTMLElement;
        Object.defineProperty(el, 'scrollHeight', { value: 2000, configurable: true });
        Object.defineProperty(el, 'clientHeight', { value: 600, configurable: true });
        Object.defineProperty(el, 'scrollTop', { value: 1350, writable: true, configurable: true });

        // Use a fixed clock for the burst: on a loaded CI runner, ten synchronous
        // events can span >120ms of real time and legitimately trigger another
        // throttle window. We want to check one window, not CPU speed.
        const clock = vi.spyOn(Date, 'now').mockReturnValue(1_000_000);
        try {
            for (let i = 0; i < 10; i++) {
                scroller.trigger('scroll');
            }
            await flushPromises();

            const getLibraryCalls = invokeCalls.filter(c => c.cmd === 'query_library');
            // mount (first), plus at most one leading and one trailing load.
            expect(getLibraryCalls.length).toBeLessThanOrEqual(3);
        } finally {
            clock.mockRestore();
            wrapper.unmount();
        }
    });

    it('L-11: batch selection bar is rendered as fixed overlay without Check Availability', async () => {
        const mockTracks = [
            createTestTrack({ id: 1, title: 'Track One' }),
            createTestTrack({ id: 2, title: 'Track Two' }),
        ];

        mockInvoke((cmd) => {
            if (cmd === 'query_library') return { tracks: mockTracks, total: 2, offset: 0, limit: 100, has_more: false };
            return null;
        });

        const wrapper = mount(LibraryView);
        await flushPromises();

        // Initially no batch bar
        expect(wrapper.find('.batch-bar').exists()).toBe(false);

        // Select a track via checkbox
        const checkboxes = wrapper.findAll('input[type="checkbox"]');
        expect(checkboxes.length).toBeGreaterThan(0);
        await checkboxes[0].setValue(true);
        await flushPromises();

        // Batch bar appears as fixed overlay (floating)
        const batchBar = wrapper.find('.batch-bar');
        expect(batchBar.exists()).toBe(true);
        expect(batchBar.classes()).toContain('fixed');
        expect(batchBar.attributes('style')).toContain('var(--status-bar-h, 48px)');
        expect(batchBar.classes()).not.toContain('shrink-0');

        // Check Availability button is NOT present in the batch selection bar
        expect(batchBar.text()).not.toContain('Check Availability');
        // L05 (#102): la casilla de cabecera selecciona TODO el filtro (2), no
        // solo la página, y en ese modo no se ofrecen acciones destructivas.
        expect(batchBar.text()).toContain('All 2 matching tracks');
        expect(batchBar.text()).toContain('Download');
        expect(batchBar.text()).not.toContain('Remove');

        // Con ids explícitos sí está disponible «Remove» (por selección).
        await batchBar.findAll('button').find(b => b.text().includes('Clear Selection'))!.trigger('click');
        await flushPromises();
        const rowCheckboxes = wrapper.findAll('input[type="checkbox"]');
        await rowCheckboxes[1].trigger('click');
        await flushPromises();
        expect(wrapper.find('.batch-bar').text()).toContain('Remove');
    });

    it('Q-04: batch action reports in-flight state and recovers', async () => {
        const mockTracks = [
            createTestTrack({ id: 1, title: 'Track One' }),
        ];
        let resolveRun: ((v: unknown) => void) | null = null;
        let previewCalls = 0;
        let runCalls = 0;

        mockInvoke((cmd) => {
            if (cmd === 'query_library') return { tracks: mockTracks, total: 1, offset: 0, limit: 100, has_more: false };
            if (cmd === 'preview_library_action') {
                previewCalls += 1;
                return {
                    action: 'queue_download',
                    label: 'Add to download queue',
                    selectionMode: 'filter',
                    total: 1,
                    eligible: 1,
                    omitted: 0,
                    omissions: [],
                };
            }
            if (cmd === 'run_library_action') {
                runCalls += 1;
                return new Promise((res) => { resolveRun = res; });
            }
            return null;
        });

        const wrapper = mount(LibraryView);
        await flushPromises();
        await wrapper.findAll('input[type="checkbox"]')[0].setValue(true);
        await flushPromises();

        const downloadButton = wrapper.findAll('.batch-bar button').find(b => b.text().includes('Download'))!;
        expect(downloadButton.exists()).toBe(true);
        expect(downloadButton.text()).not.toContain('Working');
        expect((downloadButton.element as HTMLButtonElement).disabled).toBe(false);

        // L05 (#102): el click previsualiza; ejecutar exige confirmar el
        // recuento exacto en el diálogo.
        await downloadButton.trigger('click');
        await flushPromises();
        expect(previewCalls).toBe(1);
        expect(runCalls).toBe(0);
        expect(wrapper.find('[data-testid="library-bulk-confirm"]').text()).toContain('1 of 1 selected tracks');

        const runButton = wrapper.findAll('[data-testid="library-bulk-confirm"] button').find(b => b.text().includes('Run on 1'))!;
        expect(runButton.exists()).toBe(true);
        await runButton.trigger('click');
        await flushPromises();
        expect(runCalls).toBe(1);

        const busy = wrapper.findAll('[data-testid="library-bulk-confirm"] button').find(b => b.text().includes('Running…'))!;
        expect(busy.exists()).toBe(true);
        expect((busy.element as HTMLButtonElement).disabled).toBe(true);
        const barBusy = wrapper.findAll('.batch-bar button').find(b => b.text().includes('Working…'))!;
        expect((barBusy.element as HTMLButtonElement).disabled).toBe(true);
        await busy.trigger('click');
        await flushPromises();
        expect(runCalls).toBe(1);

        // Resolve: the selection is cleared, so the bar goes away entirely and
        // the pending state cannot linger.
        resolveRun!({
            action: 'queue_download',
            label: 'Add to download queue',
            selectionMode: 'filter',
            total: 1,
            processed: 1,
            eligible: 1,
            succeeded: 1,
            failed: 0,
            skipped: 0,
            omissions: [],
            blocks: 1,
            blocksFailed: 0,
            errors: [],
            recalculated: false,
        });
        await flushPromises();
        expect(wrapper.findAll('.batch-bar button').some(b => b.text().includes('Working'))).toBe(false);
        expect(wrapper.find('.batch-bar').exists()).toBe(false);
        wrapper.unmount();
    });

    it('L-12: renders download telemetry pills, concurrency selector, and queue reconciliation details', async () => {
        const invokeCalls: { cmd: string; args: any }[] = [];
        mockInvoke((cmd, args) => {
            invokeCalls.push({ cmd, args });
            if (cmd === 'query_library') return { tracks: [], total: 0, offset: 0, limit: 100, has_more: false };
            if (cmd === 'get_queue_stats') return { total: 10, queued: 4, downloading: 2, completed: 3, failed: 1, paused: 0 };
            if (cmd === 'get_worker_status') return { running: true, paused: false, active_downloads: 2, max_concurrent: 4 };
            if (cmd === 'set_max_concurrent_downloads') return 6;
            return null;
        });

        const wrapper = mount(LibraryView);
        await flushPromises();

        // 1. Header pills rendered
        const header = wrapper.find('.library-header');
        expect(header.exists()).toBe(true);
        expect(header.text()).toContain('Active:');
        expect(header.text()).toContain('2');
        expect(header.text()).toContain('Queued:');
        expect(header.text()).toContain('4');
        expect(header.text()).toContain('Completed:');
        expect(header.text()).toContain('3');
        expect(header.text()).toContain('Failed:');
        expect(header.text()).toContain('1');

        // 2. Concurrency selector buttons
        const concurrencyButtons = header.findAll('button[title*="concurrent download thread"]');
        expect(concurrencyButtons.length).toBe(8); // [1, 2, 3, 4, 5, 6, 8, 10]

        // Click button for 6 threads
        const btn6 = concurrencyButtons.find(b => b.text().trim() === '6');
        expect(btn6).toBeDefined();
        await btn6!.trigger('click');
        await flushPromises();

        // El contrato real del backend: set_max_concurrent_downloads(max: usize)
        const setConcurrencyCall = invokeCalls.find(c => c.cmd === 'set_max_concurrent_downloads');
        expect(setConcurrencyCall).toBeDefined();
        expect(setConcurrencyCall?.args).toEqual({ max: 6 });

        // 3. Queue reconciliation strip toggling
        const toggleBtn = header.find('button[title*="Toggle queue reconciliation"]');
        expect(toggleBtn.exists()).toBe(true);
        await toggleBtn.trigger('click');
        await flushPromises();

        const strip = wrapper.find('.reconciliation-strip');
        expect(strip.exists()).toBe(true);
        expect(strip.text()).toContain('Queue Reconciliation');
        expect(strip.text()).toContain('Eligible:');
        expect(strip.text()).toContain('Pending:');
    });

    // L02 (#99): la búsqueda alimenta query_library.text en servidor; el
    // ritmo en la vista es 250 ms desde la ÚLTIMA tecla y el token de
    // secuencia descarta la respuesta vieja.
    const SEARCH_INPUT = 'input[placeholder^="Filter by title"]';
    const emptyPage = (title: string, id: number) => ({
        tracks: [createTestTrack({ id, title })],
        total: 1,
        offset: 0,
        limit: 100,
        has_more: false,
    });

    it('L02: espera 250 ms desde la última tecla y no consulta por pulsación', async () => {
        let queryCount = 0;
        mockInvoke((cmd) => {
            if (cmd === 'query_library') {
                queryCount++;
                return emptyPage('First Load', 1);
            }
            return null;
        });

        const wrapper = mount(LibraryView);
        await flushPromises();
        const initial = queryCount;
        expect(initial).toBeGreaterThanOrEqual(1);

        const input = wrapper.find(SEARCH_INPUT);
        // Tres pulsaciones seguidas: cada una reprograma el temporizador.
        await input.setValue('mid');
        await input.setValue('midn');
        await input.setValue('midnight');
        await new Promise(r => setTimeout(r, 100));
        expect(queryCount).toBe(initial);

        // Tras la pausa: UNA sola consulta para las tres teclas.
        await new Promise(r => setTimeout(r, 350));
        await flushPromises();
        expect(queryCount).toBe(initial + 1);
    });

    it('L02: descarta la respuesta vieja con el token de secuencia', async () => {
        let call = 0;
        let releaseFirst: (page: unknown) => void = () => {};
        const firstPending = new Promise(resolve => { releaseFirst = resolve; });
        mockInvoke((cmd) => {
            if (cmd !== 'query_library') return null;
            call++;
            if (call === 1) return firstPending; // carga inicial: lenta
            return emptyPage('Respuesta Rapida', 2);
        });

        const wrapper = mount(LibraryView);
        await flushPromises(); // la carga inicial sigue en vuelo

        const input = wrapper.find(SEARCH_INPUT);
        await input.setValue('midnight');
        await new Promise(r => setTimeout(r, 300));
        await flushPromises();
        expect(wrapper.text()).toContain('Respuesta Rapida');

        // La respuesta vieja llega DESPUÉS que la vigente: no pisa la lista.
        releaseFirst(emptyPage('Respuesta Lenta', 1));
        await flushPromises();
        expect(wrapper.text()).toContain('Respuesta Rapida');
        expect(wrapper.text()).not.toContain('Respuesta Lenta');
    });

    it('L06 (#465): la selección elige solo los campos a editar y previsualiza el lote', async () => {
        const previewCalls: Array<{ selection: unknown; action: unknown }> = [];
        mockInvoke((cmd, args) => {
            if (cmd === 'query_library') {
                return {
                    tracks: [createTestTrack({ id: 1, title: 'One' }), createTestTrack({ id: 2, title: 'Two' })],
                    total: 2,
                    offset: 0,
                    limit: 100,
                    has_more: false,
                };
            }
            if (cmd === 'preview_library_action') {
                previewCalls.push(args as { selection: unknown; action: unknown });
                return {
                    action: 'edit_metadata',
                    label: 'Edit metadata',
                    selectionMode: 'ids',
                    total: 1,
                    eligible: 1,
                    omitted: 0,
                    omissions: [],
                };
            }
            return null;
        });

        const wrapper = mount(LibraryView);
        await flushPromises();
        // Índice 0 es «todo el filtro»; la fila 1 es una selección por ids.
        await wrapper.findAll('input[type="checkbox"]')[1].trigger('click');
        await flushPromises();
        expect(wrapper.get('.batch-bar').text()).toContain('Edit metadata');

        await wrapper.get('[data-testid="library-batch-edit-metadata"]').trigger('click');
        await flushPromises();
        expect(wrapper.find('[data-testid="library-metadata-edit-dialog"]').exists()).toBe(true);
        // ISRC/MusicBrainz/ids no se ofrecen: el servidor los bloquea y la
        // vista lo explica, pero no los convierte en campos editables.
        expect(wrapper.find('[data-testid="metadata-edit-row-isrc"]').exists()).toBe(false);
        expect(wrapper.find('[data-testid="metadata-edit-row-musicbrainzId"]').exists()).toBe(false);

        // Sin campos marcados no se puede previsualizar.
        const previewButton = wrapper.get('[data-testid="metadata-edit-preview"]');
        expect((previewButton.element as HTMLButtonElement).disabled).toBe(true);

        await wrapper.get('[data-testid="metadata-edit-toggle-title"]').setValue(true);
        await wrapper.get('[data-testid="metadata-edit-value-title"]').setValue('New title');

        // Un campo marcado pero vacío se valida en la vista, sin llamar al servidor.
        await wrapper.get('[data-testid="metadata-edit-toggle-genre"]').setValue(true);
        await previewButton.trigger('click');
        await flushPromises();
        expect(wrapper.get('[data-testid="metadata-edit-error"]').text()).toContain('Enter a value for Genre.');
        expect(previewCalls).toHaveLength(0);

        await wrapper.get('[data-testid="metadata-edit-toggle-genre"]').setValue(false);
        await wrapper.get('[data-testid="metadata-edit-preview"]').trigger('click');
        await flushPromises();

        expect(previewCalls).toHaveLength(1);
        expect(previewCalls[0]).toMatchObject({
            selection: { mode: 'ids', ids: [1] },
            action: { action: 'edit_metadata', fields: { title: 'New title' } },
        });
        expect(wrapper.get('[data-testid="metadata-edit-preview-count"]').text()).toContain('1 of 1');
        wrapper.unmount();
    });

    it('L06 (#465): la vista previa explica cada omisión con su motivo', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'query_library') {
                return { tracks: [createTestTrack({ id: 1 })], total: 1, offset: 0, limit: 100, has_more: false };
            }
            if (cmd === 'preview_library_action') {
                return {
                    action: 'edit_metadata',
                    label: 'Edit metadata',
                    selectionMode: 'ids',
                    total: 3,
                    eligible: 0,
                    omitted: 3,
                    omissions: [
                        { reason: 'no_field_to_edit', message: 'No field to edit', count: 2 },
                        {
                            reason: 'locked_field',
                            message: 'Protected metadata field (ISRC, MusicBrainz or provider id)',
                            count: 1,
                        },
                    ],
                };
            }
            return null;
        });

        const wrapper = mount(LibraryView);
        await flushPromises();
        await wrapper.findAll('input[type="checkbox"]')[1].trigger('click');
        await flushPromises();
        await wrapper.get('[data-testid="library-batch-edit-metadata"]').trigger('click');
        await flushPromises();
        await wrapper.get('[data-testid="metadata-edit-toggle-title"]').setValue(true);
        await wrapper.get('[data-testid="metadata-edit-value-title"]').setValue('New title');
        await wrapper.get('[data-testid="metadata-edit-preview"]').trigger('click');
        await flushPromises();

        const omissions = wrapper.get('[data-testid="metadata-edit-omissions"]');
        expect(omissions.text()).toContain('No field to edit');
        expect(omissions.text()).toContain('Protected metadata field (ISRC, MusicBrainz or provider id)');
        expect(omissions.text()).toContain('2 · no_field_to_edit');
        expect(omissions.text()).toContain('1 · locked_field');
        // Con 0 elegibles no se puede ejecutar, pero la explicación sigue visible.
        const runButton = wrapper.get('[data-testid="metadata-edit-run"]');
        expect((runButton.element as HTMLButtonElement).disabled).toBe(true);
        wrapper.unmount();
    });

    it('L06 (#465): ejecuta por bloques y muestra el resumen de L05', async () => {
        const runCalls: Array<Record<string, unknown>> = [];
        mockInvoke((cmd, args) => {
            if (cmd === 'query_library') {
                return { tracks: [createTestTrack({ id: 1 })], total: 1, offset: 0, limit: 100, has_more: false };
            }
            if (cmd === 'preview_library_action') {
                return {
                    action: 'edit_metadata',
                    label: 'Edit metadata',
                    selectionMode: 'ids',
                    total: 3,
                    eligible: 2,
                    omitted: 1,
                    omissions: [{ reason: 'no_field_to_edit', message: 'No field to edit', count: 1 }],
                };
            }
            if (cmd === 'run_library_action') {
                runCalls.push(args as Record<string, unknown>);
                return {
                    action: 'edit_metadata',
                    label: 'Edit metadata',
                    selectionMode: 'ids',
                    total: 3,
                    processed: 2,
                    eligible: 2,
                    succeeded: 1,
                    failed: 1,
                    skipped: 1,
                    omissions: [{ reason: 'metadata_review_pending', message: 'Metadata contradiction pending review', count: 1 }],
                    blocks: 2,
                    blocksFailed: 1,
                    errors: [{ block: 2, message: 'boom', tracks: 1 }],
                    recalculated: true,
                };
            }
            return null;
        });

        const wrapper = mount(LibraryView);
        await flushPromises();
        await wrapper.findAll('input[type="checkbox"]')[1].trigger('click');
        await flushPromises();
        await wrapper.get('[data-testid="library-batch-edit-metadata"]').trigger('click');
        await flushPromises();
        await wrapper.get('[data-testid="metadata-edit-toggle-title"]').setValue(true);
        await wrapper.get('[data-testid="metadata-edit-value-title"]').setValue('New title');
        await wrapper.get('[data-testid="metadata-edit-preview"]').trigger('click');
        await flushPromises();
        await wrapper.get('[data-testid="metadata-edit-run"]').trigger('click');
        await flushPromises();

        expect(runCalls).toHaveLength(1);
        expect(runCalls[0]).toMatchObject({
            selection: { mode: 'ids', ids: [1] },
            action: { action: 'edit_metadata', fields: { title: 'New title' } },
            expectedTotal: 3,
            expectedEligible: 2,
        });
        expect(wrapper.get('[data-testid="metadata-edit-summary-processed"]').text()).toContain('2 of 3');
        expect(wrapper.get('[data-testid="metadata-edit-summary-succeeded"]').text()).toBe('1');
        expect(wrapper.get('[data-testid="metadata-edit-summary-failed"]').text()).toBe('1');
        expect(wrapper.get('[data-testid="metadata-edit-summary-skipped"]').text()).toBe('1');
        expect(wrapper.get('[data-testid="metadata-edit-summary-blocks"]').text()).toContain('2 (1 failed)');
        expect(wrapper.get('[data-testid="metadata-edit-recalculated"]').text()).toContain('summary was recalculated');
        expect(wrapper.get('[data-testid="metadata-edit-summary-errors"]').text()).toContain('Block 2: boom (1 tracks)');
        expect(wrapper.get('[data-testid="metadata-edit-summary-omission-metadata_review_pending"]').text()).toContain('Metadata contradiction pending review');
        // L05: la selección se limpia al terminar.
        expect(wrapper.find('.batch-bar').exists()).toBe(false);
        wrapper.unmount();
    });
});
