/**
 * MetadataView.spec.ts
 * Component tests for the fully-wired Metadata tab: quality report with real
 * numbers, auto-fix tools, file↔DB comparison, batch operations, exports.
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { mount, flushPromises } from '@vue/test-utils';
import MetadataView from '@/views/MetadataView.vue';
import EmptyState from '@/components/ui/EmptyState.vue';
import ErrorMessage from '@/components/ui/ErrorMessage.vue';
import { useDialog, useToast } from '@/composables/useToast';
import {
    onLibraryPagesInvalidated,
    resetLibraryPageInvalidationForTests,
} from '@/composables/libraryCacheInvalidation';
import { mockInvoke, resetMocks, emitMockEvent } from '../setup';
import type { LibraryTrack } from '@/api/types';
import { capitalizeArtistName, standardizeFeaturing, stripJunkFromTitle } from '@/utils/metadataFixes';

const mockRouterPush = vi.fn();

vi.mock('vue-router', () => ({
    useRouter: () => ({ push: mockRouterPush, replace: vi.fn() }),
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

function bodyButton(selector: string): HTMLButtonElement {
    const button = document.body.querySelector<HTMLButtonElement>(selector);
    if (!button) throw new Error(`no element matches ${selector}`);
    return button;
}

describe('MetadataView (fully wired tab)', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
        document.body.innerHTML = '';
    });

    const metadataFixCases = [
        {
            label: 'comparison modal diffs file tags against the database and adopts on click',
            async run() {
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
                // Diff row shows both sides and explicit Differs column
                expect(modalEl!.textContent).toContain('File Title');
                const headers = Array.from(modalEl!.querySelectorAll('thead th')).map(th => th.textContent?.trim());
                expect(headers[3]).toBe('Differs');

                const titleRow = modalEl!.querySelector('[data-testid="comparison-diff-row"][data-diff-field="Title"]') as HTMLTableRowElement;
                const artistRow = modalEl!.querySelector('[data-testid="comparison-diff-row"][data-diff-field="Artist"]') as HTMLTableRowElement;
                expect(titleRow.getAttribute('data-differs')).toBe('true');
                expect(titleRow.querySelector('[data-testid="comparison-diff-cell"] .app-icon')?.textContent?.trim()).toBe('warning');
                expect(titleRow.querySelector('[data-testid="comparison-diff-cell"]')?.textContent?.replace('warning', '').trim()).toBe('Differs');
                expect(artistRow.getAttribute('data-differs')).toBe('false');
                expect(artistRow.querySelector('[data-testid="comparison-diff-cell"] .app-icon')?.textContent?.trim()).toBe('check');
                expect(artistRow.querySelector('[data-testid="comparison-diff-cell"]')?.textContent?.replace('check', '').trim()).toBe('Same');
                expect(modalEl!.textContent).toMatch(/see the Differs column for mismatches/);

                // Adopt the file value for Title (first differing row)
                const diffRow = titleRow;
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
            },
        },
        {
            label: '"Fix Common Issues" strips junk suffixes from selected titles via batch_update_track_metadata',
            async run() {
                const batchCalls: Array<{ items: Array<{ trackId: number; metadata: Record<string, unknown> }> }> = [];
                let singleUpdateCalls = 0;
                mockInvoke((cmd, args) => {
                    if (cmd === 'get_library') return {
                        tracks: [createTestTrack({ id: 4, title: 'Dirty Song (Official Audio)' })],
                        total: 1, offset: 0, limit: 500, has_more: false,
                    };
                    if (cmd === 'get_metadata_stats') return STATS;
                    if (cmd === 'get_metadata_preferences') return PREFS;
                    if (cmd === 'update_track_metadata') {
                        singleUpdateCalls++;
                        return createTestTrack();
                    }
                    if (cmd === 'batch_update_track_metadata') {
                        const a = args as { items: Array<{ trackId: number; metadata: Record<string, unknown> }> };
                        batchCalls.push(a);
                        return { updated: a.items.length, failed: 0, errors: [] };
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

                // PL-15: nothing is written until the preview is confirmed
                expect(batchCalls.length).toBe(0);
                bodyButton('[data-testid="fix-preview-confirm"]').click();
                await flushPromises();

                expect(singleUpdateCalls).toBe(0);
                expect(batchCalls.length).toBe(1);
                expect(batchCalls[0].items.length).toBe(1);
                expect(batchCalls[0].items[0].trackId).toBe(4);
                expect(batchCalls[0].items[0].metadata.title).toBe('Dirty Song');
            },
        },
        {
            label: 'Fix Selected runs the native job on the selection and reports its failures',
            async run() {
                let selection: unknown;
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
                    if (cmd === 'start_library_enrichment') {
                        selection = args;
                        return {
                            jobId: 'j', mode: 'selection', status: 'completed',
                            totalTracks: 2, processedTracks: 2, modifiedTracks: 1, failedTracks: 1,
                            items: [{ trackId: 2, error: 'MusicBrainz is offline' }],
                        };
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
                expect(selection).toEqual({ mode: 'selection', trackIds: [1, 2] });
                const errors = useToast().toasts.value.filter((toast) => toast.type === 'error');
                expect(errors.map(({ title, description }) => [title, description])).toEqual([
                    ['Enriched 1 of 2 tracks, 1 failed', 'MusicBrainz is offline'],
                ]);
            },
        },
    ];

    it.each(metadataFixCases)('$label', async ({ run }) => {
        await run();
    });
});

describe('S200: Last.fm API key + full tag visibility', () => {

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

        // 60 total tracks, viewport 800px, row 64px, overscan 5:
        // ceil(800 / 64) + 5 = 18 rendered rows.
        const rows = wrapper.findAll('.track-row');
        expect(rows.length).toBe(18);
        expect(wrapper.text()).toContain('Virtual Track 1');
        expect(wrapper.text()).not.toContain('Virtual Track 40');

        // Scroll far enough that the window reaches a later track.
        const list = wrapper.find('.track-list');
        (list.element as HTMLElement).scrollTop = 40 * 64;
        await list.trigger('scroll');
        await flushPromises();

        expect(wrapper.text()).toContain('Virtual Track 40');
    });
});

describe('tarjeta de filtros a todo el ancho (Stitch 09)', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
        document.body.innerHTML = '';
    });

    it('filtros, orden y búsqueda viven fuera del panel de pistas y la barra por lotes solo aparece con selección', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'get_library') return { tracks: [createTestTrack({ id: 1 })], total: 1, offset: 0, limit: 500, has_more: false };
            if (cmd === 'get_metadata_stats') return STATS;
            if (cmd === 'get_metadata_preferences') return PREFS;
            return null;
        });
        const wrapper = mount(MetadataView);
        await flushPromises();

        const panel = wrapper.find('.track-selector');
        expect(panel.exists()).toBe(true);
        // El orden y la búsqueda están en la tarjeta superior, no en el panel izquierdo.
        expect(wrapper.find('select[aria-label="Sort tracks by"]').exists()).toBe(true);
        expect(panel.find('select[aria-label="Sort tracks by"]').exists()).toBe(false);
        expect(wrapper.find('[data-testid="open-metadata-reviews"]').exists()).toBe(true);
        expect(panel.find('[data-testid="open-metadata-reviews"]').exists()).toBe(false);
        expect(panel.find('.batch-toolbar').exists()).toBe(false);

        await wrapper.find('.track-row').trigger('click');
        await flushPromises();
        expect(panel.find('.batch-toolbar').exists()).toBe(true);
    });
});

describe('filtros de huecos en el servidor (PL-13)', () => {
    it('«No art» pide a query_library las pistas sin portada de toda la biblioteca', async () => {
        const queries: Array<Record<string, unknown>> = [];
        mockInvoke((cmd, args) => {
            if (cmd === 'get_library') return { tracks: [createTestTrack({ id: 1 })], total: 1, offset: 0, limit: 500, has_more: false };
            if (cmd === 'query_library') {
                queries.push((args as { query: Record<string, unknown> }).query);
                return { tracks: [createTestTrack({ id: 7, cover_art_url: null })], total: 1, offset: 0, limit: 500, has_more: false };
            }
            if (cmd === 'get_metadata_stats') return STATS;
            if (cmd === 'get_metadata_preferences') return PREFS;
            return null;
        });
        const wrapper = mount(MetadataView);
        await flushPromises();
        await wrapper.find('[data-testid="metadata-filter-no-art"]').trigger('click');
        await flushPromises();
        await vi.waitFor(() => expect(queries.length).toBeGreaterThan(0));
        expect(queries[queries.length - 1].metadataIssues).toEqual(['missing_art']);
        expect(queries[queries.length - 1].text).toBe(null);
    });
});

describe('vaciar un campo (PL-18)', () => {
    it('vaciar el género lo manda en clear y no como omitido', async () => {
        const updates: Array<Record<string, unknown>> = [];
        mockInvoke((cmd, args) => {
            if (cmd === 'get_library') return { tracks: [createTestTrack({ id: 1, genre: 'Rock', file_path: null })], total: 1, offset: 0, limit: 500, has_more: false };
            if (cmd === 'update_track_metadata') {
                updates.push((args as { metadata: Record<string, unknown> }).metadata);
                return createTestTrack({ id: 1, genre: null as unknown as string, file_path: null });
            }
            if (cmd === 'get_metadata_stats') return STATS;
            if (cmd === 'get_metadata_preferences') return PREFS;
            return null;
        });
        const wrapper = mount(MetadataView);
        await flushPromises();
        await wrapper.find('.track-row').trigger('click');
        await flushPromises();
        await wrapper.find('input[placeholder="Rock, Pop..."]').setValue('');
        await wrapper.findAll('button').find(b => b.text().trim() === 'Save Changes')!.trigger('click');
        await flushPromises();
        expect(updates).toHaveLength(1);
        expect(updates[0].clear).toEqual(['genre']);
        expect(updates[0].genre).toBeUndefined();
    });
});

describe('selección por rango (#747)', () => {
    it('Shift+clic marca el rango y Ctrl+clic alterna una sola', async () => {
        resetMocks();
        mockInvoke((cmd) => {
            if (cmd === 'get_library') {
                return { tracks: [1, 2, 3].map(id => createTestTrack({ id })), total: 3, offset: 0, limit: 500, has_more: false };
            }
            if (cmd === 'get_metadata_stats') return STATS;
            if (cmd === 'get_metadata_preferences') return PREFS;
            return null;
        });
        const wrapper = mount(MetadataView);
        await flushPromises();
        const rows = wrapper.findAll('.track-row');
        const checked = () => rows.map(r => (r.find('input[type="checkbox"]').element as HTMLInputElement).checked);

        await rows[0].trigger('click');
        await rows[2].trigger('click', { shiftKey: true });
        expect(checked()).toEqual([true, true, true]);

        await rows[1].trigger('click', { ctrlKey: true });
        expect(checked()).toEqual([true, false, true]);
    });
});

describe('WP-14 metadata fixes', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
        document.body.innerHTML = '';
    });

    type Call = { cmd: string; args: Record<string, unknown> };

    function mockLibrary(rows: () => LibraryTrack[], extra: (cmd: string, args: Record<string, unknown>) => unknown = () => undefined) {
        const calls: Call[] = [];
        mockInvoke((cmd, args) => {
            const payload = (args ?? {}) as Record<string, unknown>;
            calls.push({ cmd, args: payload });
            const custom = extra(cmd, payload);
            if (custom !== undefined) return custom;
            if (cmd === 'ediciones_de_pista') return [];
            if (cmd === 'get_library') return { tracks: rows(), total: rows().length, offset: 0, limit: 500, has_more: false };
            if (cmd === 'get_metadata_stats') return STATS;
            if (cmd === 'get_metadata_preferences') return PREFS;
            if (cmd === 'pick_save_file_path') return { path: '/Users/tardis/Music/metadata-export.json', grantToken: 'grant-meta-1' };
            return null;
        });
        return calls;
    }

    async function mountView() {
        const wrapper = mount(MetadataView);
        await flushPromises();
        return wrapper;
    }

    const titleInput = (wrapper: ReturnType<typeof mount>) =>
        wrapper.find<HTMLInputElement>('[data-testid="edit-title"]');
    const composerInput = (wrapper: ReturnType<typeof mount>) =>
        wrapper.findAll('label').find(l => l.text() === 'Composer')!.element.parentElement!.querySelector('input')!;
    const buttonByText = (wrapper: ReturnType<typeof mount>, text: string) =>
        wrapper.findAll('button').find(b => b.text().trim() === text)!;

    const two = () => [
        createTestTrack({ id: 1, title: 'Alpha', metadata_score: 90 }),
        createTestTrack({ id: 2, title: 'Beta', metadata_score: 50 }),
    ];

    it('PL-04: the row menu acts on its row, and a closed menu leaves no target behind', async () => {
        mockLibrary(two);
        const wrapper = await mountView();
        const rows = wrapper.findAll('.track-row');

        await rows[0].trigger('click');
        await rows[1].trigger('contextmenu');
        await flushPromises();
        bodyButton('[data-testid="metadata-context-edit"]').click();
        await flushPromises();
        expect(titleInput(wrapper).element.value).toBe('Beta');

        await rows[1].trigger('contextmenu');
        window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
        await flushPromises();
        await rows[0].trigger('click', { ctrlKey: true });
        await rows[1].trigger('click', { ctrlKey: true });
        await flushPromises();
        await buttonByText(wrapper, 'Fetch from MusicBrainz').trigger('click');
        await flushPromises();
        expect(titleInput(wrapper).element.value).toBe('Alpha');
    });

    it('PL-07: batch AcoustID invokes batch_identify_audio once and only fills missing MBIDs with score >= 0.9', async () => {
        const calls = mockLibrary(
            () => [
                createTestTrack({ id: 1, musicbrainz_id: null, file_path: '/music/sure.flac' }),
                createTestTrack({ id: 2, musicbrainz_id: null, file_path: '/music/guess.flac' }),
                createTestTrack({ id: 3, musicbrainz_id: 'mbid-3' }),
            ],
            (cmd, args) => {
                if (cmd === 'batch_identify_audio') {
                    const paths = (args.filePaths as string[]) ?? [];
                    emitMockEvent('syncify:progress', {
                        operation: 'acoustid',
                        id: 'batch-1',
                        status: 'progress',
                        current: 1,
                        total: paths.length,
                        percentage: 50,
                        message: 'Identifying 1/2',
                    });
                    return {
                        success: true,
                        data: {
                            batch_id: 'batch-1',
                            total: paths.length,
                            identified: 2,
                            failed: 0,
                            results: paths.map((filePath, index) => ({
                                index,
                                file_path: filePath,
                                success: true,
                                matches: [{
                                    recording_id: 'rec',
                                    title: 'Other title',
                                    score: filePath === '/music/sure.flac' ? 0.97 : 0.4,
                                }],
                                error: null,
                            })),
                        },
                    };
                }
                if (cmd === 'apply_musicbrainz_match') return true;
                return undefined;
            },
        );
        const wrapper = await mountView();
        for (const box of wrapper.findAll('.track-row input[type="checkbox"]')) await box.trigger('click');
        await wrapper.findAll('button').find(b => b.text().includes('Auto-Fix'))!.trigger('click');
        await buttonByText(wrapper, 'Analyze Selected').trigger('click');
        await flushPromises();

        expect(calls.filter(c => c.cmd === 'identify_audio')).toHaveLength(0);
        const batchCalls = calls.filter(c => c.cmd === 'batch_identify_audio');
        expect(batchCalls).toHaveLength(1);
        expect(batchCalls[0].args).toEqual({
            filePaths: ['/music/sure.flac', '/music/guess.flac'],
        });
        expect(calls.filter(c => c.cmd === 'apply_musicbrainz_match').map(c => c.args)).toEqual([
            { trackId: 1, recordingId: 'rec', onlyIfMissing: true },
        ]);
        expect(calls.filter(c => c.cmd === 'update_track_metadata')).toEqual([]);
    });

    it('PL-09: editor fields are filled from the selected row, not carried over', async () => {
        const { activeDialog, resolveDialog } = useDialog();
        mockLibrary(() => [
            createTestTrack({ id: 1, title: 'Alpha', record_label: 'Label A' }),
            createTestTrack({ id: 2, title: 'Beta' }),
        ]);
        const wrapper = await mountView();
        const rows = wrapper.findAll('.track-row');
        const rowOf = (title: string) => rows.find(r => r.text().includes(title))!;
        const labelInput = () =>
            wrapper.findAll('label').find(l => l.text() === 'Label')!.element.parentElement!.querySelector('input')!;

        await rowOf('Alpha').trigger('click');
        await flushPromises();
        expect(labelInput().value).toBe('Label A');
        composerInput(wrapper).value = 'Someone';
        composerInput(wrapper).dispatchEvent(new Event('input'));
        await flushPromises();

        await rowOf('Beta').trigger('click');
        await flushPromises();
        expect(activeDialog.value?.confirmLabel).toBe('Discard changes');
        resolveDialog('confirm');
        await flushPromises();
        expect(composerInput(wrapper).value).toBe('');
        expect(labelInput().value).toBe('');
    });

    it('guards track switch, clearSelection, and selectAll when dirty, and passes through when clean', async () => {
        const { activeDialog, dialogQueue, resolveDialog } = useDialog();
        mockLibrary(() => [
            createTestTrack({ id: 1, title: 'Alpha', record_label: 'Label A' }),
            createTestTrack({ id: 2, title: 'Beta', record_label: 'Label B' }),
        ]);
        const wrapper = await mountView();
        const rows = wrapper.findAll('.track-row');
        const rowOf = (title: string) => rows.find(r => r.text().includes(title))!;

        // Clean switch completes immediately with zero prompts
        await rowOf('Alpha').trigger('click');
        await flushPromises();
        await rowOf('Beta').trigger('click');
        await flushPromises();
        expect(dialogQueue.value).toHaveLength(0);
        expect(titleInput(wrapper).element.value).toBe('Beta');
        expect(wrapper.find('[data-testid="metadata-unsaved-indicator"]').exists()).toBe(false);

        // Dirty edit shows indicator and cancel keeps edits intact
        await titleInput(wrapper).setValue('Beta Edited');
        await flushPromises();
        expect(wrapper.find('[data-testid="metadata-unsaved-indicator"]').exists()).toBe(true);

        await rowOf('Alpha').trigger('click');
        await flushPromises();
        expect(activeDialog.value?.confirmLabel).toBe('Discard changes');
        expect(activeDialog.value?.cancelLabel).toBe('Keep editing');
        resolveDialog(null);
        await flushPromises();
        expect(titleInput(wrapper).element.value).toBe('Beta Edited');

        // Select all prompts when dirty; canceling keeps current edit
        const selectAllBtn = wrapper.findAll('button').find(b => b.text().trim() === 'Select All')!;
        await selectAllBtn.trigger('click');
        await flushPromises();
        expect(activeDialog.value?.confirmLabel).toBe('Discard changes');
        resolveDialog(null);
        await flushPromises();
        expect(titleInput(wrapper).element.value).toBe('Beta Edited');

        // Clear selection prompts when dirty; confirming clears selection
        const clearBtn = wrapper.findAll('button').find(b => b.text().trim() === 'Clear')!;
        await clearBtn.trigger('click');
        await flushPromises();
        expect(activeDialog.value?.confirmLabel).toBe('Discard changes');
        resolveDialog('confirm');
        await flushPromises();
        expect(wrapper.find('[data-testid="metadata-unsaved-indicator"]').exists()).toBe(false);
    });

    it('PL-11: a background refresh keeps unsaved edits, even if the track left the page', async () => {
        let rows = [createTestTrack({ id: 1, title: 'Alpha', genre: 'Rock' })];
        const calls = mockLibrary(() => rows);
        const wrapper = await mountView();
        await wrapper.find('.track-row').trigger('click');
        await flushPromises();
        await titleInput(wrapper).setValue('My unsaved title');
        const genre = () => wrapper.find<HTMLInputElement>('input[placeholder="Rock, Pop..."]').element.value;
        const loads = () => calls.filter(c => c.cmd === 'get_library').length;
        const refresh = async (expected: number) => {
            emitMockEvent('background-enrichment-status', { type: 'musicbrainz', status: 'waiting', message: 'done' });
            await vi.waitFor(() => expect(loads()).toBe(expected), { timeout: 3000 });
            await flushPromises();
        };

        rows = [createTestTrack({ id: 1, title: 'Alpha', genre: 'Jazz' })];
        await refresh(2);
        expect(titleInput(wrapper).element.value).toBe('My unsaved title');
        expect(genre()).toBe('Jazz');

        rows = [createTestTrack({ id: 9, title: 'Elsewhere' })];
        await refresh(3);
        expect(titleInput(wrapper).element.value).toBe('My unsaved title');

        // The held row is still part of the selection
        await wrapper.findAll('button').find(b => b.text().includes('Export'))!.trigger('click');
        await flushPromises();
        const exported = JSON.parse(String(calls.find(c => c.cmd === 'write_text_file')!.args.contents)) as Array<{ id: number }>;
        expect(exported.map(item => item.id)).toEqual([1]);
    });

    it('PL-49: a disambiguated row edits its canonical title and saving something else leaves it alone', async () => {
        const calls = mockLibrary(() => [
            createTestTrack({ id: 1, title: 'Song', display_title: 'Song (Live)', file_path: null }),
        ]);
        const wrapper = await mountView();
        await wrapper.find('.track-row').trigger('click');
        await flushPromises();
        expect(titleInput(wrapper).element.value).toBe('Song');

        await buttonByText(wrapper, 'Save Changes').trigger('click');
        await flushPromises();
        const save = calls.find(c => c.cmd === 'update_track_metadata')!;
        expect((save.args.metadata as Record<string, unknown>).title).toBeUndefined();
    });

    it('X-09/PL-58: keeps the server matches the old client filter dropped', async () => {
        mockLibrary(
            () => [createTestTrack({ id: 1 })],
            (cmd) => (cmd === 'query_library'
                ? { tracks: [createTestTrack({ id: 7, title: 'Halo', artist_name: 'Beyoncé' })], total: 1, offset: 0, limit: 500, has_more: false }
                : undefined),
        );
        const wrapper = await mountView();
        await wrapper.find('input[placeholder="Search tracks..."]').setValue('beyonce halo');
        await vi.waitFor(() => expect(wrapper.findAll('.track-row').map(r => r.find('p').text())).toEqual(['Halo']), { timeout: 3000 });
    });

    it('X-11: a search with no results is not reported as an empty library', async () => {
        const calls = mockLibrary(
            () => [createTestTrack({ id: 1 })],
            (cmd) => (cmd === 'query_library' ? { tracks: [], total: 0, offset: 0, limit: 500, has_more: false } : undefined),
        );
        const wrapper = await mountView();
        await wrapper.find('input[placeholder="Search tracks..."]').setValue('zzzz');
        await vi.waitFor(() => expect(calls.some(c => c.cmd === 'query_library')).toBe(true), { timeout: 3000 });
        await flushPromises();
        expect(wrapper.find('[data-testid="metadata-no-matches"]').exists()).toBe(true);
        expect(wrapper.find('[data-testid="metadata-empty-library"]').exists()).toBe(false);

        // Clearing the search is still not an empty library while the reload waits
        await wrapper.find('input[placeholder="Search tracks..."]').setValue('');
        expect(wrapper.find('[data-testid="metadata-empty-library"]').exists()).toBe(false);
    });

    it('PL-15: re-casing and «feat.» leave stylised names and recordings alone', () => {
        for (const name of ['BJÖRK', 'AC/DC', 'deadmau5', 'MGMT', 'Sigur Rós']) {
            expect(capitalizeArtistName(name)).toBe(name);
        }
        expect(capitalizeArtistName('SIGUR RÓS')).toBe('Sigur Rós');
        expect(capitalizeArtistName('the beatles')).toBe('The Beatles');
        expect(standardizeFeaturing('Song (ft. X)')).toBe('Song (feat. X)');
        expect(standardizeFeaturing('Song feat.. X')).toBe('Song feat.. X');
        expect(standardizeFeaturing('Song feat X')).toBe('Song feat. X');
        expect(standardizeFeaturing('Defeat ft')).toBe('Defeat ft');
        for (const title of ['Song (Official Remix)', 'Song (Video Edit)', 'Song (Audio Mix)']) {
            expect(stripJunkFromTitle(title)).toBe(title);
        }
        expect(stripJunkFromTitle('Song (Official Music Video) [HD]')).toBe('Song');
        for (const title of ['6 Ft Deep', '30000 ft Above']) {
            expect(standardizeFeaturing(title)).toBe(title);
        }
    });

    const missingRow = (overrides: Partial<LibraryTrack> = {}) => createTestTrack({
        id: 5,
        title: 'Song',
        artist_name: 'Track Artist',
        album_artist_name: 'Various Artists',
        musicbrainz_id: null,
        genre: null as unknown as string,
        release_year: null as unknown as number,
        record_label: 'Label M',
        composer: 'Composer M',
        file_size_bytes: 2048,
        file_path: '/music/va.flac',
        ...overrides,
    });

    async function openMissing(wrapper: ReturnType<typeof mount>) {
        await wrapper.find('[data-testid="metadata-filter-missing"]').trigger('click');
        await flushPromises();
        await wrapper.find('.track-row').trigger('click');
        await flushPromises();
    }

    const fieldByLabel = (wrapper: ReturnType<typeof mount>, label: string) =>
        wrapper.findAll('label').find(l => l.text() === label)!.element.parentElement!.querySelector('input')!.value;

    it.each([['Various Artists'], [null]])(
        'saving an untouched «missing metadata» row keeps the file artists (library album artist: %s)',
        async (libraryAlbumArtist) => {
            const calls = mockLibrary(() => [], (cmd) => {
                if (cmd === 'get_tracks_needing_metadata') return [missingRow({ album_artist_name: libraryAlbumArtist })];
                if (cmd === 'get_track_detail' || cmd === 'get_library_track_detail') return { track: missingRow() };
                if (cmd === 'read_track_tags') {
                    return {
                        file_path: '/music/va.flac',
                        all_tags: { ARTIST: ['Lead', 'Guest'], ALBUMARTIST: ['Various Artists'], ALBUM: ['Test Album'], TITLE: ['Song'], STYLE: ['Soul', 'Funk'] },
                    };
                }
                if (cmd === 'write_track_tags') return { tags_match: true };
                return undefined;
            });
            const wrapper = await mountView();
            await openMissing(wrapper);
            expect(fieldByLabel(wrapper, 'Label')).toBe('Label M');
            expect(fieldByLabel(wrapper, 'Composer')).toBe('Composer M');

            await buttonByText(wrapper, 'Save Changes').trigger('click');
            await flushPromises();

            const write = calls.find(c => c.cmd === 'write_track_tags')!;
            const tags = (write.args.tags ?? write.args.metadata) as Record<string, unknown>;
            expect([tags.album_artist, tags.artists, tags.style]).toEqual(['Various Artists', ['Lead', 'Guest'], 'Soul; Funk']);
        },
    );

    it('PL-10: «Apply Match» puts the re-read library row back, not a half-mapped one', async () => {
        const calls = mockLibrary(
            () => [createTestTrack({ id: 1, musicbrainz_id: null })],
            (cmd) => {
                if (cmd === 'match_musicbrainz') return [{ recordingId: 'rec', title: 'Test Track', artist: 'Test Artist', score: 95, source: 'musicbrainz' }];
                if (cmd === 'apply_musicbrainz_match') return true;
                if (cmd === 'get_track_detail' || cmd === 'get_library_track_detail') return { track: createTestTrack({ id: 1, musicbrainz_id: 'rec' }) };
                return undefined;
            },
        );
        const wrapper = await mountView();
        await wrapper.find('.track-row').trigger('contextmenu');
        await flushPromises();
        bodyButton('[data-testid="metadata-context-fetch-musicbrainz"]').click();
        await flushPromises();
        Array.from(document.body.querySelectorAll('button')).find(b => b.textContent?.trim() === 'Apply Match')!.click();
        await flushPromises();

        expect(calls.some(c => c.cmd === 'apply_musicbrainz_match')).toBe(true);
        expect(wrapper.find('.track-row').findAll('p').map(p => p.text())).toEqual(['Test Track', 'Test Artist']);
        expect(wrapper.find('[data-testid="read-file-tags"]').attributes('disabled')).toBeUndefined();
    });

    it('PL-19: a slow reply for an older query does not replace the newer one', async () => {
        const pending: Array<(page: unknown) => void> = [];
        mockLibrary(
            () => [createTestTrack({ id: 1 })],
            (cmd) => (cmd === 'query_library' ? new Promise(resolve => pending.push(resolve)) : undefined),
        );
        const page = (title: string) => ({ tracks: [createTestTrack({ id: 7, title })], total: 1, offset: 0, limit: 500, has_more: false });
        const wrapper = await mountView();
        const search = wrapper.find('input[placeholder="Search tracks..."]');

        await search.setValue('old');
        await vi.waitFor(() => expect(pending).toHaveLength(1), { timeout: 3000 });
        await search.setValue('new');
        await vi.waitFor(() => expect(pending).toHaveLength(2), { timeout: 3000 });
        pending[1](page('Newer'));
        await flushPromises();
        pending[0](page('Older'));
        await flushPromises();

        expect(wrapper.findAll('.track-row').map(r => r.find('p').text())).toEqual(['Newer']);
    });

    it('PL-15: a false positive can be left out of the preview', async () => {
        const calls = mockLibrary(
            () => [
                createTestTrack({ id: 1, title: 'One (Official Audio)' }),
                createTestTrack({ id: 2, title: 'Two (Official Audio)' }),
            ],
            (cmd, args) => {
                if (cmd === 'batch_update_track_metadata') {
                    const items = (args as { items: Array<{ trackId: number }> }).items;
                    return { updated: items.length, failed: 0, errors: [] };
                }
                return undefined;
            },
        );
        const wrapper = await mountView();
        for (const box of wrapper.findAll('.track-row input[type="checkbox"]')) await box.trigger('click');
        await wrapper.findAll('button').find(b => b.text().includes('Auto-Fix'))!.trigger('click');
        await buttonByText(wrapper, 'Apply Fixes').trigger('click');
        await flushPromises();
        document.body.querySelector<HTMLInputElement>('li input[type="checkbox"]')!.click();
        await flushPromises();
        bodyButton('[data-testid="fix-preview-confirm"]').click();
        await flushPromises();

        expect(calls.filter(c => c.cmd === 'update_track_metadata')).toEqual([]);
        const batchCalls = calls.filter(c => c.cmd === 'batch_update_track_metadata');
        expect(batchCalls).toHaveLength(1);
        const sentIds = (batchCalls[0].args.items as Array<{ trackId: number }>).map(i => i.trackId);
        expect(sentIds).toEqual([2]);
    });

    it('confirmCommonFixes sends 1 batch_update_track_metadata IPC call and invalidates library cache once', async () => {
        resetLibraryPageInvalidationForTests();
        const invalidations: string[] = [];
        const unsubscribe = onLibraryPagesInvalidated((reason) => invalidations.push(reason));

        try {
            const calls = mockLibrary(
                () => [
                    createTestTrack({ id: 11, title: 'Alpha (Official Video)' }),
                    createTestTrack({ id: 12, title: 'Beta (Official Audio)' }),
                    createTestTrack({ id: 13, title: 'Gamma (Lyric Video)' }),
                ],
                (cmd) => {
                    if (cmd === 'batch_update_track_metadata') {
                        return {
                            updated: 2,
                            failed: 1,
                            errors: [{ trackId: 13, error: 'Simulated failure' }],
                        };
                    }
                    return undefined;
                },
            );

            const wrapper = await mountView();
            const initialLoadCount = calls.filter(c => c.cmd === 'get_library').length;

            // Open Auto-Fix panel, then clear selection so Apply Fixes targets all filtered tracks
            const firstCheckbox = wrapper.find('.track-row input[type="checkbox"]');
            await firstCheckbox.trigger('click');
            await flushPromises();
            await wrapper.findAll('button').find(b => b.text().includes('Auto-Fix'))!.trigger('click');
            await firstCheckbox.trigger('click');
            await flushPromises();
            await buttonByText(wrapper, 'Apply Fixes').trigger('click');
            await flushPromises();
            bodyButton('[data-testid="fix-preview-confirm"]').click();
            await flushPromises();

            expect(calls.filter(c => c.cmd === 'update_track_metadata')).toHaveLength(0);
            const batchCalls = calls.filter(c => c.cmd === 'batch_update_track_metadata');
            expect(batchCalls).toHaveLength(1);
            expect((batchCalls[0].args.items as Array<{ trackId: number }>).map(i => i.trackId)).toEqual([11, 12, 13]);
            expect(invalidations).toEqual(['metadata']);
            expect(calls.filter(c => c.cmd === 'get_library').length).toBe(initialLoadCount + 1);
        } finally {
            unsubscribe();
            resetLibraryPageInvalidationForTests();
        }
    });

    it('saveBatchEdits sends 1 batch_update_track_metadata IPC call, invalidates cache once, reloads once, and clears selection', async () => {
        resetLibraryPageInvalidationForTests();
        const invalidations: string[] = [];
        const unsubscribe = onLibraryPagesInvalidated((reason) => invalidations.push(reason));

        try {
            const calls = mockLibrary(
                () => [
                    createTestTrack({ id: 21, title: 'First Track' }),
                    createTestTrack({ id: 22, title: 'Second Track' }),
                    createTestTrack({ id: 23, title: 'Third Track' }),
                ],
                (cmd) => {
                    if (cmd === 'batch_update_track_metadata') {
                        return { updated: 3, failed: 0, errors: [] };
                    }
                    return undefined;
                },
            );

            const wrapper = await mountView();
            const initialLoadCount = calls.filter(c => c.cmd === 'get_library').length;

            for (const box of wrapper.findAll('.track-row input[type="checkbox"]')) {
                await box.trigger('click');
            }
            await flushPromises();

            // Enable Album and Genre batch fields and populate inputs
            const albumToggle = wrapper.find('input[aria-label="Apply Album to selected tracks"]');
            const genreToggle = wrapper.find('input[aria-label="Apply Genre to selected tracks"]');
            await albumToggle.setValue(true);
            await genreToggle.setValue(true);
            await wrapper.find('input[placeholder="Album name..."]').setValue('Unified Album');
            await wrapper.find('input[placeholder="Rock, Pop..."]').setValue('Synthwave');
            await flushPromises();

            const saveBatchBtn = wrapper.findAll('button').find(b => b.text().includes('Save to All 3 Tracks'));
            expect(saveBatchBtn).toBeDefined();
            await saveBatchBtn!.trigger('click');
            await flushPromises();

            expect(calls.filter(c => c.cmd === 'update_track_metadata')).toHaveLength(0);
            const batchCalls = calls.filter(c => c.cmd === 'batch_update_track_metadata');
            expect(batchCalls).toHaveLength(1);
            expect(batchCalls[0].args.items).toEqual([
                { trackId: 21, metadata: { albumName: 'Unified Album', genre: 'Synthwave' } },
                { trackId: 22, metadata: { albumName: 'Unified Album', genre: 'Synthwave' } },
                { trackId: 23, metadata: { albumName: 'Unified Album', genre: 'Synthwave' } },
            ]);
            expect(invalidations).toEqual(['metadata']);
            expect(calls.filter(c => c.cmd === 'get_library').length).toBe(initialLoadCount + 1);
            // Selection cleared after batch save
            expect(wrapper.findAll('.track-row input[type="checkbox"]:checked')).toHaveLength(0);
        } finally {
            unsubscribe();
            resetLibraryPageInvalidationForTests();
        }
    });

    it('saveBatchEdits does not invalidate library cache or reload when updated is 0', async () => {
        resetLibraryPageInvalidationForTests();
        const invalidations: string[] = [];
        const unsubscribe = onLibraryPagesInvalidated((reason) => invalidations.push(reason));

        try {
            const calls = mockLibrary(
                () => [
                    createTestTrack({ id: 31, title: 'Track A' }),
                    createTestTrack({ id: 32, title: 'Track B' }),
                ],
                (cmd) => {
                    if (cmd === 'batch_update_track_metadata') {
                        return {
                            updated: 0,
                            failed: 2,
                            errors: [
                                { trackId: 31, error: 'Invalid' },
                                { trackId: 32, error: 'Invalid' },
                            ],
                        };
                    }
                    return undefined;
                },
            );

            const wrapper = await mountView();
            const initialLoadCount = calls.filter(c => c.cmd === 'get_library').length;

            for (const box of wrapper.findAll('.track-row input[type="checkbox"]')) {
                await box.trigger('click');
            }
            await flushPromises();

            await wrapper.find('input[aria-label="Apply Genre to selected tracks"]').setValue(true);
            await wrapper.find('input[placeholder="Rock, Pop..."]').setValue('Jazz');
            await flushPromises();

            const saveBatchBtn = wrapper.findAll('button').find(b => b.text().includes('Save to All 2 Tracks'));
            await saveBatchBtn!.trigger('click');
            await flushPromises();

            expect(calls.filter(c => c.cmd === 'batch_update_track_metadata')).toHaveLength(1);
            expect(invalidations).toEqual([]);
            expect(calls.filter(c => c.cmd === 'get_library').length).toBe(initialLoadCount);
        } finally {
            unsubscribe();
            resetLibraryPageInvalidationForTests();
        }
    });

    it('«Write to file» keeps every ARTIST value when the artist box is untouched', async () => {
        const calls = mockLibrary(
            () => [createTestTrack({ id: 1 })],
            (cmd) => {
                if (cmd === 'read_track_tags') return { file_path: '/music/test.flac', all_tags: { ARTIST: ['Lead', 'Guest'] } };
                if (cmd === 'write_track_tags') return { tags_match: true };
                return undefined;
            },
        );
        const wrapper = await mountView();
        await wrapper.find('.track-row').trigger('click');
        await flushPromises();
        await wrapper.find('[data-testid="read-file-tags"]').trigger('click');
        await flushPromises();
        await wrapper.find('[data-testid="write-file-tags"]').trigger('click');
        await flushPromises();

        const write = calls.find(c => c.cmd === 'write_track_tags')!;
        expect((write.args.tags as Record<string, unknown>).artists).toEqual(['Lead', 'Guest']);
    });

    it('a «missing metadata» row whose file is gone is shown as not downloaded and no file is written', async () => {
        const gone = () => missingRow({ download_status: 'not_downloaded', downloaded_from: 'tidal' });
        const calls = mockLibrary(() => [], (cmd) => {
            if (cmd === 'get_tracks_needing_metadata') return [gone()];
            if (cmd === 'get_library_track_detail') return { track: gone() };
            return undefined;
        });
        const wrapper = await mountView();
        await openMissing(wrapper);

        expect(wrapper.find('[data-testid="read-file-tags"]').attributes('disabled')).toBeDefined();
        expect(wrapper.find('button[title="Open Folder"]').exists()).toBe(false);
        await buttonByText(wrapper, 'Save Changes').trigger('click');
        await flushPromises();
        expect(calls.filter(c => c.cmd === 'read_track_tags' || c.cmd === 'write_track_tags')).toEqual([]);
    });
});

describe('MetadataView error and empty states', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
        document.body.innerHTML = '';
    });

    it('renders ErrorMessage with retry instead of empty library when initial load fails', async () => {
        let shouldFail = true;
        let loadCalls = 0;
        mockInvoke((cmd) => {
            if (cmd === 'get_library') {
                loadCalls++;
                if (shouldFail) throw new Error('database busy');
                return { tracks: [createTestTrack({ id: 1, title: 'Recovered Track' })], total: 1, offset: 0, limit: 500, has_more: false };
            }
            if (cmd === 'get_metadata_stats') return STATS;
            if (cmd === 'get_metadata_preferences') return PREFS;
            return null;
        });

        const wrapper = mount(MetadataView);
        await flushPromises();

        const errorContainer = wrapper.find('[data-testid="metadata-load-error"]');
        expect(errorContainer.exists()).toBe(true);
        expect(wrapper.find('[data-testid="metadata-empty-library"]').exists()).toBe(false);
        const errorComponent = errorContainer.findComponent(ErrorMessage);
        expect(errorComponent.exists()).toBe(true);
        expect(errorComponent.props('retryLabel')).toBe('Try Again');

        shouldFail = false;
        await wrapper.find('[data-testid="metadata-load-retry"]').trigger('click');
        await flushPromises();

        expect(loadCalls).toBe(2);
        expect(wrapper.find('[data-testid="metadata-load-error"]').exists()).toBe(false);
        expect(wrapper.findAll('.track-row')).toHaveLength(1);
    });

    it('keeps loaded tracks visible and shows retryable ErrorMessage when background refresh fails', async () => {
        let shouldFail = false;
        let loadCalls = 0;
        mockInvoke((cmd) => {
            if (cmd === 'get_library') {
                loadCalls++;
                if (shouldFail) throw new Error('refresh timeout');
                return { tracks: [createTestTrack({ id: 1, title: 'Visible Track' })], total: 1, offset: 0, limit: 500, has_more: false };
            }
            if (cmd === 'get_metadata_stats') return STATS;
            if (cmd === 'get_metadata_preferences') return PREFS;
            return null;
        });

        const wrapper = mount(MetadataView);
        await flushPromises();
        expect(wrapper.findAll('.track-row')).toHaveLength(1);

        shouldFail = true;
        emitMockEvent('background-enrichment-status', { type: 'musicbrainz', status: 'waiting', message: 'done' });
        await vi.waitFor(() => expect(loadCalls).toBe(2), { timeout: 3000 });
        await flushPromises();

        expect(wrapper.find('[data-testid="metadata-refresh-error"]').exists()).toBe(true);
        expect(wrapper.findAll('.track-row')).toHaveLength(1);

        shouldFail = false;
        await wrapper.find('[data-testid="metadata-load-retry"]').trigger('click');
        await flushPromises();

        expect(loadCalls).toBe(3);
        expect(wrapper.find('[data-testid="metadata-refresh-error"]').exists()).toBe(false);
        expect(wrapper.findAll('.track-row')).toHaveLength(1);
    });

    it('routes to /accounts from the unfiltered empty library state and resets filters from filtered empty state', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'get_library' || cmd === 'query_library') {
                return { tracks: [], total: 0, offset: 0, limit: 500, has_more: false };
            }
            if (cmd === 'get_metadata_stats') return { ...STATS, total_tracks: 0 };
            if (cmd === 'get_metadata_preferences') return PREFS;
            return null;
        });

        const wrapper = mount(MetadataView);
        await flushPromises();

        const emptyContainer = wrapper.find('[data-testid="metadata-empty-library"]');
        expect(emptyContainer.exists()).toBe(true);
        const emptyState = emptyContainer.findComponent(EmptyState);
        expect(emptyState.props('kind')).toBe('empty');
        expect(emptyState.props('actionLabel')).toBe('Connect Services');

        await emptyContainer.find('button').trigger('click');
        expect(mockRouterPush).toHaveBeenCalledWith('/accounts');

        await wrapper.find('[data-testid="metadata-filter-no-art"]').trigger('click');
        await flushPromises();

        const noMatches = wrapper.find('[data-testid="metadata-no-matches"]');
        expect(noMatches.exists()).toBe(true);
        expect(noMatches.findComponent(EmptyState).props('kind')).toBe('filtered');

        await noMatches.find('button').trigger('click');
        await flushPromises();
        expect(wrapper.find('[data-testid="metadata-empty-library"]').exists()).toBe(true);
    });
});
