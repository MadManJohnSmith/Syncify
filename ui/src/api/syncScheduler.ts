/**
 * Scheduler de auto-sync (issue #464): única puerta a los comandos Rust.
 *
 * `get_sync_scheduler_state` devuelve el próximo turno por cuenta y la pausa
 * efectiva con su causa; `pause_auto_sync` y `resume_auto_sync` la cambian y
 * devuelven el estado ya actualizado, sin que la vista tenga que releer.
 * Ninguna vista llama a `invoke` directamente.
 */

import { invokeCommand } from './tauri';
import {
    asArray,
    asBoolean,
    asNumber,
    asRecord,
    asString,
    optionalString,
} from './normalize';
import type {
    SyncSchedulerAccount,
    SyncSchedulerPauseCause,
    SyncSchedulerState,
    SyncSchedulerTemplate,
} from './types/syncScheduler';

const PAUSE_CAUSES: readonly SyncSchedulerPauseCause[] = [
    'user_paused',
    'auto_sync_disabled',
    'offline',
    'environment_paused',
];

function asPauseCause(value: unknown): SyncSchedulerPauseCause | null {
    return typeof value === 'string' && (PAUSE_CAUSES as readonly string[]).includes(value)
        ? (value as SyncSchedulerPauseCause)
        : null;
}

function normalizeAccount(raw: unknown): SyncSchedulerAccount {
    const record = asRecord(raw) ?? {};
    return {
        account_id: asNumber(record.account_id),
        service: asString(record.service),
        display_name: optionalString(record.display_name),
        next_run: optionalString(record.next_run),
        paused: asBoolean(record.paused, false),
        pause_cause: asPauseCause(record.pause_cause),
        consecutive_failures: asNumber(record.consecutive_failures),
    };
}

function normalizeTemplate(raw: unknown): SyncSchedulerTemplate {
    const record = asRecord(raw) ?? {};
    const template: SyncSchedulerTemplate = {
        template_id: asNumber(record.template_id),
        name: asString(record.name),
        source_service: asString(record.source_service),
        destination_service: asString(record.destination_service),
        next_run: optionalString(record.next_run),
        paused: asBoolean(record.paused, false),
        pause_cause: asPauseCause(record.pause_cause),
        consecutive_failures: asNumber(record.consecutive_failures),
        last_failure: optionalString(record.last_failure),
        needs_reauth: asBoolean(record.needs_reauth, false),
    };
    if (record.schedule_enabled !== undefined) {
        template.schedule_enabled = asBoolean(record.schedule_enabled, true);
    }
    return template;
}

/**
 * Normaliza la respuesta: una instantánea vacía o una cuenta sin nombre no
 * puede tumbar la vista. Los campos ausentes toman su valor neutro.
 */
function normalizeState(raw: unknown): SyncSchedulerState {
    const record = asRecord(raw) ?? {};
    return {
        auto_sync_enabled: asBoolean(record.auto_sync_enabled, false),
        paused: asBoolean(record.paused, false),
        pause_cause: asPauseCause(record.pause_cause),
        accounts: asArray<unknown>(record.accounts).map(normalizeAccount),
        templates: asArray<unknown>(record.templates).map(normalizeTemplate),
    };
}

/** Lee el estado del scheduler: próximo turno por cuenta y pausa con causa. */
export async function getSyncSchedulerState(): Promise<SyncSchedulerState> {
    const raw = await invokeCommand<unknown>('get_sync_scheduler_state');
    return normalizeState(raw);
}

/** Pausa el auto-sync y devuelve el estado resultante. */
export async function pauseAutoSync(): Promise<SyncSchedulerState> {
    const raw = await invokeCommand<unknown>('pause_auto_sync');
    return normalizeState(raw);
}

/** Reanuda el auto-sync y devuelve el estado resultante. */
export async function resumeAutoSync(): Promise<SyncSchedulerState> {
    const raw = await invokeCommand<unknown>('resume_auto_sync');
    return normalizeState(raw);
}

export const syncSchedulerApi = {
    getSyncSchedulerState,
    pauseAutoSync,
    resumeAutoSync,
};
