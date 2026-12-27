/**
 * DownloadFavoritesModal.spec.ts
 * D08 contract (#120): the favorites modal is the download-job creator. It
 * carries source, destination, account override, quality, type and limit;
 * only jobs above 1.000 tracks ask for confirmation, and the modal closes
 * without waiting for the create promise.
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { mount, flushPromises } from '@vue/test-utils';
import DownloadFavoritesModal from '@/components/DownloadFavoritesModal.vue';
import QualitySplitButton from '@/components/QualitySplitButton.vue';
import { useToast } from '@/composables/useToast';
import { mockInvoke, resetMocks } from '../setup';

function estimateFixture(total: number) {
    return {
        total,
        bySource: [{ service: 'qobuz', count: total }],
        byDestination: [{ service: 'qobuz', count: total }],
        byCapacity: { hires: 0, lossless: total, high: 0, lossy: 0, unknown: 0 },
        estimatedSizeMb: total * 35,
    };
}

const accountsFixture = [
    {
        id: 7,
        service_id: 1,
        service_name: 'qobuz',
        display_name: 'Studio Account',
        email: 'studio@example.com',
        is_active: true,
        last_synced: null,
        created_at: null,
    },
];

describe('DownloadFavoritesModal — job creator (D08, #120)', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    it.each([
        { estimate: 1000, asksConfirmation: false },
        { estimate: 1001, asksConfirmation: true },
    ])('asks for confirmation with the aggregate estimate only above 1.000 tracks ($estimate)', async ({ estimate, asksConfirmation }) => {
        const invokeCalls: { cmd: string; args: any }[] = [];
        let createCalled = false;
        mockInvoke((cmd, args) => {
            invokeCalls.push({ cmd, args });
            if (cmd === 'estimate_download_job') return estimateFixture(estimate);
            if (cmd === 'enqueue_downloads') {
                createCalled = true;
                // Keep the promise pending; the modal must close anyway.
                return new Promise(() => {});
            }
            return null;
        });

        const wrapper = mount(DownloadFavoritesModal, {
            props: { modelValue: true },
            global: { stubs: { teleport: true } },
        });
        await flushPromises();

        await wrapper.find('[data-testid="job-submit"]').trigger('click');
        await flushPromises();

        const confirmation = wrapper.find('[data-testid="job-estimate-confirmation"]');
        expect(confirmation.exists()).toBe(asksConfirmation);
        if (!asksConfirmation) {
            expect(createCalled).toBe(true);
            // The modal closes before the create promise resolves.
            expect(wrapper.emitted('update:modelValue')?.[0]).toEqual([false]);
            return;
        }

        expect(wrapper.find('[data-testid="job-estimate-summary"]').exists()).toBe(true);
        expect(confirmation.text()).toContain('1,001');
        expect(confirmation.text()).toContain('Sources');
        expect(confirmation.text()).toContain('Destinations');
        expect(wrapper.emitted('update:modelValue')).toBeUndefined();
        expect(invokeCalls.some(c => c.cmd === 'enqueue_downloads')).toBe(false);

        await wrapper.find('[data-testid="job-confirm"]').trigger('click');
        await flushPromises();

        expect(invokeCalls.some(c => c.cmd === 'enqueue_downloads')).toBe(true);
        expect(wrapper.emitted('update:modelValue')?.[0]).toEqual([false]);
    });

    it('L-73: defaults to every favorite and pre-fills the open tab and service', async () => {
        const invokeCalls: { cmd: string; args: any }[] = [];
        mockInvoke((cmd, args) => {
            invokeCalls.push({ cmd, args });
            if (cmd === 'estimate_download_job') return estimateFixture(0);
            return null;
        });
        const wrapper = mount(DownloadFavoritesModal, {
            props: { modelValue: true, initialType: 'albums', initialService: 'Tidal' },
            global: { stubs: { teleport: true } },
        });
        await flushPromises();
        await wrapper.find('[data-testid="job-submit"]').trigger('click');
        await flushPromises();
        const estimate = [...invokeCalls].reverse().find(c => c.cmd === 'estimate_download_job');
        const request = estimate?.args?.request ?? estimate?.args;
        expect(request.limit).toBeUndefined();
        expect(request.sourceService).toBe('tidal');
        expect(request.filter.itemType).toBe('albums');
    });

    it('L-71: sync first covers every active account with type all and reports failures', async () => {
        const synced: any[] = [];
        mockInvoke((cmd, args) => {
            if (cmd === 'get_accounts') {
                return [
                    { id: 1, service_id: 1, service_name: 'tidal', display_name: null, email: null, is_active: true, last_synced: null, created_at: null },
                    { id: 2, service_id: 1, service_name: 'tidal', display_name: null, email: null, is_active: true, last_synced: null, created_at: null },
                    { id: 3, service_id: 2, service_name: 'local', display_name: null, email: null, is_active: true, last_synced: null, created_at: null },
                ];
            }
            if (cmd === 'sync_favorites') {
                synced.push(args);
                if (args?.accountId === 2) throw new Error('Missing access token for Tidal');
                return { service: 'tidal', item_type: 'all', total_found: 0, imported: 0, cached: 0, message: 'ok' };
            }
            if (cmd === 'estimate_download_job') return estimateFixture(0);
            return null;
        });
        const wrapper = mount(DownloadFavoritesModal, {
            props: { modelValue: true },
            global: { stubs: { teleport: true } },
        });
        await flushPromises();
        await wrapper.find('[data-testid="job-sync-first"]').setValue(true);
        await wrapper.find('[data-testid="job-submit"]').trigger('click');
        await flushPromises();
        expect(synced.map(a => [a.service, a.favType, a.accountId])).toEqual([['tidal', 'all', 1], ['tidal', 'all', 2]]);
        const warning = useToast().toasts.value.find(t => t.title === 'Some favorites could not be synced first');
        expect(warning?.description).toMatch(/Missing access token/);
    });

    it('sync first waits for the accounts that are still loading', async () => {
        const synced: any[] = [];
        let releaseAccounts: () => void = () => {};
        mockInvoke((cmd, args) => {
            if (cmd === 'get_accounts') {
                return new Promise(resolve => {
                    releaseAccounts = () => resolve([
                        { id: 5, service_id: 1, service_name: 'qobuz', display_name: null, email: null, is_active: true, last_synced: null, created_at: null },
                    ]);
                });
            }
            if (cmd === 'sync_favorites') {
                synced.push(args);
                return { service: 'qobuz', item_type: 'all', total_found: 0, imported: 0, cached: 0, message: 'ok' };
            }
            if (cmd === 'estimate_download_job') return estimateFixture(0);
            return null;
        });
        const wrapper = mount(DownloadFavoritesModal, {
            props: { modelValue: true },
            global: { stubs: { teleport: true } },
        });
        await wrapper.find('[data-testid="job-sync-first"]').setValue(true);
        await wrapper.find('[data-testid="job-submit"]').trigger('click');
        await flushPromises();
        expect(synced).toHaveLength(0);
        releaseAccounts();
        await flushPromises();
        expect(synced.map(a => [a.service, a.accountId])).toEqual([['qobuz', 5]]);
    });

    it('keeps the modal open when the estimate has no candidates', async () => {
        const invokeCalls: { cmd: string; args: any }[] = [];
        mockInvoke((cmd, args) => {
            invokeCalls.push({ cmd, args });
            if (cmd === 'estimate_download_job') return estimateFixture(0);
            return null;
        });

        const wrapper = mount(DownloadFavoritesModal, {
            props: { modelValue: true },
            global: { stubs: { teleport: true } },
        });
        await flushPromises();

        await wrapper.find('[data-testid="job-submit"]').trigger('click');
        await flushPromises();

        expect(wrapper.text()).toContain('No tracks match these criteria');
        expect(wrapper.emitted('update:modelValue')).toBeUndefined();
        expect(invokeCalls.some(c => c.cmd === 'enqueue_downloads')).toBe(false);
    });

    it('shows the estimate error and stays open when the backend rejects', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'estimate_download_job') {
                throw new Error('Database connection failed');
            }
            return null;
        });

        const wrapper = mount(DownloadFavoritesModal, {
            props: { modelValue: true },
            global: { stubs: { teleport: true } },
        });
        await flushPromises();

        await wrapper.find('[data-testid="job-submit"]').trigger('click');
        await flushPromises();

        expect(wrapper.text()).toContain('Database connection failed');
        expect(wrapper.emitted('update:modelValue')).toBeUndefined();
    });
});

describe('DownloadFavoritesModal — calidad y doble envío (#766, #767)', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    async function openAndSubmit(options: { ceiling?: string; initialQuality?: 'hires' | 'lossless' | 'high'; enqueueError?: string } = {}) {
        const calls: { cmd: string; args: any }[] = [];
        mockInvoke((cmd, args) => {
            calls.push({ cmd, args });
            if (cmd === 'get_global_max_quality') return options.ceiling ?? 'any';
            if (cmd === 'estimate_download_job') return estimateFixture(3);
            if (cmd === 'enqueue_downloads') {
                if (options.enqueueError) throw new Error(options.enqueueError);
                return { jobId: 1 };
            }
            return null;
        });
        const wrapper = mount(DownloadFavoritesModal, {
            props: { modelValue: true, initialQuality: options.initialQuality },
            global: { stubs: { teleport: true } },
        });
        await flushPromises();
        await wrapper.find('[data-testid="job-submit"]').trigger('click');
        await flushPromises();
        const request = calls.find(c => c.cmd === 'enqueue_downloads')?.args.request.request;
        return { wrapper, request };
    }

    it('«Default» no envía calidad: manda lo que digan los Ajustes', async () => {
        const { request } = await openAndSubmit();
        expect(request).toBeDefined();
        expect(request.qualityPreference).toBeUndefined();
    });

    it('llega con la calidad elegida en la flecha del botón', async () => {
        const { request } = await openAndSubmit({ initialQuality: 'high' });
        expect(request.qualityPreference).toBe('high');
    });

    it('por encima del tope de Ajustes no se puede elegir', async () => {
        const { wrapper, request } = await openAndSubmit({ ceiling: 'lossless', initialQuality: 'hires' });
        expect(wrapper.find('[data-testid="job-quality-hires"]').attributes('disabled')).toBeDefined();
        expect(wrapper.find('[data-testid="job-quality-high"]').attributes('disabled')).toBeUndefined();
        expect(request.qualityPreference).toBeUndefined();
    });

    it('si todo está ya en cola avisa en vez de fallar', async () => {
        const before = new Set(useToast().toasts.value.map(t => t.id));
        await openAndSubmit({ enqueueError: 'AlreadyQueued: all 3 requested tracks are already queued or downloading' });
        const toasts = useToast().toasts.value.filter(t => !before.has(t.id));
        expect(toasts.some(t => t.type === 'info' && t.title === 'Already in the queue')).toBe(true);
        expect(toasts.some(t => t.type === 'error')).toBe(false);
    });
});

describe('QualitySplitButton (#767)', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    it('un clic usa los Ajustes; la flecha ofrece solo lo que cabe bajo el tope', async () => {
        mockInvoke((cmd) => (cmd === 'get_global_max_quality' ? 'lossless' : null));
        const wrapper = mount(QualitySplitButton, {
            props: { testid: 'dl' },
            slots: { default: 'Download' },
            attachTo: document.body,
        });

        await wrapper.find('[data-testid="dl"]').trigger('click');
        expect(wrapper.emitted('choose')).toEqual([[undefined]]);

        await wrapper.find('[data-testid="dl-quality"]').trigger('click');
        await flushPromises();
        const hires = wrapper.find('[data-testid="quality-option-hires"]');
        expect(hires.attributes('disabled')).toBeDefined();
        expect(hires.text()).toContain('Above your Settings limit (Lossless)');

        await wrapper.find('[data-testid="quality-option-high"]').trigger('click');
        expect(wrapper.emitted('choose')?.[1]).toEqual(['high']);
        expect(wrapper.find('[data-testid="quality-menu"]').exists()).toBe(false);

        // Escape cierra sin elegir.
        await wrapper.find('[data-testid="dl-quality"]').trigger('click');
        document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
        await flushPromises();
        expect(wrapper.find('[data-testid="quality-menu"]').exists()).toBe(false);
        expect(wrapper.emitted('choose')).toHaveLength(2);
        wrapper.unmount();
    });

    it('D-15/D-33: Deezer no es destino y «All» dice el total real', async () => {
        mockInvoke((cmd) => (cmd === 'estimate_download_job' ? estimateFixture(12345) : null));
        const wrapper = mount(DownloadFavoritesModal, {
            props: { modelValue: true },
            global: { stubs: { teleport: true } },
        });
        await flushPromises();
        const destinations = wrapper.find('[data-testid="job-destination"]').findAll('option').map((o) => o.attributes('value'));
        expect(destinations).toEqual(['', 'qobuz', 'tidal', 'soundcloud', 'amazon']);
        const all = wrapper.findAll('.choice-card').filter((c) => c.text().startsWith('All'));
        expect(all.map((c) => c.text().replace(/\D/g, ''))).toEqual(['12345']);
    });
});
