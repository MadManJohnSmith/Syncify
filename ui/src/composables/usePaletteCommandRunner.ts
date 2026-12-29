/**
 * Shared runner for long-running Command Palette actions.
 *
 * Registers every long-running job in `useGlobalTasks` before awaiting backend
 * work, guards against duplicate active runs, emits immediate toast feedback,
 * and wires cancellation controls for batch favorites and batch lyrics runs.
 */
import { formatActionError } from './useActionError'
import { getFavoriteTracks, getLibrary, exportLibrary } from '@/api/library'
import { enqueueDownloads, enqueueRefusal } from '@/api/downloadEnqueue'
import { syncService } from '@/api/accounts'
import {
  batchFetchLyricsWithProgress,
  cancelBatchFetchLyrics,
  newBatchRunId,
} from '@/api/lyrics'
import {
  useGlobalTasks,
  parseServiceAndPhase,
  generateTaskId,
} from '@/composables/useGlobalTasks'
import { formatServiceName } from '@/utils/serviceMetadata'
import { useEventBus, TauriEvents } from '@/composables/useEventBus'
import { useToast } from '@/composables/useToast'

const FAVORITES_PAGE_SIZE = 200
const LIBRARY_PAGE_SIZE = 200

export const PALETTE_TASK_IDS = {
  downloadFavorites: 'batch-download-favorites',
  fetchLyrics: 'lyrics-batch-all',
  exportLibrary: 'export-library',
} as const

function errorMessage(err: unknown): string {
  return formatActionError(err)
}

export function usePaletteCommandRunner() {
  const globalTasks = useGlobalTasks()
  const toast = useToast()
  const eventBus = useEventBus()

  function isTaskActive(taskId: string): boolean {
    const existing = globalTasks.tasks.value.get(taskId)
    return existing?.status === 'running' || existing?.status === 'paused'
  }

  async function runServiceSync(serviceId: string): Promise<boolean> {
    const { rootService, formattedName } = parseServiceAndPhase(serviceId)
    const displayName = formattedName || formatServiceName(serviceId) || serviceId
    const taskId = generateTaskId('sync', rootService)

    if (isTaskActive(taskId)) {
      toast.info(`${displayName} sync already in progress`, 'Check Background Processes for live progress.')
      return false
    }

    globalTasks.startSyncTask(rootService)
    toast.info(`Syncing ${displayName}...`, 'Progress is visible in Background Processes.')

    try {
      const result = await syncService(rootService)
      if (result.success) {
        const imported =
          result.tracksChangedUnique ??
          result.tracks_changed_unique ??
          result.importedTracksTotal ??
          result.imported_tracks_total
        const favorites =
          result.favoritesSeen ??
          result.favorites_seen ??
          result.favoriteTracksTotal ??
          result.favorite_tracks_total
        globalTasks.completeTask(taskId, true, undefined, {
          imported: typeof imported === 'number' ? imported : undefined,
          favorites: typeof favorites === 'number' ? favorites : undefined,
          message: result.message,
        })
        await eventBus.emit('library-updated')
        toast.success(
          `${displayName} sync finished`,
          typeof imported === 'number' ? `${imported} track(s) imported.` : result.message,
        )
        return true
      }

      const reason = result.message || result.errors?.[0] || 'Sync failed'
      globalTasks.completeTask(taskId, false, reason, { requiresAuth: false })
      toast.error(`${displayName} sync failed`, reason)
      return false
    } catch (err) {
      const msg = errorMessage(err)
      globalTasks.failSyncTask(rootService, msg, msg.includes('RequiresAuth'))
      toast.error(`${displayName} sync failed`, msg)
      return false
    }
  }

  async function runDownloadFavorites(): Promise<boolean> {
    const taskId = PALETTE_TASK_IDS.downloadFavorites
    if (isTaskActive(taskId)) {
      toast.info('Favorites download already in progress', 'Check Background Processes for live progress.')
      return false
    }

    const controller = new AbortController()
    globalTasks.addTask(
      {
        id: taskId,
        type: 'batch',
        name: 'Queueing favorites',
        description: 'Collecting favorite tracks...',
        status: 'running',
        progress: 0,
        current: 0,
        total: 0,
      },
      {
        onCancel: () => {
          controller.abort()
        },
      },
    )
    toast.info('Collecting favorites to download...', 'You can cancel from Background Processes.')

    try {
      const ids: number[] = []
      let offset = 0

      for (;;) {
        if (controller.signal.aborted) {
          globalTasks.completeTask(taskId, false, 'Cancelled')
          toast.info('Favorites download cancelled', 'Stopped before queueing downloads.')
          return false
        }

        const page = await getFavoriteTracks(offset, FAVORITES_PAGE_SIZE)

        if (controller.signal.aborted) {
          globalTasks.completeTask(taskId, false, 'Cancelled')
          toast.info('Favorites download cancelled', 'Stopped before queueing downloads.')
          return false
        }

        ids.push(...page.tracks.map(t => t.id))
        const collected = ids.length
        const total = page.total > 0 ? page.total : collected
        const progress = total > 0 ? Math.min(95, Math.round((collected / total) * 95)) : 0
        globalTasks.updateTaskProgress(
          taskId,
          progress,
          collected,
          total,
          `Collected ${collected} of ${total} favorite tracks`,
        )

        if (!page.has_more || page.tracks.length === 0) break
        offset += page.tracks.length
      }

      const uniqueIds = [...new Set(ids)]
      if (uniqueIds.length === 0) {
        globalTasks.completeTask(taskId, true, undefined, { message: 'No favorites to download' })
        toast.info('No favorites to download', 'Mark tracks as favorite first.')
        return false
      }

      globalTasks.updateTaskProgress(
        taskId,
        95,
        uniqueIds.length,
        uniqueIds.length,
        `Queueing ${uniqueIds.length} track(s)...`,
      )
      const res = await enqueueDownloads({
        target: 'tracks',
        trackIds: uniqueIds,
        priority: 50,
        allowFallback: true,
      })
      globalTasks.completeTask(taskId, true, undefined, {
        message: `${res.enqueued} track(s) queued`,
      })

      const refusal = enqueueRefusal(res)
      if (refusal) toast.info('Nothing queued', refusal)
      else toast.success('Favorites queued', `${res.enqueued} track(s) added to the download queue.`)
      return true
    } catch (err) {
      if (controller.signal.aborted) {
        globalTasks.completeTask(taskId, false, 'Cancelled')
        toast.info('Favorites download cancelled', 'Stopped before queueing downloads.')
        return false
      }
      const msg = errorMessage(err)
      globalTasks.completeTask(taskId, false, msg)
      toast.error('Failed to run "Download all favorites"', msg)
      return false
    }
  }

  async function runBatchFetchLyrics(): Promise<boolean> {
    const taskId = PALETTE_TASK_IDS.fetchLyrics
    if (isTaskActive(taskId)) {
      toast.info('Lyrics fetch already in progress', 'Check Background Processes for live progress.')
      return false
    }

    const runId = newBatchRunId()
    const controller = new AbortController()
    let unlisten: (() => void) | null = null

    globalTasks.addTask(
      {
        id: taskId,
        type: 'lyrics',
        name: 'Fetching missing lyrics',
        description: 'Scanning library for tracks without lyrics...',
        status: 'running',
        progress: 0,
        current: 0,
        total: 0,
      },
      {
        onCancel: async () => {
          controller.abort()
          await cancelBatchFetchLyrics(runId)
        },
      },
    )
    toast.info('Fetching lyrics for library tracks...', 'Progress and Cancel are in Background Processes.')

    try {
      const targetIds: number[] = []
      let offset = 0

      for (;;) {
        if (controller.signal.aborted) {
          globalTasks.completeTask(taskId, false, 'Cancelled')
          toast.info('Lyrics fetch cancelled', 'Stopped before fetching lyrics.')
          return false
        }

        const page = await getLibrary(offset, LIBRARY_PAGE_SIZE)

        if (controller.signal.aborted) {
          globalTasks.completeTask(taskId, false, 'Cancelled')
          toast.info('Lyrics fetch cancelled', 'Stopped before fetching lyrics.')
          return false
        }

        for (const track of page.tracks) {
          if (!track.lyrics_type || track.lyrics_type === 'none') {
            targetIds.push(track.id)
          }
        }

        if (!page.has_more || page.tracks.length === 0) break
        offset += page.tracks.length
      }

      const uniqueIds = [...new Set(targetIds)]
      if (uniqueIds.length === 0) {
        globalTasks.completeTask(taskId, true, undefined, { message: 'All tracks already have lyrics' })
        toast.info('No missing lyrics', 'All library tracks already have lyrics.')
        return false
      }

      globalTasks.updateTaskProgress(
        taskId,
        0,
        0,
        uniqueIds.length,
        `Fetching lyrics for ${uniqueIds.length} track(s)...`,
      )

      unlisten = await eventBus.on<{
        status?: string
        current?: number
        total?: number
        track?: string
        message?: string
      }>(TauriEvents.LYRICS_FETCH_PROGRESS, (payload) => {
        const current = typeof payload?.current === 'number' ? payload.current : 0
        const total = typeof payload?.total === 'number' && payload.total > 0 ? payload.total : uniqueIds.length
        const progress = total > 0 ? Math.min(100, Math.round((current / total) * 100)) : 0
        const detail = payload?.track || payload?.message || `Processed ${current} of ${total}`
        globalTasks.updateTaskProgress(taskId, progress, current, total, detail)
      })

      const result = await batchFetchLyricsWithProgress(uniqueIds, runId)

      if (result.cancelled || controller.signal.aborted) {
        globalTasks.completeTask(taskId, false, 'Cancelled')
        toast.info(
          'Lyrics fetch cancelled',
          `${result.fetched} fetched, ${result.failed} failed, ${result.skipped} skipped before stopping.`,
        )
        return false
      }

      globalTasks.completeTask(taskId, true, undefined, {
        message: `${result.fetched} fetched, ${result.failed} failed, ${result.skipped} skipped`,
      })
      toast.success(
        'Lyrics fetch finished',
        `${result.fetched} fetched, ${result.failed} failed, ${result.skipped} skipped.`,
      )
      return true
    } catch (err) {
      if (controller.signal.aborted) {
        globalTasks.completeTask(taskId, false, 'Cancelled')
        toast.info('Lyrics fetch cancelled', 'Stopped fetching lyrics.')
        return false
      }
      const msg = errorMessage(err)
      globalTasks.completeTask(taskId, false, msg)
      toast.error('Failed to run "Fetch lyrics for all tracks"', msg)
      return false
    } finally {
      if (unlisten) unlisten()
    }
  }

  async function runExportLibrary(): Promise<boolean> {
    const taskId = PALETTE_TASK_IDS.exportLibrary
    if (isTaskActive(taskId)) {
      toast.info('Library export already in progress', 'Check Background Processes for live progress.')
      return false
    }

    globalTasks.addTask({
      id: taskId,
      type: 'export',
      name: 'Exporting library',
      description: 'Writing library export file...',
      status: 'running',
      progress: 0,
    })
    toast.info('Exporting library...', 'Progress is visible in Background Processes.')

    try {
      const result = await exportLibrary()
      globalTasks.completeTask(taskId, true, undefined, {
        message: `${result.tracks_count} track(s) exported`,
      })
      toast.success(
        'Library exported',
        `${result.tracks_count} track(s) written to ${result.file_path}`,
      )
      return true
    } catch (err) {
      const msg = errorMessage(err)
      globalTasks.completeTask(taskId, false, msg)
      toast.error('Failed to run "Export library"', msg)
      return false
    }
  }

  return {
    runServiceSync,
    runDownloadFavorites,
    runBatchFetchLyrics,
    runExportLibrary,
  }
}
