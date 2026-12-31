import { computed, ref } from 'vue'
import {
  cancelLocalLibrarySync,
  syncLocalLibrary,
  type LocalSyncProgressPayload,
  type LocalSyncReport,
} from '@/api/library'
import { TauriEvents } from '@/api/tauri'
import { useEventBus } from './useEventBus'
import { useGlobalTasks } from './useGlobalTasks'
import { formatActionError } from './useActionError'
import { invalidateLibraryPages } from './libraryCacheInvalidation'

export const LOCAL_SYNC_TASK_ID = 'sync-local'

const directoryPath = ref('')
const recursive = ref(true)
const autoResolveDuplicates = ref(false)
const running = ref(false)
const progress = ref<LocalSyncProgressPayload | null>(null)
const lastReport = ref<LocalSyncReport | null>(null)
const error = ref<string | null>(null)

let unlistenProgress: (() => void) | null = null

function describeProgressPhase(payload: LocalSyncProgressPayload): string {
  switch (payload.phase) {
    case 'scanning':
      return payload.scanned > 0
        ? `Scanning folder (${payload.scanned.toLocaleString()} files found)…`
        : 'Scanning folder…'
    case 'importing':
      return payload.total > 0
        ? `${payload.processed.toLocaleString()} / ${payload.total.toLocaleString()} files`
        : 'Importing tracks…'
    case 'resolving':
      return 'Resolving duplicate clusters…'
    case 'cancelled':
      return 'Cancelled'
    case 'completed':
      return 'Completed'
    default:
      return 'In progress'
  }
}

export function resetLocalLibrarySyncState(): void {
  if (unlistenProgress) {
    unlistenProgress()
    unlistenProgress = null
  }
  directoryPath.value = ''
  recursive.value = true
  autoResolveDuplicates.value = false
  running.value = false
  progress.value = null
  lastReport.value = null
  error.value = null
}

export function useLocalLibrarySync() {
  const globalTasks = useGlobalTasks()
  const eventBus = useEventBus()

  const activeTask = computed(() => globalTasks.tasks.value.get(LOCAL_SYNC_TASK_ID))
  const isSyncing = computed(
    () => running.value || activeTask.value?.status === 'running',
  )
  const isCancelling = computed(() => activeTask.value?.cancelling === true)

  const progressPercent = computed(() => {
    const p = progress.value
    if (p && p.total > 0) {
      return Math.min(100, Math.max(0, Math.round((p.processed / p.total) * 100)))
    }
    return Math.min(100, Math.max(0, Math.round(activeTask.value?.progress ?? 0)))
  })

  const hasDeterminateProgress = computed(() => {
    const p = progress.value
    if (p && p.total > 0) return true
    return (activeTask.value?.total ?? 0) > 0
  })

  async function startLocalSync(
    onCompleted?: (report: LocalSyncReport) => void | Promise<void>,
  ): Promise<LocalSyncReport | null> {
    const trimmedDir = directoryPath.value.trim()
    if (!trimmedDir || isSyncing.value) return null

    running.value = true
    error.value = null
    lastReport.value = null
    progress.value = {
      phase: 'scanning',
      directory: trimmedDir,
      processed: 0,
      total: 0,
      scanned: 0,
      imported: 0,
      duplicates_matched: 0,
      duplicates_skipped: 0,
    }

    globalTasks.addTask(
      {
        id: LOCAL_SYNC_TASK_ID,
        type: 'sync',
        name: 'Syncing Local Library',
        service: 'Local Library',
        description: 'Scanning folder…',
        status: 'running',
        progress: 0,
        current: 0,
        total: 0,
        phase: 'scanning',
      },
      {
        onCancel: async () => {
          await cancelLocalLibrarySync()
        },
      },
    )

    if (unlistenProgress) {
      unlistenProgress()
      unlistenProgress = null
    }

    unlistenProgress = await eventBus.on<LocalSyncProgressPayload>(
      TauriEvents.LOCAL_SYNC_PROGRESS,
      (payload) => {
        if (!payload) return
        progress.value = payload
        const pct =
          payload.total > 0
            ? Math.min(100, Math.max(0, Math.round((payload.processed / payload.total) * 100)))
            : 0
        globalTasks.updateTask(LOCAL_SYNC_TASK_ID, {
          progress: pct,
          current: payload.processed,
          total: payload.total,
          phase: payload.phase,
          importedCount: payload.imported,
          description: describeProgressPhase(payload),
        })
      },
    )

    try {
      const report = await syncLocalLibrary(trimmedDir, {
        recursive: recursive.value,
        autoResolveDuplicates: autoResolveDuplicates.value,
      })

      lastReport.value = report
      if (report.imported > 0) {
        invalidateLibraryPages('manual')
      }

      if (report.cancelled) {
        globalTasks.completeTask(LOCAL_SYNC_TASK_ID, false, 'Cancelled')
        await onCompleted?.(report)
      } else if (report.success) {
        globalTasks.completeTask(LOCAL_SYNC_TASK_ID, true, undefined, {
          imported: report.imported,
          message:
            report.imported > 0
              ? `${report.imported} tracks imported`
              : 'Local library is up to date',
        })
        await onCompleted?.(report)
      } else {
        const errMsg = report.errors[0] || 'Local library sync failed'
        error.value = errMsg
        globalTasks.completeTask(LOCAL_SYNC_TASK_ID, false, errMsg)
      }

      return report
    } catch (e: unknown) {
      const errMsg = formatActionError(e)
      error.value = errMsg
      globalTasks.completeTask(LOCAL_SYNC_TASK_ID, false, errMsg)
      return null
    } finally {
      running.value = false
      if (unlistenProgress) {
        unlistenProgress()
        unlistenProgress = null
      }
    }
  }

  async function cancelLocalSync(): Promise<boolean> {
    const cancelledViaTask = await globalTasks.cancelTask(LOCAL_SYNC_TASK_ID)
    if (cancelledViaTask) return true
    if (!isSyncing.value) return false
    try {
      return await cancelLocalLibrarySync()
    } catch (e: unknown) {
      error.value = formatActionError(e)
      return false
    }
  }

  return {
    directoryPath,
    recursive,
    autoResolveDuplicates,
    isSyncing,
    isCancelling,
    progress,
    progressPercent,
    hasDeterminateProgress,
    lastReport,
    error,
    startLocalSync,
    cancelLocalSync,
  }
}
