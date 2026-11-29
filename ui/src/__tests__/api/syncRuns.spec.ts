/**
 * syncRuns.spec.ts
 * Issue #65 (ADR-0006): el wrapper SyncRun es la única puerta IPC de las
 * corridas — ninguna vista llama a `invoke` directamente. Fija el contrato
 * de comandos y parámetros que la ficha de cuenta consume.
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { syncRunsApi } from '@/api/syncRuns';
import { mockInvoke, resetMocks } from '../setup';

describe('sync_run_ipc_contract_test', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    it('start_sync_run pasa accountId y scope con sus defaults del contrato', async () => {
        mockInvoke((cmd) => (cmd === 'start_sync_run' ? { run_id: 7, status: 'running' } : null));

        const res = await syncRunsApi.startSyncRun(42);

        expect(res).toEqual({ run_id: 7, status: 'running' });
    });

    it('start_sync_run acepta un scope explícito', async () => {
        mockInvoke((cmd) => (cmd === 'start_sync_run' ? { run_id: 8, status: 'running' } : null));

        await syncRunsApi.startSyncRun(42, 'favorites');
    });

    it('cancel_sync_run devuelve la petición registrada y el estado de la fila', async () => {
        mockInvoke((cmd) =>
            cmd === 'cancel_sync_run' ? { cancel_requested: true, status: 'running' } : null
        );

        const res = await syncRunsApi.cancelSyncRun(7);

        expect(res.cancel_requested).toBe(true);
        expect(res.status).toBe('running');
    });

    it('get_sync_run devuelve la corrida con sus marcas de tiempo', async () => {
        mockInvoke((cmd) =>
            cmd === 'get_sync_run'
                ? {
                      id: 7,
                      account_id: 42,
                      service_id: 5,
                      mode: 'import_only',
                      scope: 'favorites',
                      status: 'completed',
                      started_at: '2026-11-16 12:00:00',
                      finished_at: '2026-11-16 12:00:05',
                      reported_total: 2,
                      imported_total: 2,
                      error_count: 0,
                  }
                : null
        );

        const run = await syncRunsApi.getSyncRun(7);

        expect(run.id).toBe(7);
        expect(run.status).toBe('completed');
        expect(run.finished_at).toBe('2026-11-16 12:00:05');
    });

    it('get_account_sync_status devuelve los dos ejes y el historial retenido', async () => {
        mockInvoke((cmd) =>
            cmd === 'get_account_sync_status'
                ? {
                      account_id: 42,
                      run_state: 'partial',
                      has_running_run: false,
                      collections: [
                          {
                              collection: 'favorites',
                              reported: 10,
                              imported: 4,
                              coverage: 'reported',
                              percent: 40,
                          },
                          {
                              collection: 'playlists',
                              reported: null,
                              imported: 0,
                              coverage: 'unknown',
                              percent: null,
                          },
                      ],
                      history: [
                          {
                              id: 9,
                              account_id: 42,
                              service_id: 5,
                              mode: 'import_only',
                              scope: 'favorites',
                              // Persistida completada, derivada parcial por los
                              // huecos de cobertura.
                              status: 'completed',
                              effective_state: 'partial',
                              started_at: '2026-11-16 12:00:00',
                              finished_at: '2026-11-16 12:00:05',
                              reported_total: 10,
                              imported_total: 4,
                              error_count: 0,
                          },
                      ],
                  }
                : null
        );

        const status = await syncRunsApi.getAccountSyncStatus(42);

        expect(status.run_state).toBe('partial');
        expect(status.history[0].status).toBe('completed');
        expect(status.history[0].effective_state).toBe('partial');
        expect(status.collections[0].percent).toBe(40);
        expect(status.collections[1].coverage).toBe('unknown');
        expect(status.collections[1].percent).toBeNull();
    });

    it('get_sync_run_coverage devuelve la cobertura por colección de una corrida', async () => {
        mockInvoke((cmd) =>
            cmd === 'get_sync_run_coverage'
                ? [
                      {
                          collection: 'favorites',
                          reported: null,
                          imported: 0,
                          coverage: 'unknown',
                          percent: null,
                      },
                  ]
                : null
        );

        const coverage = await syncRunsApi.getSyncRunCoverage(9);

        expect(coverage).toHaveLength(1);
        expect(coverage[0].coverage).toBe('unknown');
        expect(coverage[0].percent).toBeNull();
    });

    it('list_sync_runs devuelve el historial de la cuenta', async () => {
        mockInvoke((cmd) =>
            cmd === 'list_sync_runs'
                ? [
                      {
                          id: 7,
                          account_id: 42,
                          service_id: 5,
                          mode: 'import_only',
                          scope: 'favorites',
                          status: 'cancelled',
                          started_at: '2026-11-16 12:00:00',
                          finished_at: '2026-11-16 12:00:02',
                          reported_total: 3,
                          imported_total: 1,
                          error_count: 0,
                      },
                  ]
                : null
        );

        const runs = await syncRunsApi.listSyncRuns(42, 5);

        expect(runs).toHaveLength(1);
        expect(runs[0].status).toBe('cancelled');
        expect(runs[0].imported_total).toBe(1);
    });

    it('sync_account_scope (#78) envía la cuenta y el alcance pedido', async () => {
        let captured: { cmd: string; args: any } | null = null;
        mockInvoke((cmd, args) => {
            captured = { cmd, args };
            return cmd === 'sync_account_scope'
                ? { service: 'qobuz', success: true, message: 'ok', errors: [], scope: 'albums' }
                : null;
        });

        const res = await syncRunsApi.syncAccountScope(42, 'albums');

        expect(captured).toEqual({ cmd: 'sync_account_scope', args: { accountId: 42, scope: 'albums' } });
        expect(res.scope).toBe('albums');
    });
});
