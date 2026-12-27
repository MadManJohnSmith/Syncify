/**
 * Metadata Review API (80c, #437)
 *
 * Wraps the two additive IPC commands over `metadata_reviews` (0126):
 * contradictions between the local catalog and the provider with both frozen
 * values, and the human resolution. `accept_provider` is the only decision
 * that rewrites the catalog; `keep_local` and `dismiss` leave it untouched.
 * The review row keeps `resolved_value` and `resolved_at` as the trace.
 *
 * Views must call these wrappers, never `invoke` directly.
 */

import { asArray, asNumber, asRecord, asString, optionalNumber, optionalString } from './normalize';
import { invokeCommand } from './tauri';

export type MetadataReviewFilter = 'pending' | 'closed' | 'all';
export type MetadataReviewResolution = 'keep_local' | 'accept_provider' | 'dismiss';

export interface MetadataReview {
    id: number;
    track_id: number;
    track_title: string | null;
    track_artist: string | null;
    field: string;
    service_id: number;
    service_name: string;
    account_id: number | null;
    account_name: string | null;
    service_track_id: string;
    local_value: string;
    provider_value: string;
    status: string;
    resolved_value: string | null;
    created_at: string;
    updated_at: string;
    resolved_at: string | null;
}

export interface MetadataReviewDecision {
    review_id: number;
    resolution: MetadataReviewResolution;
}

export interface ResolvedMetadataReview {
    id: number;
    track_id: number;
    field: string;
    status: string;
    resolved_value: string | null;
}

function normalizeReview(raw: unknown): MetadataReview | null {
    const rec = asRecord(raw);
    if (!rec) return null;
    const id = asNumber(rec.id, Number.NaN);
    const trackId = asNumber(rec.track_id, Number.NaN);
    if (!Number.isFinite(id) || !Number.isFinite(trackId)) return null;
    return {
        id,
        track_id: trackId,
        track_title: optionalString(rec.track_title),
        track_artist: optionalString(rec.track_artist),
        field: asString(rec.field),
        service_id: asNumber(rec.service_id),
        service_name: asString(rec.service_name),
        account_id: optionalNumber(rec.account_id) ?? null,
        account_name: optionalString(rec.account_name),
        service_track_id: asString(rec.service_track_id),
        local_value: asString(rec.local_value),
        provider_value: asString(rec.provider_value),
        status: asString(rec.status, 'pending'),
        resolved_value: optionalString(rec.resolved_value),
        created_at: asString(rec.created_at),
        updated_at: asString(rec.updated_at),
        resolved_at: optionalString(rec.resolved_at),
    };
}

function normalizeResolution(raw: unknown): ResolvedMetadataReview | null {
    const rec = asRecord(raw);
    if (!rec) return null;
    const id = asNumber(rec.id, Number.NaN);
    if (!Number.isFinite(id)) return null;
    return {
        id,
        track_id: asNumber(rec.track_id),
        field: asString(rec.field),
        status: asString(rec.status),
        resolved_value: optionalString(rec.resolved_value),
    };
}

/**
 * Reviews with both frozen values. The default is the pending queue; `closed`
 * exposes the trace of past decisions and `all` mixes both.
 */
export async function listMetadataReviews(
    status: MetadataReviewFilter = 'pending',
    trackId: number | null = null,
): Promise<MetadataReview[]> {
    const raw = await invokeCommand<unknown>('list_metadata_reviews', {
        status,
        trackId,
    });
    return asArray<unknown>(raw)
        .map(normalizeReview)
        .filter((review): review is MetadataReview => review !== null);
}

/**
 * Close a batch of reviews. The backend is all-or-nothing: one missing or
 * already closed review rolls back the whole batch, including any catalog
 * value already applied by `accept_provider`.
 */
export async function resolveMetadataReviews(
    decisions: MetadataReviewDecision[],
): Promise<ResolvedMetadataReview[]> {
    if (decisions.length === 0) return [];
    const raw = await invokeCommand<unknown>('resolve_metadata_reviews', {
        decisions: decisions.map((decision) => ({
            reviewId: decision.review_id,
            resolution: decision.resolution,
        })),
    });
    return asArray<unknown>(raw)
        .map(normalizeResolution)
        .filter((review): review is ResolvedMetadataReview => review !== null);
}
