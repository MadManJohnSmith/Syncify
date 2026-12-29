/**
 * Tipos del scheduler de auto-sync (issue #464).
 *
 * Espejo del contrato de `src-tauri/src/commands/sync_scheduler.rs`: la causa
 * de pausa viaja como literal estable (`PauseCause::as_str`), nunca como
 * mensaje libre, para que la UI pueda traducirla sin comparar textos.
 */

/** Causas de pausa emitidas por el scheduler (#455). */
export type SyncSchedulerPauseCause =
    | 'user_paused'
    | 'auto_sync_disabled'
    | 'offline'
    | 'environment_paused';

/** Una cuenta participante con su próximo turno y su estado de pausa. */
export interface SyncSchedulerAccount {
    account_id: number;
    service: string;
    /** Nombre visible de la cuenta; `null` si la BD no lo trae. */
    display_name: string | null;
    /**
     * Próximo turno en RFC 3339 UTC (`last_synced + intervalo`, o el deadline
     * del backoff tras un fallo). `null` mientras el scheduler no lo calcula.
     */
    next_run: string | null;
    paused: boolean;
    pause_cause: SyncSchedulerPauseCause | null;
    /** Fallos consecutivos: > 0 significa que `next_run` es un backoff. */
    consecutive_failures: number;
}

/** Una plantilla de migración programada con su próximo turno, pausa y fallo. */
export interface SyncSchedulerTemplate {
    template_id: number;
    name: string;
    source_service: string;
    destination_service: string;
    next_run: string | null;
    paused: boolean;
    pause_cause: SyncSchedulerPauseCause | null;
    consecutive_failures: number;
    last_failure: string | null;
    needs_reauth: boolean;
    schedule_enabled?: boolean;
}

/** Estado observable del scheduler tal como lo devuelve el IPC. */
export interface SyncSchedulerState {
    auto_sync_enabled: boolean;
    paused: boolean;
    pause_cause: SyncSchedulerPauseCause | null;
    accounts: SyncSchedulerAccount[];
    templates: SyncSchedulerTemplate[];
}
