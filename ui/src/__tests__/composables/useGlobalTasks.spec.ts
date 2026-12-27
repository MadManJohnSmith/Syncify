import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest'
import { watch } from 'vue'
import {
    useGlobalTasks,
    resetGlobalTasks,
    MAX_FAILED_DOWNLOAD_TASKS,
    formatServiceName,
    parseServiceAndPhase,
    generateTaskId
} from '@/composables/useGlobalTasks'
import { useEventBus, TauriEvents } from '@/composables/useEventBus'

describe('S128A: Global Tasks & Sync Progress Suite', () => {
    let eventBus: ReturnType<typeof useEventBus>

    beforeEach(() => {
        resetGlobalTasks()
        eventBus = useEventBus()
        eventBus.offAll()
    })

    afterEach(() => {
        resetGlobalTasks()
        eventBus.offAll()
    })

    it('2. Evento por fase actualiza barra global (overallProgress)', async () => {
        const { activeTasks, overallProgress, initEventListeners } = useGlobalTasks()
        initEventListeners()

        // Phase 1: Favorites started
        await eventBus.emit(TauriEvents.IMPORT_PROGRESS, {
            service: 'tidal',
            status: 'started',
            current: 0,
            total: 100,
            message: 'Fetching favorites...',
        })
        expect(overallProgress.value).toBe(0)

        // Phase 1: Progress halfway
        await eventBus.emit(TauriEvents.IMPORT_PROGRESS, {
            service: 'tidal',
            status: 'progress',
            current: 50,
            total: 100,
            message: 'Fetching favorites (50/100)',
            imported: 45,
            favorites: 45,
        })

        expect(overallProgress.value).toBe(50)
        expect(activeTasks.value[0].importedCount).toBe(45)
        expect(activeTasks.value[0].favoriteCount).toBe(45)

        // Phase 2: Albums
        await eventBus.emit(TauriEvents.IMPORT_PROGRESS, {
            service: 'tidal_albums',
            status: 'progress',
            current: 10,
            total: 20,
            message: 'Importing albums (10/20)',
            imported: 55,
        })

        expect(overallProgress.value).toBe(50)
        expect(activeTasks.value[0].id).toBe('sync-tidal')
        expect(activeTasks.value[0].phase).toBe('Albums')
        expect(activeTasks.value[0].importedCount).toBe(55)

        // Phase 3: Playlists 80%
        await eventBus.emit(TauriEvents.IMPORT_PROGRESS, {
            service: 'tidal_playlists',
            status: 'progress',
            current: 8,
            total: 10,
            message: 'Importing playlists (8/10)',
        })

        expect(overallProgress.value).toBe(80)
        expect(activeTasks.value[0].phase).toBe('Playlists')
    })

    it('5b. requires_auth=false no se sobreescribe por "401" en el texto del error', async () => {
        const { tasks, initEventListeners } = useGlobalTasks()
        initEventListeners()

        await eventBus.emit(TauriEvents.IMPORT_PROGRESS, {
            service: 'tidal',
            status: 'started',
            current: 0,
            total: 10,
        })
        await eventBus.emit(TauriEvents.IMPORT_PROGRESS, {
            service: 'tidal',
            status: 'failed',
            requires_auth: false,
            error: 'Tidal favorites error: item 4012345 could not be imported',
        })

        const task = tasks.value.get('sync-tidal')
        expect(task).toBeDefined()
        expect(task!.status).toBe('failed')
        expect(task!.requiresAuth).toBe(false)
    })

    it('6. Múltiples servicios simultáneos no pisan su progreso', async () => {
        const { activeTasks, overallProgress, initEventListeners } = useGlobalTasks()
        initEventListeners()

        // Tidal at 20%
        await eventBus.emit(TauriEvents.IMPORT_PROGRESS, {
            service: 'tidal',
            status: 'progress',
            current: 20,
            total: 100,
            phase: 'Favorites',
            imported: 20,
        })

        // Qobuz at 60%
        await eventBus.emit(TauriEvents.IMPORT_PROGRESS, {
            service: 'qobuz',
            status: 'progress',
            current: 30,
            total: 50,
            phase: 'Albums',
            imported: 30,
        })

        expect(activeTasks.value.length).toBe(2)

        const tidalTask = activeTasks.value.find(t => t.id === 'sync-tidal')
        const qobuzTask = activeTasks.value.find(t => t.id === 'sync-qobuz')

        expect(tidalTask).toBeDefined()
        expect(tidalTask!.progress).toBe(20)
        expect(tidalTask!.service).toBe('Tidal')
        expect(tidalTask!.phase).toBe('Favorites')

        expect(qobuzTask).toBeDefined()
        expect(qobuzTask!.progress).toBe(60)
        expect(qobuzTask!.service).toBe('Qobuz')
        expect(qobuzTask!.phase).toBe('Albums')

        // overallProgress = average(20, 60) = 40
        expect(overallProgress.value).toBe(40)

        // Update Tidal subphase without touching Qobuz
        await eventBus.emit(TauriEvents.IMPORT_PROGRESS, {
            service: 'tidal_playlists',
            status: 'progress',
            current: 80,
            total: 100,
        })

        expect(activeTasks.value.find(t => t.id === 'sync-tidal')!.progress).toBe(80)
        expect(activeTasks.value.find(t => t.id === 'sync-qobuz')!.progress).toBe(60)
        expect(overallProgress.value).toBe(70) // (80 + 60)/2 = 70
    })

    it('7. Recarga de vista no deja listeners duplicados', async () => {
        const { activeTasks, initEventListeners } = useGlobalTasks()

        // Initialize multiple times (simulating re-renders/mounts)
        initEventListeners()
        initEventListeners()
        initEventListeners()

        let emittedCalls = 0
        const handler = () => { emittedCalls++ }
        await eventBus.on(TauriEvents.IMPORT_PROGRESS, handler)

        await eventBus.emit(TauriEvents.IMPORT_PROGRESS, {
            service: 'deezer',
            status: 'progress',
            current: 10,
            total: 20,
        })

        expect(emittedCalls).toBe(1)
        expect(activeTasks.value.length).toBe(1)
        expect(activeTasks.value[0].id).toBe('sync-deezer')
        expect(activeTasks.value[0].progress).toBe(50)
    })

    it('8. S131A: Terminal failure events (failed, stale_source, error, rejected_quality) immediately close Active Tasks', async () => {
        const { tasks, activeTasks, hasActiveTasks, initEventListeners } = useGlobalTasks()
        initEventListeners()

        // 1. Download task with stale_source
        await eventBus.emit(TauriEvents.DOWNLOAD_PROGRESS, {
            queue_id: 101,
            title: 'Stale Track',
            status: 'started',
            progress_percent: 0,
        })
        expect(hasActiveTasks.value).toBe(true)
        expect(activeTasks.value.some(t => t.id === 'download-101')).toBe(true)

        // Terminal event: stale_source
        await eventBus.emit(TauriEvents.DOWNLOAD_PROGRESS, {
            queue_id: 101,
            title: 'Stale Track',
            status: 'stale_source',
            error: 'Source URL returned 404',
        })
        expect(activeTasks.value.some(t => t.id === 'download-101')).toBe(false)
        expect(tasks.value.get('download-101')?.status).toBe('failed')

        // 2. Download task with rejected_quality
        await eventBus.emit(TauriEvents.DOWNLOAD_PROGRESS, {
            queue_id: 102,
            title: 'Quality Reject Track',
            status: 'started',
            progress_percent: 10,
        })
        expect(activeTasks.value.some(t => t.id === 'download-102')).toBe(true)

        // Terminal event: rejected_quality
        await eventBus.emit(TauriEvents.DOWNLOAD_PROGRESS, {
            queue_id: 102,
            title: 'Quality Reject Track',
            status: 'rejected_quality',
            error: 'Track only available in lossy 128kbps',
        })
        expect(activeTasks.value.some(t => t.id === 'download-102')).toBe(false)
        expect(tasks.value.get('download-102')?.status).toBe('failed')

        // 3. Sync task with error
        await eventBus.emit(TauriEvents.SYNC_PROGRESS, {
            service: 'tidal',
            status: 'started',
            current: 0,
            total: 100,
        })
        expect(activeTasks.value.some(t => t.id === 'sync-tidal')).toBe(true)

        // Terminal event: error
        await eventBus.emit(TauriEvents.SYNC_PROGRESS, {
            service: 'tidal',
            status: 'error',
            error: 'Rate limit exceeded',
        })
        expect(activeTasks.value.some(t => t.id === 'sync-tidal')).toBe(false)
        expect(tasks.value.get('sync-tidal')?.status).toBe('failed')
    })

    it('el enriquecimiento por pista mantiene una sola tarea hasta que la cola se vacia', async () => {
        const { activeTasks, tasks, initEventListeners } = useGlobalTasks()
        initEventListeners()

        // Par por pista: running + completed, ambos con track_id
        await eventBus.emit(TauriEvents.ENRICHMENT_STATUS, {
            type: 'musicbrainz',
            status: 'running',
            message: "Enriching 'A' by 'B'",
            track_id: 1,
            enriched: 0,
            processed: 1,
        })
        await eventBus.emit(TauriEvents.ENRICHMENT_STATUS, {
            type: 'musicbrainz',
            status: 'completed',
            message: 'Metadata enrichment completed successfully',
            track_id: 1,
            enriched: 1,
            processed: 1,
        })
        // La tarea sigue viva: una completacion por pista no termina la corrida
        expect(tasks.value.get('metadata-musicbrainz')?.status).toBe('running')
        // BP-05: el worker automatico marca sus tareas como 'auto' para que
        // la barra superior no las pinte.
        expect(tasks.value.get('metadata-musicbrainz')?.origin).toBe('auto')
        expect(activeTasks.value.length).toBe(1)

        // Una segunda pista reutiliza la misma tarea unica
        await eventBus.emit(TauriEvents.ENRICHMENT_STATUS, {
            type: 'musicbrainz',
            status: 'running',
            message: "Enriching 'C' by 'D'",
            track_id: 2,
            enriched: 0,
            processed: 1,
        })
        expect(tasks.value.get('metadata-musicbrainz')?.status).toBe('running')
        expect(activeTasks.value.length).toBe(1)

        // El worker avisa una vez cuando la cola pendiente se vacia
        await eventBus.emit(TauriEvents.ENRICHMENT_STATUS, {
            type: 'musicbrainz',
            status: 'waiting',
            message: 'Enrichment queue empty',
        })
        expect(tasks.value.has('metadata-musicbrainz')).toBe(false)
        expect(activeTasks.value.length).toBe(0)

        // Un completed a nivel de lote (sin track_id) si cierra su tarea
        await eventBus.emit(TauriEvents.ENRICHMENT_STATUS, {
            type: 'spotify',
            status: 'running',
            message: 'Batch enriching',
            pending: 10,
        })
        await eventBus.emit(TauriEvents.ENRICHMENT_STATUS, {
            type: 'spotify',
            status: 'completed',
            message: 'Batch done',
            enriched: 10,
            processed: 10,
        })
        expect(tasks.value.get('metadata-spotify')?.status).toBe('completed')
        expect(activeTasks.value.length).toBe(0)
    })

    it('coalesces a burst of non-terminal DOWNLOAD_PROGRESS updates into one tasks.value update per frame while flushing terminal transitions immediately', async () => {
        const rafCallbacks: FrameRequestCallback[] = []
        const rafSpy = vi.spyOn(globalThis, 'requestAnimationFrame').mockImplementation((cb: FrameRequestCallback) => {
            rafCallbacks.push(cb)
            return rafCallbacks.length
        })
        const cafSpy = vi.spyOn(globalThis, 'cancelAnimationFrame').mockImplementation(() => {})

        try {
            const { tasks, activeTasks, initEventListeners } = useGlobalTasks()
            initEventListeners()

            // Initial creation applies immediately
            await eventBus.emit(TauriEvents.DOWNLOAD_PROGRESS, {
                queue_id: 1,
                title: 'Track 1',
                status: 'started',
                progress_percent: 0,
            })
            await eventBus.emit(TauriEvents.DOWNLOAD_PROGRESS, {
                queue_id: 2,
                title: 'Track 2',
                status: 'started',
                progress_percent: 0,
            })
            expect(activeTasks.value).toHaveLength(2)

            let mapReplacements = 0
            const stopWatch = watch(() => tasks.value, () => {
                mapReplacements += 1
            }, { flush: 'sync' })

            // Emit a burst of non-terminal progress ticks within one animation frame
            await eventBus.emit(TauriEvents.DOWNLOAD_PROGRESS, {
                queue_id: 1,
                title: 'Track 1',
                status: 'downloading',
                progress_percent: 20,
            })
            await eventBus.emit(TauriEvents.DOWNLOAD_PROGRESS, {
                queue_id: 2,
                title: 'Track 2',
                status: 'downloading',
                progress_percent: 35,
            })
            await eventBus.emit(TauriEvents.DOWNLOAD_PROGRESS, {
                queue_id: 1,
                title: 'Track 1',
                status: 'downloading',
                progress_percent: 60,
            })
            await eventBus.emit(TauriEvents.DOWNLOAD_PROGRESS, {
                queue_id: 2,
                title: 'Track 2',
                status: 'downloading',
                progress_percent: 75,
            })

            // No map replacement yet before frame flush; only one RAF scheduled
            expect(mapReplacements).toBe(0)
            expect(rafCallbacks).toHaveLength(1)

            // Flush animation frame: single map replacement with latest progress for both tracks
            const cb = rafCallbacks.shift()!
            cb(16)
            expect(mapReplacements).toBe(1)
            expect(tasks.value.get('download-1')?.progress).toBe(60)
            expect(tasks.value.get('download-2')?.progress).toBe(75)

            // Queue another non-terminal tick then immediately send a terminal completion
            await eventBus.emit(TauriEvents.DOWNLOAD_PROGRESS, {
                queue_id: 1,
                title: 'Track 1',
                status: 'downloading',
                progress_percent: 90,
            })
            await eventBus.emit(TauriEvents.DOWNLOAD_PROGRESS, {
                queue_id: 1,
                title: 'Track 1',
                status: 'completed',
                progress_percent: 100,
            })

            // Terminal transition flushed immediately without waiting for RAF
            expect(tasks.value.get('download-1')?.status).toBe('completed')
            expect(tasks.value.get('download-1')?.progress).toBe(100)
            expect(activeTasks.value.some(t => t.id === 'download-1')).toBe(false)

            // Flushing any remaining RAF must not revert completed task back to 90%
            while (rafCallbacks.length > 0) {
                rafCallbacks.shift()!(32)
            }
            expect(tasks.value.get('download-1')?.status).toBe('completed')
            expect(tasks.value.get('download-1')?.progress).toBe(100)

            stopWatch()
        } finally {
            rafSpy.mockRestore()
            cafSpy.mockRestore()
        }
    })

    it('bounds failed download retention to MAX_FAILED_DOWNLOAD_TASKS while preserving requires_auth, sync errors, and clearFailed()', async () => {
        const { tasks, clearFailed, startSyncTask, failSyncTask, initEventListeners } = useGlobalTasks()
        initEventListeners()

        // Create a sync failure and an auth-required download failure that must be preserved
        startSyncTask('qobuz')
        failSyncTask('qobuz', 'Qobuz timeout', false)

        await eventBus.emit(TauriEvents.DOWNLOAD_PROGRESS, {
            queue_id: 9999,
            title: 'Auth Track',
            status: 'started',
            progress_percent: 0,
        })
        await eventBus.emit(TauriEvents.DOWNLOAD_PROGRESS, {
            queue_id: 9999,
            title: 'Auth Track',
            status: 'failed',
            error: 'RequiresAuth: session expired',
        })

        // Trigger more failed downloads than MAX_FAILED_DOWNLOAD_TASKS
        const totalFailures = MAX_FAILED_DOWNLOAD_TASKS + 25
        for (let i = 1; i <= totalFailures; i += 1) {
            await eventBus.emit(TauriEvents.DOWNLOAD_PROGRESS, {
                queue_id: i,
                title: `Fail Track ${i}`,
                status: 'started',
                progress_percent: 0,
            })
            await eventBus.emit(TauriEvents.DOWNLOAD_PROGRESS, {
                queue_id: i,
                title: `Fail Track ${i}`,
                status: 'failed',
                error: 'Source unavailable',
            })
        }

        const failedDownloads = Array.from(tasks.value.values()).filter(
            t => t.type === 'download' && t.status === 'failed'
        )
        expect(failedDownloads).toHaveLength(MAX_FAILED_DOWNLOAD_TASKS)
        // Oldest failures evicted; newest failure retained
        expect(tasks.value.has('download-1')).toBe(false)
        expect(tasks.value.has(`download-${totalFailures}`)).toBe(true)
        // requires_auth download and sync failure preserved
        expect(tasks.value.get('download-9999')?.status).toBe('requires_auth')
        expect(tasks.value.get('sync-qobuz')?.status).toBe('failed')

        // Manual clearFailed() still clears all failed and requires_auth tasks
        clearFailed()
        expect(tasks.value.size).toBe(0)
    })
})
