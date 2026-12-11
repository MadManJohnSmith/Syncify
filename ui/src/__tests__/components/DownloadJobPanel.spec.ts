/**
 * DownloadJobPanel.spec.ts
 * D08 (#120): the jobs panel lists state, counters and progress, and exposes
 * cancel-pending, retry-failed and clear-finished actions.
 */
import { describe, it, expect, beforeEach } from 'vitest';
import { mount } from '@vue/test-utils';
import DownloadJobPanel from '@/components/DownloadJobPanel.vue';
import type { DownloadJob, DownloadJobProgress } from '@/api/downloadJobs';

function jobFixture(overrides: Partial<DownloadJob> = {}): DownloadJob {
    return {
        id: 42,
        kind: 'favorites',
        label: 'Favorites',
        status: 'running',
        sourceService: 'qobuz',
        destinationService: 'tidal',
        preferredAccountId: 7,
        qualityPreference: 'lossless',
        allowFallback: 1,
        filterJson: null,
        requestedCount: 10,
        estimatedCount: 10,
        estimatedSizeMb: 350,
        completedCount: 2,
        failedCount: 1,
        skippedCount: 1,
        skipBreakdownJson: null,
        error: null,
        createdAt: '2026-11-18T10:00:00Z',
        updatedAt: '2026-11-18T10:05:00Z',
        startedAt: '2026-11-18T10:00:00Z',
        completedAt: null,
        ...overrides,
    };
}

function progressFixture(overrides: Partial<DownloadJobProgress> = {}): DownloadJobProgress {
    return {
        job_id: 42,
        label: 'Favorites',
        status: 'running',
        total: 10,
        queued: 4,
        downloading: 2,
        completed: 2,
        failed: 1,
        cancelled: 0,
        skipped: 1,
        percent: 40,
        terminal: false,
        ...overrides,
    };
}

describe('DownloadJobPanel (D08, #120)', () => {
    beforeEach(() => {
        // Nothing global to reset: the panel is a pure presentational component.
    });

    it('#766: dice que la cola está en pausa, aunque no haya trabajos, y deja reanudar', async () => {
        const wrapper = mount(DownloadJobPanel, {
            props: { jobs: [], progress: {}, accountLabels: {}, paused: true },
        });
        expect(wrapper.find('[data-testid="queue-paused-banner"]').text()).toContain('paused');
        await wrapper.find('[data-testid="queue-resume"]').trigger('click');
        expect(wrapper.emitted('resume')).toHaveLength(1);

        await wrapper.setProps({ paused: false });
        expect(wrapper.find('[data-testid="download-jobs-panel"]').exists()).toBe(false);
    });

    it('clears finished jobs only when at least one is terminal', async () => {
        const running = mount(DownloadJobPanel, {
            props: {
                jobs: [jobFixture()],
                progress: { 42: progressFixture() },
                accountLabels: {},
            },
        });
        expect(running.find('[data-testid="job-clear-finished"]').attributes('disabled')).toBeDefined();

        const withTerminal = mount(DownloadJobPanel, {
            props: {
                jobs: [jobFixture({ status: 'cancelled' })],
                progress: { 42: progressFixture({ status: 'cancelled', terminal: true }) },
                accountLabels: {},
            },
        });
        const clear = withTerminal.find('[data-testid="job-clear-finished"]');
        expect(clear.attributes('disabled')).toBeUndefined();
        expect(clear.attributes('title')).toContain('ledger');
        await clear.trigger('click');
        expect(withTerminal.emitted('clear')).toHaveLength(1);
    });
});
