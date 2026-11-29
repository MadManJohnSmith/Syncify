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

    it('get_sync_scheduler_state no lleva argumentos y proyecta el estado', async () => {
        const calls: Array<{ command: string; args: unknown }> = [];
        mockInvoke((command, args) => {
            calls.push({ command, args });
            return command === 'get_sync_scheduler_state' ? statePayload : null;
        });

        const state = await getSyncSchedulerState();

        expect(calls).toContainEqual({
            command: 'get_sync_scheduler_state',
            args: undefined,
        });
        expect(state).toEqual(statePayload);
    });

    it('pause_auto_sync y resume_auto_sync devuelven el estado ya actualizado', async () => {
        const pausedPayload = {
            ...statePayload,
            paused: true,
            pause_cause: 'user_paused',
            accounts: [
                {
                    ...statePayload.accounts[0],
                    paused: true,
                    pause_cause: 'user_paused',
                },
            ],
        };
        const calls: Array<{ command: string; args: unknown }> = [];
        mockInvoke((command, args) => {
            calls.push({ command, args });
            if (command === 'pause_auto_sync') return pausedPayload;
            if (command === 'resume_auto_sync') return statePayload;
            return null;
        });

        const paused = await pauseAutoSync();
        const resumed = await resumeAutoSync();

        expect(calls).toContainEqual({ command: 'pause_auto_sync', args: undefined });
        expect(calls).toContainEqual({ command: 'resume_auto_sync', args: undefined });
        expect(paused.paused).toBe(true);
        expect(paused.pause_cause).toBe('user_paused');
        expect(paused.accounts[0].pause_cause).toBe('user_paused');
        expect(resumed.paused).toBe(false);
    });

    it('normaliza una respuesta vacía sin romper la vista', async () => {
        mockInvoke(() => null);

        const state = await getSyncSchedulerState();

        expect(state).toEqual({
            auto_sync_enabled: false,
            paused: false,
            pause_cause: null,
            accounts: [],
        });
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

    it('expone las tres funciones en el namespace del API', () => {
        expect(syncSchedulerApi.getSyncSchedulerState).toBe(getSyncSchedulerState);
        expect(syncSchedulerApi.pauseAutoSync).toBe(pauseAutoSync);
        expect(syncSchedulerApi.resumeAutoSync).toBe(resumeAutoSync);
    });
});
