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
    retryFailedByClass,
} from '@/api/queue';
import { countByCause, describeFailure } from '@/utils/downloadFailure';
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

describe('catálogo de fallos por clase (#766)', () => {
  const context = { service: 'Qobuz', requested: 'Hi-Res Lossless', message: null }

  it('la clase decide el mensaje y la acción, no el texto del error', () => {
    const info = describeFailure('auth_invalid', { ...context, message: 'HTTP 404 not found' })
    expect(info.cause).toBe('auth')
    expect(info.title).toBe('Qobuz sign-in expired')
    expect(info.actions[0]).toBe('accounts')
  })

  it('una cuenta que no sirve muestra la frase del backend', () => {
    const message = 'Qobuz has this track, but every Qobuz account is disabled'
    const info = describeFailure('account_unavailable', { ...context, message })
    expect(info.what).toBe(message)
    expect(info.actions[0]).toBe('accounts')
  })

  it.each([null, undefined, 'unknown', 'a_class_from_the_future'])(
    'sin clase conocida (%s) dice que es inesperado',
    (failureClass) => {
      const info = describeFailure(failureClass, { ...context, message: 'timeout 401' })
      expect(info.cause).toBe('other')
      expect(info.title).toBe('Unexpected error from Qobuz')
    },
  )

  it('agrupa el recuento por clase en chips por causa', () => {
    const chips = countByCause({
      network_exhausted: 3,
      temporary_network_failure: 1,
      timeout: 2,
      unknown: 4,
      database_failed: 1,
    })
    expect(chips.map((chip) => [chip.cause, chip.count])).toEqual([
      ['network', 4],
      ['timeout', 2],
      ['other', 5],
    ])
    expect(chips[0].classes).toEqual(['network_exhausted', 'temporary_network_failure'])
  })

  it('reintenta por clase y normaliza el recuento de las estadísticas', async () => {
    resetMocks()
    const calls: Array<[string, unknown]> = []
    mockInvoke((cmd, args) => {
      calls.push([cmd, args])
      if (cmd === 'retry_failed_by_class') return 4
      return { failed: 4, failure_classes: { timeout: 4 } }
    })
    expect(await retryFailedByClass(['timeout'])).toBe(4)
    expect(calls[0]).toEqual(['retry_failed_by_class', { classes: ['timeout'] }])
    expect((await getQueueStats()).failure_classes).toEqual({ timeout: 4 })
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
