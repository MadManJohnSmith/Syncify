/**
 * SyncRun — corridas de sincronización con estado (issue #65, ADR-0006).
 *
 * Única puerta IPC para el agregado SyncRun: ninguna vista llama a `invoke`
 * directamente. Este corte cubre Qobuz con scope `favorites`; el resto de
 * proveedores y colecciones responden `Unsupported` desde el backend hasta
 * sus tickets.
 */

import { invokeCommand } from './tauri';
import type { ServiceSyncResult } from './types/migration';

/** Una corrida de sincronización tal como la devuelve el backend. */
export interface SyncRunRecord {
    id: number;
    account_id: number;
    service_id: number;
    mode: string;
    scope: string;
    /** running | completed | partial | failed | cancelled */
    status: string;
    started_at: string;
    finished_at: string | null;
    /** Total que el proveedor reporta; null si no lo publica (desconocida). */
    reported_total: number | null;
    imported_total: number;
    error_count: number;
}

/**
 * Cobertura de una colección (eje de cobertura, ADR-0006 decisión 5).
 * `percent` es `null` cuando el total es desconocido o cero: la UI no debe
 * pintar un 100 % que el proveedor no reportó.
 */
export interface SyncRunCollectionCoverage {
    collection: string;
    reported: number | null;
    imported: number;
    /** reported | imported | unknown */
    coverage: string;
    percent: number | null;
}

/**
 * Entrada del historial: la fila persistida más el estado efectivo del eje de
 * ejecución. El backend lo deriva al leer — una corrida `completed` que dejó
 * huecos de cobertura se muestra `partial` (ADR-0006, decisión 5) — y `status`
 * conserva lo persistido. Ausente en la ruta de compatibilidad sin el comando
 * nuevo.
 */
export interface SyncRunHistoryEntry extends SyncRunRecord {
    effective_state?: string;
}

/**
 * Estado de la cuenta en dos ejes: la corrida más reciente (ejecución) y la
 * cobertura agregada por colección, con el historial retenido de 20 corridas.
 */
export interface AccountSyncStatus {
    account_id: number;
    /** Estado efectivo de la corrida más reciente; null sin historial. */
    run_state: string | null;
    has_running_run: boolean;
    collections: SyncRunCollectionCoverage[];
    history: SyncRunHistoryEntry[];
}

export interface StartSyncRunResponse {
    run_id: number;
    status: string;
}

export interface CancelSyncRunResponse {
    cancel_requested: boolean;
    status: string;
}

/** Lanza la corrida de una cuenta y devuelve su id ya persistido. */
export async function startSyncRun(accountId: number, scope: string = 'favorites'): Promise<StartSyncRunResponse> {
    return invokeCommand<StartSyncRunResponse>('start_sync_run', { accountId, scope });
}

/** Pide la cancelación: se atiende en el límite de página conservando lo importado. */
export async function cancelSyncRun(runId: number): Promise<CancelSyncRunResponse> {
    return invokeCommand<CancelSyncRunResponse>('cancel_sync_run', { runId });
}

/** Lee una corrida por id. */
export async function getSyncRun(runId: number): Promise<SyncRunRecord> {
    return invokeCommand<SyncRunRecord>('get_sync_run', { runId });
}

/** Historial de corridas de la cuenta, la más reciente primero. */
export async function listSyncRuns(accountId: number, limit?: number): Promise<SyncRunRecord[]> {
    return invokeCommand<SyncRunRecord[]>('list_sync_runs', {
        accountId,
        limit: limit ?? null,
    });
}

/** Estado de la cuenta en dos ejes con su historial retenido (issue #71). */
export async function getAccountSyncStatus(accountId: number): Promise<AccountSyncStatus> {
    return invokeCommand<AccountSyncStatus>('get_account_sync_status', { accountId });
}

/** Cobertura por colección de una corrida concreta. */
export async function getSyncRunCoverage(runId: number): Promise<SyncRunCollectionCoverage[]> {
    return invokeCommand<SyncRunCollectionCoverage[]>('get_sync_run_coverage', { runId });
}

/**
 * Alcances del sync manual de una cuenta (issue #78, ADR-0006 decisión 25):
 * la cuenta entera o una sola colección.
 */
export type ManualSyncScope = 'account' | 'favorites' | 'playlists' | 'albums' | 'artists';

/**
 * Sincroniza una cuenta con el alcance pedido por el orquestador común. Si el
 * servicio ya tiene una corrida activa, la petición espera su turno (fase
 * `queued` en `sync-progress`); otro servicio corre en paralelo.
 */
export async function syncAccountScope(accountId: number, scope: ManualSyncScope): Promise<ServiceSyncResult> {
    return invokeCommand<ServiceSyncResult>('sync_account_scope', { accountId, scope });
}

export const syncRunsApi = {
    syncAccountScope,
    startSyncRun,
    cancelSyncRun,
    getSyncRun,
    listSyncRuns,
    getAccountSyncStatus,
    getSyncRunCoverage,
};
