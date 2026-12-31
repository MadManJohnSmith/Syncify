import { invoke } from "@tauri-apps/api/core";
import { onLibraryPagesInvalidated } from "@/composables/libraryCacheInvalidation";
import { asArray, asNumber, asRecord, asString } from "./normalize";

export interface StorageFormatCount {
    format: string;
    size_bytes: number;
}

export interface StorageStats {
    used_bytes: number;
    total_bytes: number;
    available_bytes: number;
    path: string;
    breakdown: StorageFormatCount[];
}

/**
 * Short-lived frontend TTL (5 s) so simultaneous or back-to-back reads from
 * StatusBar, DashboardView, and diagnosticReport share a single IPC call
 * while still observing backend cache invalidations promptly.
 */
export const STORAGE_STATS_CACHE_TTL_MS = 5_000;

let cachedStats: { value: StorageStats; expiresAt: number } | null = null;
let inFlightRequest: Promise<StorageStats> | null = null;
let cacheGeneration = 0;

// Downloads and deletions change what the disk holds.
onLibraryPagesInvalidated(() => invalidateStorageStatsCache());

function normalizeStorageStats(raw: unknown): StorageStats {
    const rec = asRecord(raw);
    return {
        used_bytes: asNumber(rec?.used_bytes),
        total_bytes: asNumber(rec?.total_bytes),
        available_bytes: asNumber(rec?.available_bytes),
        path: asString(rec?.path),
        breakdown: asArray<StorageFormatCount>(rec?.breakdown)
            .filter((item) => asRecord(item) !== null)
            .map((item) => ({
                format: asString(asRecord(item)?.format),
                size_bytes: asNumber(asRecord(item)?.size_bytes),
            })),
    };
}

/**
 * Clear the short-lived frontend storage stats cache and prevent any stale
 * in-flight response from repopulating it.
 */
export function invalidateStorageStatsCache(): void {
    cachedStats = null;
    inFlightRequest = null;
    cacheGeneration += 1;
}

if (import.meta.env.MODE === 'test') {
    (globalThis as { __syncifyInvalidateStorageStatsCache?: () => void }).__syncifyInvalidateStorageStatsCache =
        invalidateStorageStatsCache;
}

/**
 * Get storage statistics with defensive defaults so a partial backend payload
 * can never crash dashboard rendering. Simultaneous callers share a single
 * in-flight IPC request, and recent results are served from a short-lived cache.
 */
export async function getStorageStats(): Promise<StorageStats> {
    if (cachedStats && Date.now() < cachedStats.expiresAt) {
        return cachedStats.value;
    }

    if (inFlightRequest) {
        return inFlightRequest;
    }

    const requestGeneration = cacheGeneration;
    const request = invoke<unknown>("get_storage_stats")
        .then((raw) => {
            const normalized = normalizeStorageStats(raw);
            if (requestGeneration === cacheGeneration) {
                cachedStats = {
                    value: normalized,
                    expiresAt: Date.now() + STORAGE_STATS_CACHE_TTL_MS,
                };
            }
            return normalized;
        })
        .finally(() => {
            if (inFlightRequest === request) {
                inFlightRequest = null;
            }
        });

    inFlightRequest = request;
    return request;
}
