/**
 * `useTrackedDownloadJobs` — P17 (#148): estado vivo de los jobs creados desde
 * una vista concreta.
 *
 * El catálogo y Favoritos crean jobs D07 y necesitan mostrar su estado sin
 * duplicar la escucha. La fuente de verdad sigue siendo el backend: este
 * composable solo se suscribe a `syncify:download_job_progress` para los ids
 * que la propia vista creó, y completa el mensaje de error del job terminal
 * con una lectura puntual del job (el evento no lleva `error`).
 */
import { onUnmounted, ref } from 'vue'
import {
    getDownloadJob,
    onDownloadJobProgress,
    type DownloadJobProgress,
    type DownloadJobStatus,
} from '@/api/downloadJobs'
import type { UnlistenFn } from '@tauri-apps/api/event'

export interface TrackedDownloadJob {
    id: number
    label: string
    status: DownloadJobStatus
    percent: number
    completed: number
    failed: number
    skipped: number
    terminal: boolean
    error: string | null
}

export function useTrackedDownloadJobs() {
    const jobs = ref<TrackedDownloadJob[]>([])
    let unlisten: UnlistenFn | null = null
    let starting: Promise<void> | null = null

    function track(jobId: number, label: string): void {
        if (jobs.value.some(job => job.id === jobId)) return
        jobs.value = [
            ...jobs.value,
            {
                id: jobId,
                label,
                status: 'running',
                percent: 0,
                completed: 0,
                failed: 0,
                skipped: 0,
                terminal: false,
                error: null,
            },
        ]
    }

    async function handleProgress(payload: DownloadJobProgress): Promise<void> {
        const index = jobs.value.findIndex(job => job.id === payload.job_id)
        if (index === -1) return

        const current = jobs.value[index]
        const next: TrackedDownloadJob = {
            ...current,
            status: payload.status,
            percent: Math.round(payload.percent),
            completed: payload.completed,
            failed: payload.failed,
            skipped: payload.skipped,
            terminal: payload.terminal,
        }
        jobs.value = jobs.value.map((job, position) => (position === index ? next : job))

        if (!payload.terminal) return
        // El evento no transporta el error: se lee una vez al terminar para
        // que un fallo de derecho/red no quede como «terminado y ya».
        try {
            const job = await getDownloadJob(payload.job_id)
            if (!job) return
            jobs.value = jobs.value.map(item =>
                item.id === payload.job_id
                    ? {
                          ...item,
                          status: job.status,
                          completed: job.completedCount,
                          failed: job.failedCount,
                          skipped: job.skippedCount,
                          error: job.error ?? null,
                      }
                    : item,
            )
        } catch {
            // El estado del evento ya es honesto; el detalle es un extra.
        }
    }

    /** Registra la escucha una sola vez, antes de crear el job para no perder el evento inicial. */
    async function ensureListening(): Promise<void> {
        if (unlisten) return
        if (!starting) {
            starting = onDownloadJobProgress((payload) => {
                void handleProgress(payload)
            }).then((stop) => {
                unlisten = stop
            })
        }
        await starting
    }

    onUnmounted(() => {
        unlisten?.()
        unlisten = null
        starting = null
    })

    return { jobs, track, ensureListening }
}
