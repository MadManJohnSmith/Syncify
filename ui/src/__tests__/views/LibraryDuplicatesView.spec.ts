/**
 * LibraryDuplicatesView.spec.ts — 107b (issue #447): vista de duplicados.
 *
 * Contrato:
 * - la vista pinta los motivos reales del clúster, las pistas, fuentes,
 *   cuentas y calidad; no agrupa por título/artista en cliente;
 * - el diff campo a campo llega del comando y marca qué difiere;
 * - la fusión es manual y CONFIRMADA: el comando no se invoca al abrir el
 *   diálogo, solo al confirmar;
 * - deshacer pregunta primero por bloqueos: si los hay no lanza el comando y
 *   los muestra;
 * - la vista no llama a `invoke` directamente (entra por la API).
 */
import { describe, it, expect, beforeEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { createRouter, createMemoryHistory } from 'vue-router'
import LibraryDuplicatesView from '@/views/LibraryDuplicatesView.vue'
import { mockInvoke, resetMocks } from '../setup'

interface RawTrack {
    id: number
    title: string
    artistName: string
    albumName: string
    durationMs: number
    isrc: string | null
    acoustidFingerprint: string | null
    audioQuality: string
    downloadStatus: string
    downloadQuality: string | null
    sources: Array<Record<string, unknown>>
    accounts: Array<Record<string, unknown>>
}

function rawTrack(id: number, overrides: Partial<RawTrack> = {}): RawTrack {
    return {
        id,
        title: `Song ${id}`,
        artistName: 'Artist',
        albumName: 'Album',
        durationMs: 200000,
        isrc: 'USABC1234567',
        acoustidFingerprint: null,
        audioQuality: 'lossless',
        downloadStatus: 'downloaded',
        downloadQuality: 'FLAC 24/96',
        sources: [
            {
                trackId: id,
                serviceId: 1,
                serviceName: 'spotify',
                serviceTrackId: `sp-${id}`,
                format: 'FLAC',
                bitDepth: 24,
                sampleRate: 96000,
                bitrate: null,
                qualityScore: 100,
                available: true,
                availabilityStatus: 'available',
                availabilityReason: null,
                lastChecked: null,
            },
        ],
        accounts: [
            {
                accountId: 1,
                displayName: `Cuenta ${id}`,
                serviceName: 'spotify',
                collections: ['favorite'],
            },
        ],
        ...overrides,
    }
}

function rawCluster(tracks: RawTrack[]) {
    return {
        clusterId: 101,
        reasons: ['isrc', 'fingerprint'],
        keys: [
            { trackId: tracks[0].id, reason: 'isrc', keyValue: 'USABC1234567' },
            { trackId: tracks[0].id, reason: 'fingerprint', keyValue: 'fp-123' },
        ],
        tracks,
    }
}

function rawDiff() {
    return [
        {
            field: 'title',
            label: 'Title',
            sourceValue: 'Song (Deluxe)',
            targetValue: 'Song',
            differs: true,
        },
        {
            field: 'isrc',
            label: 'ISRC (canonical)',
            sourceValue: 'USABC1234567',
            targetValue: 'USABC1234567',
            differs: false,
        },
        {
            field: 'sources',
            label: 'Sources',
            sourceValue: 'spotify FLAC 24/96',
            targetValue: 'qobuz AAC 320kbps',
            differs: true,
        },
    ]
}

function rawMerge(id = 1, status = 'applied') {
    return {
        id,
        source_track_id: 11,
        target_track_id: 12,
        reason: 'isrc',
        evidence_json: '{}',
        status,
        created_at: '2026-01-01 10:00:00',
        undone_at: status === 'undone' ? '2026-01-01 11:00:00' : null,
        items: [
            {
                id: 1,
                table_name: 'track_sources',
                row_id: 1,
                action: 'moved',
                before_json: '{}',
                after_json: '{}',
                conflict_row_id: null,
            },
            {
                id: 2,
                table_name: 'library_entries',
                row_id: 2,
                action: 'absorbed',
                before_json: '{}',
                after_json: null,
                conflict_row_id: 9,
            },
        ],
    }
}

async function mountView() {
    const router = createRouter({
        history: createMemoryHistory(),
        routes: [
            { path: '/library', name: 'Library', component: { template: '<div />' } },
            { path: '/library/albums', name: 'LibraryAlbums', component: { template: '<div />' } },
            { path: '/library/artists', name: 'LibraryArtists', component: { template: '<div />' } },
            { path: '/library/duplicates', name: 'LibraryDuplicates', component: LibraryDuplicatesView },
        ],
    })
    await router.push('/library/duplicates')
    await router.isReady()
    const wrapper = mount(LibraryDuplicatesView, { global: { plugins: [router] } })
    await flushPromises()
    await flushPromises()
    return { wrapper, router }
}

describe('LibraryDuplicatesView — grupos, diff, fusión y deshacer (107b #447)', () => {
    beforeEach(() => {
        resetMocks()
        document.body.innerHTML = ''
    })

    it('pinta motivos reales, pistas, fuentes, cuentas y calidad sin agrupar en cliente', async () => {
        const tracks = [
            rawTrack(11, { title: 'Song (Deluxe)', audioQuality: 'lossless' }),
            rawTrack(12, {
                title: 'Song',
                audioQuality: 'lossy',
                isrc: 'USABC1234567',
                downloadStatus: 'not_downloaded',
                downloadQuality: null,
                sources: [
                    {
                        trackId: 12,
                        serviceId: 3,
                        serviceName: 'qobuz',
                        serviceTrackId: 'qo-12',
                        format: 'AAC',
                        bitDepth: null,
                        sampleRate: null,
                        bitrate: 320,
                        qualityScore: 60,
                        available: true,
                        availabilityStatus: 'available',
                        availabilityReason: null,
                        lastChecked: null,
                    },
                ],
                accounts: [
                    {
                        accountId: 2,
                        displayName: 'Cuenta B',
                        serviceName: 'qobuz',
                        collections: ['playlist'],
                    },
                ],
            }),
        ];
        mockInvoke((cmd) => {
            if (cmd === 'get_track_duplicate_clusters') return [rawCluster(tracks)];
            if (cmd === 'get_track_merges') return [];
            return null;
        });

        const { wrapper } = await mountView();

        expect(wrapper.find('[data-testid="duplicates-summary"]').text()).toContain('1 groups');
        expect(wrapper.find('[data-testid="duplicates-summary"]').text()).toContain('2 tracks');
        const reasons = wrapper.findAll('[data-testid="duplicate-reason"]');
        expect(reasons.map((reason) => reason.attributes('data-reason'))).toEqual(['isrc', 'fingerprint']);
        expect(wrapper.findAll('[data-testid="duplicate-track"]')).toHaveLength(2);
        expect(wrapper.text()).toContain('spotify FLAC 24/96');
        expect(wrapper.text()).toContain('qobuz AAC 320kbps');
        expect(wrapper.text()).toContain('Cuenta 11');
        expect(wrapper.text()).toContain('Cuenta B');
        expect(wrapper.text()).toContain('FLAC 24/96');
        // El grupo no parte pistas que el backend puso juntas.
        expect(wrapper.findAll('[data-testid="duplicate-group"]')).toHaveLength(1);
    });

    it('muestra el diff campo a campo real y marca solo lo que difiere', async () => {
        const diffCalls: Array<Record<string, unknown>> = [];
        mockInvoke((cmd, args) => {
            if (cmd === 'get_track_duplicate_clusters') {
                return [rawCluster([rawTrack(11, { title: 'Song (Deluxe)' }), rawTrack(12, { title: 'Song' })])];
            }
            if (cmd === 'get_track_merges') return [];
            if (cmd === 'get_track_duplicate_diff') {
                diffCalls.push((args ?? {}) as Record<string, unknown>);
                return rawDiff();
            }
            return null;
        });

        const { wrapper } = await mountView();
        expect(wrapper.find('[data-testid="duplicate-diff"]').exists()).toBe(false);

        await wrapper.find('[data-testid="duplicate-compare"]').trigger('click');
        await flushPromises();

        expect(diffCalls).toEqual([{ sourceTrackId: 11, targetTrackId: 12 }]);
        const rows = wrapper.findAll('[data-testid="duplicate-diff-row"]');
        expect(rows).toHaveLength(3);
        const title = wrapper.find('[data-diff-field="title"]');
        expect(title.attributes('data-differs')).toBe('true');
        expect(title.text()).toContain('Song (Deluxe)');
        expect(title.text()).toContain('Song');
        expect(wrapper.find('[data-diff-field="isrc"]').attributes('data-differs')).toBe('false');
        expect(wrapper.find('[data-diff-field="sources"]').attributes('data-differs')).toBe('true');
    });

    it('la fusión es manual y solo se ejecuta al confirmar el diálogo', async () => {
        const mergeCalls: Array<Record<string, unknown>> = [];
        let merges = [rawMerge()];
        mockInvoke((cmd, args) => {
            if (cmd === 'get_track_duplicate_clusters') {
                return [rawCluster([rawTrack(11, { title: 'Source' }), rawTrack(12, { title: 'Target' })])];
            }
            if (cmd === 'get_track_merges') return merges;
            if (cmd === 'merge_track_duplicates') {
                mergeCalls.push((args ?? {}) as Record<string, unknown>);
                merges = [rawMerge(2, 'applied')];
                return rawMerge(2, 'applied');
            }
            return null;
        });

        const { wrapper } = await mountView();

        await wrapper.find('[data-testid="duplicate-merge-request"]').trigger('click');
        await flushPromises();
        expect(mergeCalls).toEqual([]);
        expect(wrapper.find('[data-testid="duplicate-merge-confirm"]').exists()).toBe(true);
        expect(wrapper.text()).toContain('Audio files are never deleted');

        // Cancelar no fusiona.
        await wrapper.find('[data-testid="duplicate-merge-cancel"]').trigger('click');
        await flushPromises();
        expect(mergeCalls).toEqual([]);

        // Confirmar sí, con origen y destino elegidos.
        await wrapper.find('[data-testid="duplicate-merge-request"]').trigger('click');
        await flushPromises();
        await wrapper.find('[data-testid="duplicate-merge-confirm-button"]').trigger('click');
        await flushPromises();
        await flushPromises();

        expect(mergeCalls).toEqual([{ sourceTrackId: 11, targetTrackId: 12 }]);
        expect(wrapper.find('[data-testid="duplicate-merge-confirm"]').exists()).toBe(false);
        expect(wrapper.find('[data-testid="duplicates-notice"]').text()).toContain('Merged track 11 into 12');
        expect(wrapper.findAll('[data-testid="duplicate-merge"]')).toHaveLength(1);
    });

    it('deshacer se confirma y restaura a través del comando de deshacer', async () => {
        const undoCalls: number[] = [];
        let merges = [rawMerge(7, 'applied')];
        mockInvoke((cmd, args) => {
            if (cmd === 'get_track_duplicate_clusters') return [];
            if (cmd === 'get_track_merges') return merges;
            if (cmd === 'get_track_merge_undo_blockers') return [];
            if (cmd === 'undo_track_merge') {
                undoCalls.push(Number((args as Record<string, unknown>).mergeId));
                merges = [rawMerge(7, 'undone')];
                return rawMerge(7, 'undone');
            }
            return null;
        });

        const { wrapper } = await mountView();
        await wrapper.find('[data-testid="duplicate-undo-request"]').trigger('click');
        await flushPromises();
        expect(undoCalls).toEqual([]);
        expect(wrapper.find('[data-testid="duplicate-undo-confirm"]').exists()).toBe(true);

        await wrapper.find('[data-testid="duplicate-undo-confirm-button"]').trigger('click');
        await flushPromises();
        await flushPromises();

        expect(undoCalls).toEqual([7]);
        expect(wrapper.find('[data-testid="duplicates-notice"]').text()).toContain('undone');
        const merge = wrapper.find('[data-testid="duplicate-merge"]');
        expect(merge.attributes('data-merge-status')).toBe('undone');
    });

    it('si hay cambios posteriores muestra los bloqueos y no invoca deshacer', async () => {
        const undoCalls: number[] = [];
        mockInvoke((cmd, args) => {
            if (cmd === 'get_track_duplicate_clusters') return [];
            if (cmd === 'get_track_merges') return [rawMerge(9, 'applied')];
            if (cmd === 'get_track_merge_undo_blockers') {
                return ['library_entries 2 changed after the merge'];
            }
            if (cmd === 'undo_track_merge') {
                undoCalls.push(Number((args as Record<string, unknown>).mergeId));
                return rawMerge(9, 'undone');
            }
            return null;
        });

        const { wrapper } = await mountView();
        await wrapper.find('[data-testid="duplicate-undo-request"]').trigger('click');
        await flushPromises();

        expect(undoCalls).toEqual([]);
        expect(wrapper.find('[data-testid="duplicate-undo-confirm"]').exists()).toBe(false);
        const blockers = wrapper.find('[data-testid="duplicate-undo-blockers"]');
        expect(blockers.exists()).toBe(true);
        expect(blockers.text()).toContain('library_entries 2 changed after the merge');
    });
});
