/** X-31: failed tasks can run again, and a cancel or a new run is not a failure. */
import { describe, it, expect, beforeEach } from 'vitest'
import { flushPromises } from '@vue/test-utils'
import { useGlobalTasks, resetGlobalTasks } from '@/composables/useGlobalTasks'
import { emitMockEvent, mockInvoke, resetMocks } from '../setup'

const calls: Array<{ cmd: string; args: unknown }> = []

beforeEach(() => {
  resetMocks()
  resetGlobalTasks()
  calls.length = 0
  mockInvoke((cmd: string, args?: unknown) => {
    calls.push({ cmd, args })
    if (cmd === 'sync_service') return { service: 'qobuz', success: true, message: 'ok', errors: [] }
    return null
  })
})

const callsOf = (cmd: string) => calls.filter(c => c.cmd === cmd)
const statusOf = (id: string) => useGlobalTasks().tasks.value.get(id)?.status

describe('X-31 — retry', () => {
  it('syncs the same service and account again', async () => {
    const tasks = useGlobalTasks()
    tasks.initEventListeners()
    await flushPromises()
    emitMockEvent('sync-progress', { service: 'qobuz', account_id: 4, status: 'running' })
    emitMockEvent('sync-progress', { service: 'qobuz', account_id: 4, status: 'failed', error: 'timeout' })
    await flushPromises()
    expect(statusOf('sync-qobuz')).toBe('failed')

    expect(await tasks.retryTask('sync-qobuz')).toBe(true)

    expect(callsOf('sync_service')[0].args).toMatchObject({ service: 'qobuz', accountId: 4 })
    expect(statusOf('sync-qobuz')).toBe('completed')
  })

  it('requeues a failed download', async () => {
    const tasks = useGlobalTasks()
    tasks.startDownloadTask('Song', 12)
    tasks.completeTask('download-12', false, 'network')

    expect(await tasks.retryTask('download-12')).toBe(true)

    expect(callsOf('retry_queue_item')[0].args).toMatchObject({ queueId: 12 })
    expect(statusOf('download-12')).toBeUndefined()
  })

  it('does not retry a task that needs sign-in', async () => {
    const tasks = useGlobalTasks()
    tasks.startSyncTask('tidal')
    tasks.failSyncTask('tidal', 'RequiresAuth: expired', true)

    expect(await tasks.retryTask('sync-tidal')).toBe(false)
    expect(callsOf('sync_service')).toHaveLength(0)
  })

  it('a cancelled task does not stay as a failure', () => {
    const tasks = useGlobalTasks()
    tasks.addTask({ id: 'lyrics-scan', type: 'lyrics', name: 'Scan', status: 'running', progress: 0 })
    tasks.completeTask('lyrics-scan', false, 'Cancelled by the user')
    expect(statusOf('lyrics-scan')).toBeUndefined()
  })

  it('a download running again is no longer failed', async () => {
    const tasks = useGlobalTasks()
    tasks.initEventListeners()
    await flushPromises()
    emitMockEvent('syncify:download_progress', { queue_id: 3, status: 'failed', error: 'network' })
    await flushPromises()
    expect(statusOf('download-3')).toBe('failed')

    emitMockEvent('syncify:download_progress', { queue_id: 3, status: 'downloading', progress_percent: 10 })
    await flushPromises()
    expect(statusOf('download-3')).toBe('running')
  })
})
