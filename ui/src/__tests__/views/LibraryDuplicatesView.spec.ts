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
import { resetLibraryTabCachesForTests } from '@/composables/libraryTabCaches'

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

async function mountView(location = '/library/duplicates') {
    const router = createRouter({
        history: createMemoryHistory(),
        routes: [
            { path: '/library', name: 'Library', component: { template: '<div />' } },
            { path: '/library/albums', name: 'LibraryAlbums', component: { template: '<div />' } },
            { path: '/library/artists', name: 'LibraryArtists', component: { template: '<div />' } },
            { path: '/library/duplicates', name: 'LibraryDuplicates', component: LibraryDuplicatesView },
        ],
    })
    await router.push(location)
    await router.isReady()
    const wrapper = mount(LibraryDuplicatesView, { global: { plugins: [router], stubs: { teleport: true } } })
    await flushPromises()
    await flushPromises()
    return { wrapper, router }
}

describe('LibraryDuplicatesView — grupos, diff, fusión y deshacer (107b #447)', () => {
    beforeEach(() => {
        resetMocks()
        resetLibraryTabCachesForTests()
        document.body.innerHTML = ''
    })

    it('marca las propuestas «misma canción» con otro ISRC para revisarlas (#814)', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'get_track_duplicate_clusters') return [];
            if (cmd === 'get_track_merges') return [];
            if (cmd === 'get_track_merge_proposals') {
                return [
                    {
                        rule: 'same_song',
                        keep: rawTrack(41, { title: 'Perfect', albumName: 'Divide' }),
                        merge: [rawTrack(42, { title: 'Perfect', albumName: 'Love', isrc: 'GBAHS1800002' })],
                    },
                    {
                        rule: 'identity',
                        keep: rawTrack(51),
                        merge: [rawTrack(52, { isrc: null })],
                    },
                ];
            }
            return null;
        });

        const { wrapper } = await mountView();
        const badges = wrapper.findAll('[data-testid="merge-proposal-rule"]');
        expect(badges).toHaveLength(1);
        expect(badges[0].text()).toContain('different ISRC');
    });

    it('previsualiza las fusiones propuestas y solo aplica lo confirmado (#779)', async () => {
        const applied: unknown[] = [];
        const proposal = (keep: number, merge: number) => ({
            keep: rawTrack(keep, { title: `Row ${keep}`, albumName: 'Kept album' }),
            merge: [rawTrack(merge, { title: `Row ${merge}`, albumName: 'Other album', isrc: null })],
        });
        let proposals = [proposal(21, 22), proposal(31, 32)];
        mockInvoke((cmd, args) => {
            if (cmd === 'get_track_duplicate_clusters') return [];
            if (cmd === 'get_track_merges') return [];
            if (cmd === 'get_track_merge_proposals') return proposals;
            if (cmd === 'apply_track_merge_proposals') {
                applied.push((args as Record<string, unknown>).groups);
                proposals = [proposals[1]];
                return 1;
            }
            return null;
        });

        const { wrapper } = await mountView();
        expect(wrapper.find('[data-testid="duplicates-empty"]').exists()).toBe(false);
        expect(wrapper.findAll('[data-testid="merge-proposal"]')).toHaveLength(2);
        const rows = wrapper.findAll('[data-testid="merge-proposal-row"]');
        expect(rows[0].text()).toContain('Stays');
        expect(rows[1].text()).toContain('Merges in');
        expect(rows[1].text()).toContain('no ISRC');

        // «Todas»: la vista previa lista cada grupo y cancelar no aplica nada.
        await wrapper.find('[data-testid="merge-proposals-all"]').trigger('click');
        expect(wrapper.findAll('[data-testid="merge-proposals-confirm-group"]')).toHaveLength(2);
        await wrapper.find('[data-testid="merge-proposals-cancel"]').trigger('click');
        expect(applied).toEqual([]);

        // Por grupo: solo viaja el confirmado.
        await wrapper.find('[data-testid="merge-proposal-one"]').trigger('click');
        expect(applied).toEqual([]);
        await wrapper.find('[data-testid="merge-proposals-confirm-button"]').trigger('click');
        await flushPromises();
        await flushPromises();

        expect(applied).toEqual([[{ keepTrackId: 21, mergeTrackIds: [22] }]]);
        expect(wrapper.find('[data-testid="duplicates-notice"]').text()).toContain('Merged 1 row');
        expect(wrapper.findAll('[data-testid="merge-proposal"]')).toHaveLength(1);
    });

    it('si la propuesta cambió, muestra el rechazo y vuelve a leer la lista (#779)', async () => {
        let reads = 0;
        mockInvoke((cmd) => {
            if (cmd === 'get_track_duplicate_clusters') return [];
            if (cmd === 'get_track_merges') return [];
            if (cmd === 'get_track_merge_proposals') {
                reads += 1;
                return [{ keep: rawTrack(21), merge: [rawTrack(22, { isrc: null })] }];
            }
            if (cmd === 'apply_track_merge_proposals') {
                throw new Error('the proposed merges changed since the preview');
            }
            return null;
        });

        const { wrapper } = await mountView();
        await wrapper.find('[data-testid="merge-proposals-all"]').trigger('click');
        await wrapper.find('[data-testid="merge-proposals-confirm-button"]').trigger('click');
        await flushPromises();
        await flushPromises();

        expect(reads).toBe(2);
        expect(wrapper.find('[data-testid="duplicates-error"]').text()).toContain('changed since the preview');
        expect(wrapper.find('[data-testid="merge-proposals-confirm"]').exists()).toBe(false);
    });

    it('decisión 2: cada grupo empieza plegado y se despliega por separado', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'get_track_duplicate_clusters') {
                return [
                    rawCluster([rawTrack(11, { title: 'Song A' }), rawTrack(12, { title: 'Song A' })]),
                    { ...rawCluster([rawTrack(21, { title: 'Song B' }), rawTrack(22, { title: 'Song B' })]), clusterId: 2 },
                ];
            }
            if (cmd === 'get_track_merges') return [];
            return null;
        });
        const { wrapper } = await mountView();
        const toggles = wrapper.findAll('[data-testid="duplicate-group-toggle"]');
        expect(toggles).toHaveLength(2);
        expect(toggles.map((t) => t.attributes('aria-expanded'))).toEqual(['false', 'false']);

        await toggles[0].trigger('click');
        const after = wrapper.findAll('[data-testid="duplicate-group-toggle"]');
        expect(after.map((t) => t.attributes('aria-expanded'))).toEqual(['true', 'false']);
        const bodies = wrapper.findAll('[data-testid="duplicate-group-body"]');
        expect(bodies[0].isVisible()).toBe(true);
        expect(bodies[1].isVisible()).toBe(false);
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

describe('LibraryDuplicatesView — «Not duplicates» y deshacer (#516)', () => {
    beforeEach(() => {
        resetMocks()
        resetLibraryTabCachesForTests()
        document.body.innerHTML = ''
    })

    it('descarta todas las parejas del grupo y «Undo» restaura el par', async () => {
        const tracks = [rawTrack(11), rawTrack(12), rawTrack(13)]
        const cluster = {
            clusterId: 11,
            reasons: ['isrc'],
            keys: tracks.map((track) => ({ trackId: track.id, reason: 'isrc', keyValue: 'USABC1234567' })),
            tracks,
        }
        const dismissal = {
            id: 7,
            trackId: 11,
            linkedTrackId: 12,
            reason: 'isrc',
            keyValue: 'USABC1234567',
            createdAt: '2026-12-25 10:00:00',
            undoneAt: null,
            trackTitle: 'Song 11',
            trackArtist: 'Artist',
            linkedTrackTitle: null,
            linkedTrackArtist: null,
        }
        let dismissed = false
        const calls: Array<[string, unknown]> = []
        mockInvoke((cmd, args) => {
            if (cmd === 'get_track_duplicate_clusters') return dismissed ? [] : [cluster]
            if (cmd === 'list_track_duplicate_dismissals') return dismissed ? [dismissal] : []
            if (cmd === 'dismiss_track_duplicates') {
                calls.push([cmd, args])
                dismissed = true
                return 3
            }
            if (cmd === 'undo_track_duplicate_dismissal') {
                calls.push([cmd, args])
                dismissed = false
                return dismissal
            }
            return []
        })

        const { wrapper } = await mountView()
        await wrapper.get('[data-testid="duplicate-dismiss"]').trigger('click')
        await flushPromises()
        await flushPromises()

        expect(calls).toEqual([
            ['dismiss_track_duplicates', { groups: [{ trackIds: [11, 12, 13], reason: 'isrc', keyValue: 'USABC1234567' }] }],
        ])
        expect(wrapper.findAll('[data-testid="duplicate-group"]')).toHaveLength(0)
        expect(wrapper.findAll('[data-testid="duplicate-dismissal"]')).toHaveLength(1)

        await wrapper.get('[data-testid="duplicate-dismissal-undo"]').trigger('click')
        await flushPromises()
        await flushPromises()

        expect(calls[1]).toEqual(['undo_track_duplicate_dismissal', { dismissalId: 7 }])
        expect(wrapper.findAll('[data-testid="duplicate-group"]')).toHaveLength(1)
        expect(wrapper.findAll('[data-testid="duplicate-dismissal"]')).toHaveLength(0)
    })
})

describe('LibraryDuplicatesView — enlace desde Reviews y fichas legibles (WP-20)', () => {
    beforeEach(() => {
        resetMocks()
        resetLibraryTabCachesForTests()
        document.body.innerHTML = ''
    })

    it('enfoca la propuesta pedida (?proposal)', async () => {
        const proposal = (keep: number, merge: number) => ({
            rule: 'same_song',
            keep: rawTrack(keep),
            merge: [rawTrack(merge)],
        })
        mockInvoke((cmd) => {
            if (cmd === 'get_track_merge_proposals') return [proposal(21, 22), proposal(31, 32)]
            return []
        })
        const { wrapper } = await mountView('/library/duplicates?proposal=same_song-31')
        await flushPromises()

        const rows = wrapper.findAll('[data-testid="merge-proposal"]')
        expect(rows.map(row => row.attributes('aria-current'))).toEqual([undefined, 'true'])
    })

    it('despliega el grupo pedido y distingue las opciones de fusión', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'get_track_duplicate_clusters') {
                return [rawCluster([rawTrack(11, { title: 'Song' }), rawTrack(12, { title: 'Song' })])]
            }
            if (cmd === 'get_track_merges') return [rawMerge(1)]
            return []
        })
        const { wrapper } = await mountView('/library/duplicates?cluster=101')
        await flushPromises()

        expect(wrapper.find('[data-testid="duplicate-group-toggle"]').attributes('aria-expanded')).toBe('true')
        expect(wrapper.find('[data-testid="duplicate-group"]').attributes('aria-current')).toBe('true')
        const labels = wrapper.findAll('[data-testid="duplicate-source-select"] option').map(o => o.text())
        expect(new Set(labels).size).toBe(2)
    })
})
