/**
 * Lyrics source credentials API (LY04b, #419).
 *
 * The backend never returns the secret: `get_lyrics_source_credential_status`
 * answers presence plus a mask, and the probe returns one of three typed
 * outcomes. This module owns the wire normalisation so a missing field can
 * never crash the Settings view.
 */

import { invokeCommand } from './tauri';
import { trackSave } from './saveStatus';
import { asRecord, asString, optionalString } from './normalize';
import type {
    LyricsSourceCredentialStatus,
    LyricsSourceProbe,
    LyricsSourceProbeStatus,
} from './types';

/** A source that declares (or accepts) a credential in the lyrics engine. */
export interface LyricsCredentialSource {
    providerId: string;
    label: string;
    /** `true` when the source cannot work without a credential. */
    requiresCredential: boolean;
    hint: string;
}

/**
 * Sources with a credential probe (LY04a). Musixmatch shares one usertoken
 * between its two variants, so it is listed once.
 */
export const LYRICS_CREDENTIAL_SOURCES: readonly LyricsCredentialSource[] = [
    {
        providerId: 'spotify_color',
        label: 'Spotify (color lyrics)',
        requiresCredential: true,
        hint: 'Paste the value of the sp_dc cookie from a logged-in open.spotify.com session.',
    },
    {
        providerId: 'musixmatch_richsync',
        label: 'Musixmatch',
        requiresCredential: false,
        hint: 'Optional user token. Without it the engine requests an automatic one.',
    },
];

const CREDENTIAL_SOURCES = new Set(LYRICS_CREDENTIAL_SOURCES.map(s => s.providerId));
const PROBE_STATUSES: readonly LyricsSourceProbeStatus[] = [
    'ok',
    'missing_credential',
    'source_unavailable',
];

/** `true` when the UI knows how to present this provider's credential. */
export function hasLyricsCredentialSource(providerId: string): boolean {
    return CREDENTIAL_SOURCES.has(providerId);
}

function normalizeStatus(raw: unknown): LyricsSourceCredentialStatus {
    const rec = asRecord(raw) ?? {};
    const source = asString(rec.source, 'none');
    return {
        provider_id: asString(rec.provider_id),
        setting_key: asString(rec.setting_key),
        credential_required: rec.credential_required === true,
        configured: rec.configured === true,
        masked: optionalString(rec.masked),
        source: source === 'settings' || source === 'env' ? source : 'none',
    };
}

function normalizeProbe(providerId: string, raw: unknown): LyricsSourceProbe {
    const rec = asRecord(raw) ?? {};
    const status = asString(rec.status, 'source_unavailable') as LyricsSourceProbeStatus;
    return {
        provider_id: asString(rec.provider_id, providerId),
        status: PROBE_STATUSES.includes(status) ? status : 'source_unavailable',
        detail: optionalString(rec.detail),
    };
}

/** Presence and mask of a source credential; never the secret. */
export async function getLyricsSourceCredentialStatus(
    providerId: string,
): Promise<LyricsSourceCredentialStatus> {
    return normalizeStatus(
        await invokeCommand<unknown>('get_lyrics_source_credential_status', { providerId }),
    );
}

/** Save (encrypted at rest) the credential of a source. */
export async function saveLyricsSourceCredential(
    providerId: string,
    credential: string,
): Promise<LyricsSourceCredentialStatus> {
    return normalizeStatus(
        await trackSave(invokeCommand<unknown>('save_lyrics_source_credential', { providerId, credential })),
    );
}

/** Remove the stored credential of a source; an env fallback may still apply. */
export async function clearLyricsSourceCredential(
    providerId: string,
): Promise<LyricsSourceCredentialStatus> {
    return normalizeStatus(
        await trackSave(invokeCommand<unknown>('clear_lyrics_source_credential', { providerId })),
    );
}

/** Run the LY04a probe and return its typed outcome. */
export async function testLyricsSource(providerId: string): Promise<LyricsSourceProbe> {
    return normalizeProbe(
        providerId,
        await invokeCommand<unknown>('test_lyrics_source', { providerId }),
    );
}

export const lyricsCredentialsApi = {
    getLyricsSourceCredentialStatus,
    saveLyricsSourceCredential,
    clearLyricsSourceCredential,
    testLyricsSource,
};
