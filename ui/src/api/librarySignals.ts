/**
 * Library signals (#527, #529, #532): local rules that point at junk lyrics,
 * messy tags and explicit lyrics without the provider flag. Listing writes
 * nothing; only a person accepts or dismisses.
 *
 * Views must call these wrappers, never `invoke` directly.
 */
import { asArray, asNumber, asRecord, asString, optionalString } from './normalize';
import { invokeCommand } from './tauri';

export interface LibrarySignal {
    track_id: number;
    code: string;
    evidence: string;
    title: string;
    artist: string;
    proposed_title: string | null;
    can_accept: boolean;
}

export interface LibrarySignals {
    total: number;
    signals: LibrarySignal[];
}

export async function listLibrarySignals(trackId?: number): Promise<LibrarySignals> {
    const raw = asRecord(
        await invokeCommand<unknown>(
            'list_library_signals',
            trackId !== undefined ? { trackId } : undefined,
        ),
    );
    const signals = asArray<unknown>(raw?.signals)
        .map(asRecord)
        .filter((rec): rec is Record<string, unknown> => rec !== null)
        .map((rec) => ({
            track_id: asNumber(rec.track_id),
            code: asString(rec.code),
            evidence: asString(rec.evidence),
            title: asString(rec.title),
            artist: asString(rec.artist),
            proposed_title: optionalString(rec.proposed_title),
            can_accept: rec.can_accept === true,
        }));
    return { total: asNumber(raw?.total, signals.length), signals };
}

export async function resolveLibrarySignal(signal: LibrarySignal, accept: boolean): Promise<void> {
    await invokeCommand<unknown>('resolve_library_signal', {
        trackId: signal.track_id,
        code: signal.code,
        evidence: signal.evidence,
        accept,
    });
}

/** Deletes the on-device history of review choices. The library is untouched. */
export async function deleteDecisionHistory(): Promise<void> {
    await invokeCommand<unknown>('delete_decision_history');
}
