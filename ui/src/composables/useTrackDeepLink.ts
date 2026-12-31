import { onDeactivated, onUnmounted } from 'vue'
import { libraryApi, type TrackDetail, type TrackDetailError } from '@/api/library'
import type { LibraryTrack } from '@/api/types'
import { useRouteQuery, type UseRouteQueryOptions } from '@/composables/useRouteQuery'

export interface TrackDeepLinkResolvedContext {
  targetId: number
  /** True when the track was fetched via `getTrackDetail` (not in loaded rows). */
  fromDetail: boolean
  /** Returns true while the component is mounted and no newer lookup has started. */
  isCurrent: () => boolean
}

export interface UseTrackDeepLinkOptions<TTrack> {
  /** Query parameter key to observe (defaults to `'trackId'`). */
  queryKey?: string
  /** Optional initial load promise to await before checking loaded rows. */
  waitForInitialLoad?: () => Promise<unknown> | null | undefined
  /** Look up an already-loaded row by ID so page-1 hits make zero extra IPC calls. */
  findLoaded: (trackId: number) => TTrack | undefined
  /** Map a `LibraryTrack` returned by `getTrackDetail` into the view row model. */
  mapTrack: (track: LibraryTrack) => TTrack
  /** Optional override for fetching a single track detail (defaults to `libraryApi.getTrackDetail`). */
  fetchTrackDetail?: (trackId: number) => Promise<TrackDetail>
  /** Invoked when the target track is resolved and the lookup token is still current. */
  onResolved: (track: TTrack, context: TrackDeepLinkResolvedContext) => void | Promise<void>
  /** Optional route override forwarded to `useRouteQuery`. */
  route?: UseRouteQueryOptions['route']
  /** Optional router override forwarded to `useRouteQuery`. */
  router?: UseRouteQueryOptions['router']
}

/**
 * Parses a positive integer track ID from a route query value.
 * Returns `null` for non-numeric, non-positive, fractional, or empty values.
 */
export function parsePositiveTrackId(raw: string): number | null {
  const trimmed = raw.trim()
  if (!trimmed) return null
  const id = Number(trimmed)
  if (!Number.isInteger(id) || id <= 0) return null
  return id
}

/**
 * Type guard for typed `track_not_found` rejections returned by `libraryApi.getTrackDetail`.
 */
export function isTrackNotFoundError(error: unknown): error is Extract<TrackDetailError, { kind: 'track_not_found' }> {
  return (
    typeof error === 'object'
    && error !== null
    && 'kind' in error
    && (error as { kind?: unknown }).kind === 'track_not_found'
  )
}

/**
 * Resolves numeric `?trackId=` deep links in O(1): checks already-loaded rows
 * first (0 IPC calls for hits on the current page), and falls back to a single
 * `libraryApi.getTrackDetail(targetId)` IPC call for off-page tracks instead of
 * crawling sequential `get_library` pages.
 *
 * Enforces monotonic lookup tokens and mount/deactivation guards so superseded
 * async responses never hijack selection, and ignores invalid or missing IDs
 * without clearing the current selection.
 */
export function useTrackDeepLink<TTrack>(options: UseTrackDeepLinkOptions<TTrack>): void {
  const queryKey = options.queryKey ?? 'trackId'
  const fetchDetail = options.fetchTrackDetail ?? libraryApi.getTrackDetail

  let mounted = true
  let lookupToken = 0

  onDeactivated(() => {
    // Cancel any in-flight detail lookup when a <KeepAlive> view deactivates.
    lookupToken++
  })

  onUnmounted(() => {
    mounted = false
    lookupToken++
  })

  async function resolveTrackId(rawTrackId: string): Promise<void> {
    const targetId = parsePositiveTrackId(rawTrackId)
    if (targetId === null) return

    const token = ++lookupToken
    const isCurrent = () => mounted && token === lookupToken

    const initialLoad = options.waitForInitialLoad?.()
    if (initialLoad) {
      await initialLoad
    }
    if (!isCurrent()) return

    const loaded = options.findLoaded(targetId)
    if (loaded !== undefined) {
      await options.onResolved(loaded, { targetId, fromDetail: false, isCurrent })
      return
    }

    let detail: TrackDetail
    try {
      detail = await fetchDetail(targetId)
    } catch (error) {
      if (!isTrackNotFoundError(error)) {
        console.warn(`Failed to resolve deep-linked track ${targetId}:`, error)
      }
      return
    }

    if (!isCurrent() || !detail?.track) return

    const mapped = options.mapTrack(detail.track)
    await options.onResolved(mapped, { targetId, fromDetail: true, isCurrent })
  }

  useRouteQuery(queryKey, resolveTrackId, {
    route: options.route,
    router: options.router,
  })
}
