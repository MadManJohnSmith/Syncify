/**
 * MetadataView.spec.ts
 * Component tests for the fully-wired Metadata tab: quality report with real
 * numbers, auto-fix tools, file↔DB comparison, batch operations, exports.
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { mount, flushPromises } from '@vue/test-utils';
import MetadataView from '@/views/MetadataView.vue';
import { mockInvoke, resetMocks, emitMockEvent } from '../setup';
import type { LibraryTrack } from '@/api/types';

vi.mock('vue-router', () => ({
    useRouter: () => ({ push: vi.fn() }),
    useRoute: () => ({ query: {}, params: {} }),
}));

function createTestTrack(overrides: Partial<LibraryTrack> = {}): LibraryTrack {
    return {
        id: 1,
        title: 'Test Track',
        artist_name: 'Test Artist',
        artist_id: null,
        album_name: 'Test Album',
        album_id: null,
        duration_ms: 180000,
        isrc: `ISRC${1000}`,
        services: 'Spotify',
        quality: '320kbps',
        download_status: 'downloaded',
        metadata_score: 80,
        lyrics_type: 'none',
        cover_art_url: 'https://example.com/cover.jpg',
        track_number: 1,
        disc_number: 1,
        genre: 'Rock',
        bpm: 120,
        musical_key: 'C Major',
        release_year: 2020,
        explicit: false,
        file_path: '/music/test.flac',
        musicbrainz_id: 'mbid-1',
        ...overrides
    };
}

const STATS = {
    total_tracks: 3, with_isrc: 2, with_musicbrainz_id: 1, with_album: 3,
    with_year: 2, with_genre: 2, with_art: 2, average_completeness: 78.5,
};

const PREFS = {
    enable_musicbrainz: true, enable_lastfm: false, enable_acoustid: false,
    weight_album: 1, weight_isrc: 1, weight_mb_id: 1, weight_cover: 1,
    weight_year: 1, weight_genre: 1,
};

describe('MetadataView (fully wired tab)', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
        document.body.innerHTML = '';
    });

    it('does not expose Check Availability but retains provider provenance', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'get_library') return { tracks: [createTestTrack()], total: 1, offset: 0, limit: 500, has_more: false };
            if (cmd === 'get_metadata_stats') return STATS;
            if (cmd === 'get_metadata_preferences') return PREFS;
            return null;
        });
        const wrapper = mount(MetadataView);
        await flushPromises();
        await wrapper.find('.track-row').trigger('click');
        await flushPromises();
        expect(wrapper.text()).not.toContain('Check Availability');
        expect(wrapper.text()).toContain('Provider Provenance & Availability');
        wrapper.unmount();
    });

    it('renders tracks and real metadata stats', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'get_library') return {
                tracks: [
                    createTestTrack({ id: 1, title: 'Song One' }),
                    createTestTrack({ id: 2, title: 'Song Two' }),
                ],
                total: 2, offset: 0, limit: 500, has_more: false,
            };
            if (cmd === 'get_metadata_stats') return STATS;
            if (cmd === 'get_metadata_preferences') return PREFS;
            return null;
        });

        const wrapper = mount(MetadataView);
        await flushPromises();

        expect(wrapper.text()).toContain('Song One');
        expect(wrapper.text()).toContain('Song Two');
        // Real get_metadata_stats data drives the completeness strip
        expect(wrapper.text()).toContain('3 tracks');
        expect(wrapper.text()).toContain('ISRC 67%');
        expect(wrapper.text()).toContain('Average completeness 78.5%');
    });

    it('quality report shows counts computed from the loaded library', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'get_library') return {
                tracks: [
                    createTestTrack({ id: 1 }),                       // complete
                    createTestTrack({ id: 2, isrc: null }),           // no ISRC
                    createTestTrack({ id: 3, genre: null, musicbrainz_id: null }),
                ],
                total: 3, offset: 0, limit: 500, has_more: false,
            };
            if (cmd === 'get_metadata_stats') return STATS;
            if (cmd === 'get_metadata_preferences') return PREFS;
            return null;
        });

        const wrapper = mount(MetadataView);
        await flushPromises();

        await wrapper.find('[title="Analyze Quality"]').trigger('click');
        await flushPromises();

        const modalEl = document.body.querySelector('.quality-report');
        expect(modalEl).not.toBeNull();
        expect(modalEl!.textContent).toContain('No ISRC');
        expect(modalEl!.textContent).toContain('1 tracks');
        expect(modalEl!.textContent).toContain('Missing MusicBrainz IDs');
    });

    it('clicking a quality-report issue filters the list to the affected subset', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'get_library') return {
                tracks: [
                    createTestTrack({ id: 1, title: 'With Isrc' }),
                    createTestTrack({ id: 2, title: 'No Isrc Here', isrc: null }),
                ],
                total: 2, offset: 0, limit: 500, has_more: false,
            };
            if (cmd === 'get_metadata_stats') return STATS;
            if (cmd === 'get_metadata_preferences') return PREFS;
            return null;
        });

        const wrapper = mount(MetadataView);
        await flushPromises();

        await wrapper.find('[title="Analyze Quality"]').trigger('click');
        await flushPromises();

        const modalEl = document.body.querySelector('.quality-report')!;
        const noIsrcRow = Array.from(modalEl.querySelectorAll('button'))
            .find(b => b.textContent?.includes('No ISRC'))! as HTMLButtonElement;
        noIsrcRow.click();
        await flushPromises();

        expect(document.body.querySelector('.quality-report')).toBeNull();
        expect(wrapper.text()).toContain('No Isrc Here');
        expect(wrapper.text()).not.toContain('With Isrc');
    });

    it('Q-06: selected track names the missing fields behind its issue count', async () => {
        const missingTrack = createTestTrack({
            id: 2,
            title: 'Incomplete Song',
            album_name: null,
            isrc: null,
            cover_art_url: null,
            release_year: null,
            genre: 'Rock',
            musicbrainz_id: null,
        });
        mockInvoke((cmd) => {
            if (cmd === 'get_library') return {
                tracks: [missingTrack],
                total: 1, offset: 0, limit: 500, has_more: false,
            };
            if (cmd === 'get_metadata_stats') return STATS;
            if (cmd === 'get_metadata_preferences') return PREFS;
            return null;
        });

        const wrapper = mount(MetadataView);
        await flushPromises();

        await wrapper.find('.track-row').trigger('click');
        await flushPromises();

        const detail = wrapper.find('[data-testid="metadata-issues-detail"]');
        expect(detail.exists()).toBe(true);
        const detailText = detail.text();
        expect(detailText).toContain('Album');
        expect(detailText).toContain('ISRC');
        expect(detailText).toContain('MusicBrainz ID');
        expect(detailText).toContain('Cover art');
        expect(detailText).toContain('Release year');
        expect(detailText).not.toContain('Genre');
        wrapper.unmount();
    });

    it('comparison modal diffs file tags against the database and adopts on click', async () => {
        const updates: Array<{ trackId: number; metadata: Record<string, unknown> }> = [];
        mockInvoke((cmd, args) => {
            if (cmd === 'get_library') return { tracks: [createTestTrack({ id: 1 })], total: 1, offset: 0, limit: 500, has_more: false };
            if (cmd === 'get_metadata_stats') return STATS;
            if (cmd === 'get_metadata_preferences') return PREFS;
            if (cmd === 'read_track_tags') {
                return {
                    file_path: '/music/test.flac',
                    cover_present: true,
                    unsynced_lyrics_present: false,
                    tags_match: false,
                    all_tags: {
                        TITLE: ['File Title'],
                        ARTIST: ['Test Artist'],
                        ALBUM: ['Test Album'],
                        GENRE: ['Rock'],
                        TRACKNUMBER: ['7'],
                    },
                };
            }
            if (cmd === 'update_track_metadata') {
                const a = args as { trackId: number; metadata: Record<string, unknown> };
                updates.push(a);
                return createTestTrack({ id: a.trackId });
            }
            return null;
        });

        const wrapper = mount(MetadataView);
        await flushPromises();

        // Select the only track
        await wrapper.find('.track-row').trigger('click');
        await flushPromises();

        await wrapper.findAll('button').find(b => b.text().includes('Compare Sources'))!.trigger('click');
        await flushPromises();

        const modalEl = document.body.querySelector('.comparison-modal');
        expect(modalEl).not.toBeNull();
        // Diff row shows both sides
        expect(modalEl!.textContent).toContain('File Title');

        // Adopt the file value for Title (first differing row)
        const diffRow = Array.from(modalEl!.querySelectorAll('tbody tr'))
            .find(tr => tr.textContent?.includes('Title')) as HTMLTableRowElement;
        diffRow.click();
        await flushPromises();

        // Close modal and persist through Save Changes
        const doneBtn = Array.from(modalEl!.querySelectorAll('button'))
            .find(b => b.textContent?.includes('Done'))! as HTMLButtonElement;
        doneBtn.click();
        await flushPromises();

        const saveBtn = wrapper.findAll('button').find(b => b.text().trim() === 'Save Changes');
        await saveBtn!.trigger('click');
        await flushPromises();

        const titleUpdate = updates.find(u => u.metadata.title === 'File Title');
        expect(titleUpdate).toBeDefined();
        expect(titleUpdate!.trackId).toBe(1);
    });

    it('"Fix Common Issues" strips junk suffixes from selected titles via update_track_metadata', async () => {
        const updates: Array<{ trackId: number; metadata: Record<string, unknown> }> = [];
        mockInvoke((cmd, args) => {
            if (cmd === 'get_library') return {
                tracks: [createTestTrack({ id: 4, title: 'Dirty Song (Official Audio)' })],
                total: 1, offset: 0, limit: 500, has_more: false,
            };
            if (cmd === 'get_metadata_stats') return STATS;
            if (cmd === 'get_metadata_preferences') return PREFS;
            if (cmd === 'update_track_metadata') {
                const a = args as { trackId: number; metadata: Record<string, unknown> };
                updates.push(a);
                return createTestTrack({ id: a.trackId, title: String(a.metadata.title ?? '') });
            }
            return null;
        });

        const wrapper = mount(MetadataView);
        await flushPromises();

        // Select the track to reveal the batch toolbar
        await wrapper.find('.track-row input[type="checkbox"]').trigger('click');
        await flushPromises();

        // Open Auto-Fix panel
        await wrapper.findAll('button').find(b => b.text().includes('Auto-Fix'))!.trigger('click');
        await flushPromises();

        const applyBtn = wrapper.findAll('button').find(b => b.text().trim() === 'Apply Fixes');
        expect(applyBtn).toBeDefined();
        await applyBtn!.trigger('click');
        await flushPromises();

        expect(updates.length).toBe(1);
        expect(updates[0].metadata.title).toBe('Dirty Song');
    });

    it('MusicBrainz enrichment is scoped per-track when a selection exists', async () => {
        const enrichedIds: number[] = [];
        let globalCalled = false;
        mockInvoke((cmd, args) => {
            if (cmd === 'get_library') return {
                tracks: [
                    createTestTrack({ id: 1 }),
                    createTestTrack({ id: 2, musicbrainz_id: null }),
                ],
                total: 2, offset: 0, limit: 500, has_more: false,
            };
            if (cmd === 'get_metadata_stats') return STATS;
            if (cmd === 'get_metadata_preferences') return PREFS;
            if (cmd === 'enrich_metadata') {
                enrichedIds.push(Number((args as { trackId: number }).trackId));
                return { success: true, updatedFields: [] };
            }
            if (cmd === 'enrich_metadata_musicbrainz') {
                globalCalled = true;
                return { total: 0, enriched: 0, failed: 0 };
            }
            return null;
        });

        const wrapper = mount(MetadataView);
        await flushPromises();

        // Select both tracks
        const checkboxes = wrapper.findAll('.track-row input[type="checkbox"]');
        await checkboxes[0].trigger('click');
        await checkboxes[1].trigger('click');
        await flushPromises();

        await wrapper.findAll('button').find(b => b.text().includes('Auto-Fix'))!.trigger('click');
        await flushPromises();

        await wrapper.findAll('button').find(b => b.text().includes('Fix Selected'))!.trigger('click');
        await flushPromises();

        expect(globalCalled).toBe(false);
        expect(enrichedIds.sort()).toEqual([1, 2]);
    });

    it('exports selected-track metadata as JSON through write_text_file', async () => {
        const writes: Array<{ path: string; contents: string }> = [];
        mockInvoke((cmd, args) => {
            if (cmd === 'get_library') return {
                tracks: [createTestTrack({ id: 1, title: 'Export Me' })],
                total: 1, offset: 0, limit: 500, has_more: false,
            };
            if (cmd === 'get_metadata_stats') return STATS;
            if (cmd === 'get_metadata_preferences') return PREFS;
            if (cmd === 'write_text_file') {
                const a = args as { path: string; contents: string };
                writes.push({ path: a.path, contents: a.contents });
                return a.contents.length;
            }
            return null;
        });

        const wrapper = mount(MetadataView);
        await flushPromises();

        await wrapper.find('.track-row input[type="checkbox"]').trigger('click');
        await flushPromises();

        await wrapper.findAll('button').find(b => b.text().includes('Export'))!.trigger('click');
        await flushPromises();

        expect(writes.length).toBe(1);
        expect(writes[0].path).toBe('/Users/tardis/Music/backup.json');
        const parsed = JSON.parse(writes[0].contents);
        expect(Array.isArray(parsed)).toBe(true);
        expect(parsed[0].title).toBe('Export Me');
    });

    it('wires Auto-Fix Last.fm and album art actions to existing backend commands', async () => {
        const commands: string[] = [];
        mockInvoke((cmd) => {
            commands.push(cmd);
            if (cmd === 'get_library') return { tracks: [createTestTrack()], total: 1, offset: 0, limit: 500, has_more: false };
            if (cmd === 'get_metadata_stats') return STATS;
            if (cmd === 'get_metadata_preferences') return PREFS;
            if (cmd === 'get_lastfm_api_key_status') return { configured: true, masked: '••••1234', source: 'settings' };
            if (cmd === 'enrich_genre_lastfm') return 'Updated 1 track';
            if (cmd === 'fetch_missing_cover_art') return { checked: 1, updated: 1, skipped: 0, failed: 0 };
            return null;
        });

        const wrapper = mount(MetadataView);
        await flushPromises();
        await wrapper.find('.track-row').trigger('click');
        await flushPromises();

        await wrapper.findAll('button').find(b => b.text().includes('Auto-fix'))!.trigger('click');
        await flushPromises();
        await wrapper.findAll('button').find(b => b.text().includes('Fetch from Last.fm'))!.trigger('click');
        await flushPromises();
        expect(commands).toContain('enrich_genre_lastfm');

        await wrapper.findAll('button').find(b => b.text().includes('Auto-fix'))!.trigger('click');
        await flushPromises();
        await wrapper.findAll('button').find(b => b.text().includes('Fetch Album Art'))!.trigger('click');
        await flushPromises();
        expect(commands).toContain('fetch_missing_cover_art');
    });

    it('does not surface background enrichment banner in metadata view (MET-02)', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'get_library') return { tracks: [], total: 0, offset: 0, limit: 500, has_more: false };
            if (cmd === 'get_metadata_stats') return STATS;
            if (cmd === 'get_metadata_preferences') return PREFS;
            return null;
        });

        const wrapper = mount(MetadataView);
        await flushPromises();

        emitMockEvent('background-enrichment-status', {
            type: 'musicbrainz',
            status: 'running',
            pending: 5,
            enriched: 12,
            message: 'Enriching from MusicBrainz…',
        });
        await flushPromises();

        // MET-02: background enrichment tasks belong in StatusBar Sync Details, not here
        expect(wrapper.text()).not.toContain('Enriching from MusicBrainz…');
    });
});

describe('S200: Last.fm API key + full tag visibility', () => {
    it('shows key status on mount and saves a new API key from the Last.fm card', async () => {
        let savedKey: string | null = null;
        mockInvoke((cmd, args) => {
            if (cmd === 'get_library') return { tracks: [createTestTrack({ id: 1 })], total: 1, offset: 0, limit: 500, has_more: false };
            if (cmd === 'get_metadata_stats') return STATS;
            if (cmd === 'get_metadata_preferences') return PREFS;
            if (cmd === 'get_lastfm_api_key_status') {
                return savedKey
                    ? { configured: true, masked: `••••${savedKey.slice(-4)}`, source: 'settings' }
                    : { configured: false, masked: null, source: 'none' };
            }
            if (cmd === 'set_lastfm_api_key') { savedKey = String((args as { apiKey: string }).apiKey); return null; }
            return null;
        });

        const wrapper = mount(MetadataView);
        await flushPromises();

        // Select track → open Auto-Fix panel → the Last.fm card is reachable
        await wrapper.find('.track-row input[type="checkbox"]').trigger('click');
        await flushPromises();
        await wrapper.findAll('button').find(b => b.text().includes('Auto-Fix'))!.trigger('click');
        await flushPromises();

        // Status line reflects the unconfigured state before saving
        expect(wrapper.text()).toContain('Get one free at last.fm/api');

        const input = wrapper.find('input[type="password"]');
        expect(input.exists()).toBe(true);
        await input.setValue('abcd1234');
        const saveBtn = wrapper.findAll('button').find(b => b.text().trim() === 'Save')!;
        await saveBtn.trigger('click');
        await flushPromises();

        expect(savedKey).toBe('abcd1234');
    });

    it('renders the raw facet dump without requiring expansion', async () => {
        mockInvoke(async (cmd, args) => {
            if (cmd === 'get_library') return { tracks: [createTestTrack({ id: 3 })], total: 1, offset: 0, limit: 500, has_more: false };
            if (cmd === 'get_metadata_stats') return STATS;
            if (cmd === 'get_metadata_preferences') return PREFS;
            if (cmd === 'read_track_tags') {
                void args;
                return {
                    track_id: 3,
                    file_path: '/music/test.flac',
                    file_format: 'FLAC',
                    all_tags: { TITLE: ['Hidden Song'], REPLAYGAIN_TRACK_GAIN: ['-7.20 dB'], UNSYNCEDLYRICS: ['la la la'] },
                    has_cover: true,
                    cover_mime: 'image/jpeg',
                };
            }
            return null;
        });

        const wrapper = mount(MetadataView);
        await flushPromises();
        await wrapper.find('.track-row').trigger('click');
        await flushPromises();

        // Load the snapshot first…
        await wrapper.findAll('button').find(b => b.text().includes('Read file tags'))!.trigger('click');
        await flushPromises();

        // …then the dump heading renders without any <details> expansion.
        expect(wrapper.text()).toContain('All raw facets (3 keys)');
        expect(wrapper.text()).toContain('REPLAYGAIN_TRACK_GAIN');
    });

    // IN-5 regression: `plan_country_tag_repair` / `apply_country_tag_repair`
    // were registered but nothing in the frontend could reach them.
    it('plans and applies the country/region tag repair from the file-tag editor', async () => {
        const calls: Array<{ cmd: string; args: unknown }> = [];
        mockInvoke((cmd, args) => {
            calls.push({ cmd, args });
            if (cmd === 'get_library') return { tracks: [createTestTrack({ id: 3 })], total: 1, offset: 0, limit: 500, has_more: false };
            if (cmd === 'get_metadata_stats') return STATS;
            if (cmd === 'get_metadata_preferences') return PREFS;
            if (cmd === 'read_track_tags') {
                return {
                    track_id: 3,
                    file_path: '/music/test.flac',
                    file_format: 'FLAC',
                    all_tags: { TITLE: ['Hidden Song'], RELEASECOUNTRY: ['US'] },
                    has_cover: true,
                    cover_mime: 'image/jpeg',
                };
            }
            if (cmd === 'plan_country_tag_repair') {
                return {
                    track_id: 3,
                    file_path: '/music/test.flac',
                    applied: false,
                    needs_repair: true,
                    plan: {
                        original_country: 'US',
                        original_region: null,
                        target_country: 'United States',
                        target_region: null,
                        needs_repair: true,
                        reason: 'alpha-2 RELEASECOUNTRY pre-2026-08-24 contract',
                    },
                    applied_tags: {},
                    current_tags: { RELEASECOUNTRY: ['US'] },
                };
            }
            if (cmd === 'apply_country_tag_repair') {
                return {
                    track_id: 3,
                    file_path: '/music/test.flac',
                    applied: true,
                    needs_repair: true,
                    plan: {
                        original_country: 'US',
                        original_region: null,
                        target_country: 'United States',
                        target_region: null,
                        needs_repair: true,
                        reason: 'alpha-2 RELEASECOUNTRY pre-2026-08-24 contract',
                    },
                    applied_tags: { RELEASECOUNTRY: ['United States'] },
                    current_tags: { RELEASECOUNTRY: ['US'] },
                };
            }
            return null;
        });

        const wrapper = mount(MetadataView);
        await flushPromises();
        await wrapper.find('.track-row').trigger('click');
        await flushPromises();

        // The dry run is reachable without reading tags first.
        await wrapper.findAll('button').find(b => b.text().includes('Review country/region'))!.trigger('click');
        await flushPromises();

        expect(calls.some(c => c.cmd === 'plan_country_tag_repair' && (c.args as { trackId: number }).trackId === 3)).toBe(true);
        expect(wrapper.text()).toContain('RELEASECOUNTRY: US → United States');

        // "Reparar en archivo" only appears once the plan says a repair is needed.
        const applyBtn = wrapper.findAll('button').find(b => b.text().includes('Repair in File'));
        expect(applyBtn).toBeDefined();
        await applyBtn!.trigger('click');
        await flushPromises();

        expect(calls.some(c => c.cmd === 'apply_country_tag_repair')).toBe(true);
        expect(wrapper.text()).toContain('Writes verified on disk');
    });
});

describe('MET-01 & MT-02: Lifecycle, Virtualization & Refresh behavior', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
        document.body.innerHTML = '';
    });

    it('MET-01: does not show full-screen loader on background refresh when tracks are loaded', async () => {
        let loadCount = 0;
        mockInvoke((cmd) => {
            if (cmd === 'get_library') {
                loadCount++;
                return {
                    tracks: [
                        createTestTrack({ id: 1, title: 'Track Alpha' }),
                        createTestTrack({ id: 2, title: 'Track Beta' }),
                    ],
                    total: 2, offset: 0, limit: 500, has_more: false,
                };
            }
            if (cmd === 'get_metadata_stats') return STATS;
            if (cmd === 'get_metadata_preferences') return PREFS;
            return null;
        });

        const wrapper = mount(MetadataView);
        await flushPromises();

        expect(wrapper.text()).toContain('Track Alpha');
        expect(wrapper.text()).not.toContain('Loading tracks...');

        // Background event queue drained triggers refresh
        emitMockEvent('background-enrichment-status', {
            type: 'musicbrainz',
            status: 'waiting',
            message: 'Enrichment queue empty',
        });
        await flushPromises();

        // Screen does not turn into fullscreen loading overlay
        expect(wrapper.text()).not.toContain('Loading tracks...');
        expect(wrapper.text()).toContain('Track Alpha');
    });

    it('MT-02: unmounting cleans up without throwing or firing on dead component', async () => {
        let libraryCallsAfterUnmount = 0;
        let isUnmounted = false;

        mockInvoke((cmd) => {
            if (cmd === 'get_library') {
                if (isUnmounted) libraryCallsAfterUnmount++;
                return {
                    tracks: [createTestTrack({ id: 1, title: 'Alive Track' })],
                    total: 1, offset: 0, limit: 500, has_more: false,
                };
            }
            if (cmd === 'get_metadata_stats') return STATS;
            if (cmd === 'get_metadata_preferences') return PREFS;
            return null;
        });

        const wrapper = mount(MetadataView);
        await flushPromises();

        expect(wrapper.text()).toContain('Alive Track');

        // Unmount component
        wrapper.unmount();
        isUnmounted = true;

        // Emit background event after unmount
        emitMockEvent('background-enrichment-status', {
            type: 'musicbrainz',
            status: 'waiting',
            message: 'Enrichment queue empty',
        });
        await flushPromises();

        expect(libraryCallsAfterUnmount).toBe(0);
    });

    it('MET-01 / PR-03: virtualizes track rows for large lists', async () => {
        const largeTracks: LibraryTrack[] = [];
        for (let i = 1; i <= 60; i++) {
            largeTracks.push(createTestTrack({ id: i, title: `Virtual Track ${i}` }));
        }

        mockInvoke((cmd) => {
            if (cmd === 'get_library') return {
                tracks: largeTracks,
                total: largeTracks.length, offset: 0, limit: 500, has_more: false,
            };
            if (cmd === 'get_metadata_stats') return { ...STATS, total_tracks: 60 };
            if (cmd === 'get_metadata_preferences') return PREFS;
            return null;
        });

        const wrapper = mount(MetadataView);
        await flushPromises();

        // 60 total tracks, but virtual window only renders a bounded subset
        const rows = wrapper.findAll('.track-row');
        expect(rows.length).toBeLessThan(60);
        expect(rows.length).toBeGreaterThan(0);
        expect(wrapper.text()).toContain('Virtual Track 1');
    });

    it('80c: shows both frozen values and never invents absent fields', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'get_library') return {
                tracks: [createTestTrack({ id: 1, title: 'Review Track' })],
                total: 1, offset: 0, limit: 500, has_more: false,
            };
            if (cmd === 'get_metadata_stats') return STATS;
            if (cmd === 'get_metadata_preferences') return PREFS;
            if (cmd === 'list_metadata_reviews') return [
                {
                    id: 10,
                    track_id: 1,
                    field: 'artist',
                    service_id: 2,
                    service_name: 'deezer',
                    account_id: null,
                    account_name: null,
                    service_track_id: 'dz-10',
                    local_value: 'Local Artist',
                    provider_value: 'Provider Artist',
                    status: 'pending',
                    resolved_value: null,
                    created_at: '2026-11-28 10:00:00',
                    updated_at: '2026-11-28 10:00:00',
                    resolved_at: null,
                },
                {
                    id: 11,
                    track_id: 1,
                    field: 'year',
                    service_id: 3,
                    service_name: 'qobuz',
                    account_id: 4,
                    account_name: 'Main account',
                    service_track_id: 'qb-11',
                    local_value: '1999',
                    provider_value: '2005',
                    status: 'pending',
                    resolved_value: null,
                    created_at: '2026-11-28 10:00:00',
                    updated_at: '2026-11-28 10:00:00',
                    resolved_at: null,
                },
            ];
            return null;
        });

        const wrapper = mount(MetadataView);
        await flushPromises();
        expect(wrapper.find('[data-testid="metadata-review-count"]').text()).toBe('2');

        await wrapper.find('[data-testid="open-metadata-reviews"]').trigger('click');
        await flushPromises();

        const modal = document.body.querySelector('[data-testid="metadata-reviews-modal"]');
        expect(modal).not.toBeNull();
        const text = modal?.textContent ?? '';
        expect(text).toContain('Artist');
        expect(text).toContain('Year');
        expect(text).toContain('Local Artist');
        expect(text).toContain('Provider Artist');
        expect(text).toContain('1999');
        expect(text).toContain('2005');
        expect(text).toContain('deezer');
        expect(text).toContain('qobuz');
        expect(text).toContain('Main account');
        // Ni cuentas ausentes ni valores de decisión se inventan.
        expect(text).not.toContain('null');
        expect(text).not.toContain('undefined');
    });

    it('80c: accepting the provider rewrites the catalog and keeps the trace visible', async () => {
        let libraryCalls = 0;
        let resolveArgs: unknown = null;
        let pendingReviews: Array<Record<string, unknown>> = [
            {
                id: 12,
                track_id: 1,
                field: 'album',
                service_id: 2,
                service_name: 'deezer',
                account_id: null,
                account_name: null,
                service_track_id: 'dz-12',
                local_value: 'Local Album',
                provider_value: 'Provider Album',
                status: 'pending',
                resolved_value: null,
                created_at: '2026-11-28 10:00:00',
                updated_at: '2026-11-28 10:00:00',
                resolved_at: null,
            },
        ];
        const closedReview = {
            ...pendingReviews[0],
            status: 'resolved_provider',
            resolved_value: 'Provider Album',
            resolved_at: '2026-11-28 10:05:00',
        };

        mockInvoke((cmd, args) => {
            if (cmd === 'get_library') {
                libraryCalls++;
                return {
                    tracks: [createTestTrack({ id: 1, title: 'Review Track' })],
                    total: 1, offset: 0, limit: 500, has_more: false,
                };
            }
            if (cmd === 'get_metadata_stats') return STATS;
            if (cmd === 'get_metadata_preferences') return PREFS;
            if (cmd === 'list_metadata_reviews') {
                const status = (args as { status?: string } | undefined)?.status ?? 'pending';
                if (status === 'closed') return [closedReview];
                return pendingReviews;
            }
            if (cmd === 'resolve_metadata_reviews') {
                resolveArgs = args;
                pendingReviews = [];
                return [{
                    id: 12,
                    track_id: 1,
                    field: 'album',
                    status: 'resolved_provider',
                    resolved_value: 'Provider Album',
                }];
            }
            return null;
        });

        const wrapper = mount(MetadataView);
        await flushPromises();
        const callsBeforeOpen = libraryCalls;

        await wrapper.find('[data-testid="open-metadata-reviews"]').trigger('click');
        await flushPromises();

        const accept = document.body.querySelector(
            '[data-testid="metadata-review-accept-provider"]',
        ) as HTMLButtonElement;
        accept.click();
        await flushPromises();
        await flushPromises();

        expect(resolveArgs).toEqual({
            decisions: [{ reviewId: 12, resolution: 'accept_provider' }],
        });
        expect(libraryCalls).toBe(callsBeforeOpen + 1);
        expect(document.body.textContent).toContain(
            'Review #12 — Accepted provider value: Provider Album',
        );

        const filter = document.body.querySelector(
            '[data-testid="metadata-review-filter"]',
        ) as HTMLSelectElement;
        filter.value = 'closed';
        filter.dispatchEvent(new Event('change'));
        await flushPromises();

        const trace = document.body.querySelector('[data-testid="metadata-review-trace"]');
        expect(trace?.textContent).toContain('Accepted provider value');
        expect(trace?.textContent).toContain('Provider Album');
        expect(trace?.textContent).toContain('2026-11-28 10:05:00');
        expect(document.body.querySelector('[data-testid="metadata-review-accept-provider"]')).toBeNull();
    });
});
