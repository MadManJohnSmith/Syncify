/**
 * queue.spec.ts
 * Tests for queue API functions, parameter sanitization, and IPC payloads
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import {
    retryItem,
    retryAllFailed,
    clearAllFailed,
    getQueue,
    getQueueStats,
    getWorkerStatus,
    clearQueue,
    restoreInterrupted,
    preflightDownloadBatch,
    cancelItem,
    queueApi,
    classifyFailureReason,
} from '@/api/queue';
import { enqueueDownloads, enqueueRefusal } from '@/api/downloadEnqueue';
import { mockInvoke, resetMocks } from '../setup';


describe('queue_handles_missing_fields_test', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    it('passes through full queue payloads untouched (identity preserved)', async () => {
        const items = [{ id: 1, track_id: 11, status: 'queued', priority: 5, progress_percent: 0 }];
        mockInvoke((cmd) => (cmd === 'get_queue' ? items : null));

        const res = await getQueue();
        expect(res).toBe(items); // same reference: consumers mutate items across polls
    });

    it('accepts the legacy complete key as an alias for completed', async () => {
        mockInvoke((cmd) => (cmd === 'get_queue_stats' ? { queued: 1, downloading: 1, complete: 1, failed: 1, cancelled: 0 } : null));

        const stats = await getQueueStats();
        expect(stats.completed).toBe(1);
    });
});

describe('classifyFailureReason precedence', () => {
  it.each([
    {
      name: 'IdentityMissing',
      errorMessage: 'SourceIdentityMissing: No equivalent Tidal source found for edition identity',
      lastError: 'Considered a401-like token string, SKU 404 response',
      reason: 'ambiguous_source',
      label: 'Source identity missing',
      requiresAuth: false,
      canUseFallback: false,
    },
    {
      name: '401 real',
      errorMessage: 'RequiresAuth: HTTP 401 Unauthorized token expired',
      lastError: 'Invalid session credentials',
      reason: 'requires_auth',
      requiresAuth: true,
      canUseFallback: false,
    },
    {
      name: '404 real',
      errorMessage: 'StaleSource: 404 not found on primary CDN',
      lastError: 'source deleted from catalog',
      reason: 'stale_source',
      requiresAuth: false,
      canUseFallback: true,
    },
  ])('keeps a real 401 as authentication ($name)', ({ errorMessage, lastError, reason, label, requiresAuth, canUseFallback }) => {
    const info = classifyFailureReason(errorMessage, lastError)
    expect(info.reason).toBe(reason)
    if (label) expect(info.label).toBe(label)
    expect(info.requiresAuth).toBe(requiresAuth)
    expect(info.canUseFallback).toBe(canUseFallback)
  })
})

describe('enqueueDownloads (#741)', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    it('normaliza la calidad y la respuesta de las pistas, y explica un rechazo', async () => {
        const calls: { cmd: string; args: any }[] = [];
        mockInvoke((cmd, args) => {
            calls.push({ cmd, args });
            return { jobId: 4, selected: 2, enqueued: 0, deduplicated: 0, skipped: 2, skipReasons: ['No downloadable source'] };
        });

        const res = await enqueueDownloads({ target: 'tracks', trackIds: [1, 2], qualityPreference: 'HI_RES_LOSSLESS' });

        expect(calls).toEqual([
            { cmd: 'enqueue_downloads', args: { request: { target: 'tracks', trackIds: [1, 2], qualityPreference: 'hires' } } },
        ]);
        expect(res).toMatchObject({ jobId: 4, selected: 2, enqueued: 0, skipped: 2, tracks: [] });
        expect(enqueueRefusal(res)).toBe('No downloadable source');
    });
});
