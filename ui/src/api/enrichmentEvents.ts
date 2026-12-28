/**
 * Contrato tipado del canal `enrichment-progress`.
 *
 * El backend define la misma forma en `src-tauri/src/events.rs`. Cualquier
 * cambio debe hacerse en ambos lados. El decoder ignora eventos desconocidos
 * para no romper la UI si un productor nuevo añade otra variante.
 */

import { normalizeEnrichmentJobSummary } from './enrichment'
import type { EnrichmentJobSummary, EnrichmentMode, JobStatus } from './types'

export type MusicBrainzStatus = 'started' | 'processing' | 'completed'

export interface MusicBrainzProgress {
  kind: 'musicbrainz'
  status: MusicBrainzStatus
  total: number
  current: number
  enriched: number
  failed: number
  currentTrack: string | null
}

export interface IncrementalProgressEvent {
  kind: 'incrementalProgress'
  jobId: string
  mode: EnrichmentMode
  status: JobStatus
  totalTracks: number
  processedTracks: number
  modifiedTracks: number
  skippedCompleteTracks: number
  skippedPrecedenceTracks: number
  failedTracks: number
  currentTrack: string | null
  currentPhase: string | null
  availableSources: string[]
  startedAt: string
  completedAt: string | null
}

export interface IncrementalSummaryEvent extends EnrichmentJobSummary {
  kind: 'incrementalSummary'
}

export type EnrichmentEvent =
  | MusicBrainzProgress
  | IncrementalProgressEvent
  | IncrementalSummaryEvent

const STATUSES: readonly MusicBrainzStatus[] = ['started', 'processing', 'completed']
const VALID_MODES: readonly EnrichmentMode[] = ['incomplete_only', 'revalidate_all', 'selection']
const VALID_JOB_STATUSES: readonly JobStatus[] = [
  'queued',
  'running',
  'completed',
  'cancelled',
  'failed',
]

function asCount(value: unknown): number {
  return typeof value === 'number' && Number.isFinite(value) && value >= 0 ? value : 0
}

function asMode(value: unknown): EnrichmentMode {
  return typeof value === 'string' && (VALID_MODES as readonly string[]).includes(value)
    ? (value as EnrichmentMode)
    : 'incomplete_only'
}

function asJobStatus(value: unknown): JobStatus {
  return typeof value === 'string' && (VALID_JOB_STATUSES as readonly string[]).includes(value)
    ? (value as JobStatus)
    : 'queued'
}

function asStringOrNull(value: unknown): string | null {
  return typeof value === 'string' ? value : null
}

function asStringArray(value: unknown): string[] {
  if (!Array.isArray(value)) return []
  return value.filter((item): item is string => typeof item === 'string')
}

function parseIncrementalProgress(record: Record<string, unknown>): IncrementalProgressEvent {
  const rawJobId = record.jobId ?? record.job_id
  const rawStartedAt = record.startedAt ?? record.started_at
  return {
    kind: 'incrementalProgress',
    jobId: typeof rawJobId === 'string' && rawJobId.length > 0 ? rawJobId : 'unknown-job',
    mode: asMode(record.mode),
    status: asJobStatus(record.status),
    totalTracks: asCount(record.totalTracks ?? record.total_tracks),
    processedTracks: asCount(record.processedTracks ?? record.processed_tracks),
    modifiedTracks: asCount(record.modifiedTracks ?? record.modified_tracks),
    skippedCompleteTracks: asCount(record.skippedCompleteTracks ?? record.skipped_complete_tracks),
    skippedPrecedenceTracks: asCount(
      record.skippedPrecedenceTracks ?? record.skipped_precedence_tracks
    ),
    failedTracks: asCount(record.failedTracks ?? record.failed_tracks),
    currentTrack: asStringOrNull(record.currentTrack ?? record.current_track),
    currentPhase: asStringOrNull(record.currentPhase ?? record.current_phase),
    availableSources: asStringArray(record.availableSources ?? record.available_sources),
    startedAt: typeof rawStartedAt === 'string' ? rawStartedAt : '',
    completedAt: asStringOrNull(record.completedAt ?? record.completed_at),
  }
}

export function parseEnrichmentEvent(payload: unknown): EnrichmentEvent | null {
  if (payload === null || typeof payload !== 'object') return null

  const record = payload as Record<string, unknown>

  if (record.kind === 'incrementalProgress') {
    return parseIncrementalProgress(record)
  }

  if (record.kind === 'incrementalSummary') {
    return {
      kind: 'incrementalSummary',
      ...normalizeEnrichmentJobSummary(record),
    }
  }

  if (record.kind !== 'musicbrainz') return null
  if (
    typeof record.status !== 'string' ||
    !(STATUSES as readonly string[]).includes(record.status)
  ) {
    return null
  }

  return {
    kind: 'musicbrainz',
    status: record.status as MusicBrainzStatus,
    total: asCount(record.total),
    current: asCount(record.current),
    enriched: asCount(record.enriched),
    failed: asCount(record.failed),
    currentTrack: typeof record.currentTrack === 'string' ? record.currentTrack : null,
  }
}
