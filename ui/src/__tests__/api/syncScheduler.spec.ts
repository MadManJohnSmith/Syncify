/**
 * syncScheduler.spec.ts — contrato IPC del scheduler de auto-sync (#464).
 *
 * El wrapper es la única puerta a Rust: fija el nombre de los tres comandos,
 * que no llevan argumentos y la forma del estado (próximo turno y causa de
 * pausa) que consume `SettingsSync.vue`.
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import {
    getSyncSchedulerState,
    pauseAutoSync,
    resumeAutoSync,
    syncSchedulerApi,
} from '@/api/syncScheduler';
import { mockInvoke, resetMocks } from '../setup';

const statePayload = {
    auto_sync_enabled: true,
    paused: false,
    pause_cause: null,
    accounts: [
        {
            account_id: 7,
            service: 'qobuz',
            display_name: 'Qobuz User',
            next_run: '2026-12-01T10:30:00Z',
            paused: false,
            pause_cause: null,
            consecutive_failures: 0,
        },
    ],
};

describe('sync_scheduler_ipc_contract_test', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    it('descarta causas desconocidas y conserva las cuatro del contrato', async () => {
        const causes = [
            'user_paused',
            'auto_sync_disabled',
            'offline',
            'environment_paused',
        ];
        for (const cause of causes) {
            mockInvoke(() => ({ ...statePayload, paused: true, pause_cause: cause }));
            expect((await getSyncSchedulerState()).pause_cause).toBe(cause);
        }

        mockInvoke(() => ({ ...statePayload, paused: true, pause_cause: 'invented' }));
        expect((await getSyncSchedulerState()).pause_cause).toBeNull();
    });

    it('normalizes scheduled migration templates and defaults to empty when omitted', async () => {
        mockInvoke(() => statePayload);
        expect((await getSyncSchedulerState()).templates).toEqual([]);

        mockInvoke(() => ({
            ...statePayload,
            templates: [
                {
                    template_id: 42,
                    name: 'Daily Spotify -> Qobuz',
                    source_service: 'spotify',
                    destination_service: 'qobuz',
                    next_run: '2026-12-02T10:30:00Z',
                    paused: false,
                    pause_cause: null,
                    consecutive_failures: 1,
                    last_failure: 'auth_expired',
                    needs_reauth: true,
                },
            ],
        }));
        const state = await getSyncSchedulerState();
        expect(state.templates).toHaveLength(1);
        expect(state.templates[0]).toEqual({
            template_id: 42,
            name: 'Daily Spotify -> Qobuz',
            source_service: 'spotify',
            destination_service: 'qobuz',
            next_run: '2026-12-02T10:30:00Z',
            paused: false,
            pause_cause: null,
            consecutive_failures: 1,
            last_failure: 'auth_expired',
            needs_reauth: true,
        });
    });
});
