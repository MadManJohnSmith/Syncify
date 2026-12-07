/**
 * queue.spec.ts
 * Tests for queue API functions, parameter sanitization, and IPC payloads
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import {
    addToQueue,
    addBatchToQueue,
    enqueueDownload,
    forceRedownloadTracks,
    retryItem,
    retryAllFailed,
    clearAllFailed,
    getQueue,
    getQueueStats,
    getWorkerStatus,
    clearQueue,
    restoreInterrupted,
    preflightDownloadBatch,
    enqueueEligibleBatch,
    cancelItem,
    queueApi,
    classifyFailureReason,
} from '@/api/queue';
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
  it('labels IdentityMissing as ambiguous, not authentication or 404', () => {
    const info = classifyFailureReason(
      'SourceIdentityMissing: No equivalent Tidal source found for edition identity',
      'Considered a401-like token string, SKU 404 response'
    )
    expect(info.reason).toBe('ambiguous_source')
    expect(info.label).toBe('Source identity missing')
    expect(info.requiresAuth).toBe(false)
    expect(info.canUseFallback).toBe(false)
  })

  it('keeps a real 401 as authentication', () => {
    const info = classifyFailureReason('RequiresAuth: HTTP 401 Unauthorized token expired', 'Invalid session credentials')
    expect(info.reason).toBe('requires_auth')
    expect(info.requiresAuth).toBe(true)
  })

  it('still labels a genuine 404 as stale source', () => {
    const info = classifyFailureReason('StaleSource: 404 not found on primary CDN', 'source deleted from catalog')
    expect(info.reason).toBe('stale_source')
    expect(info.canUseFallback).toBe(true)
  })
})
