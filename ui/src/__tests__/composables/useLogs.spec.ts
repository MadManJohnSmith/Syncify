/**
 * Unit tests for useLogs composable (S170)
 * Tests singleton persistence, IPC buffer integration, background event listeners, and export/copy functions.
 */

import { describe, it, expect, beforeEach, vi } from 'vitest'
import { watchEffect } from 'vue'
import { useToast } from '@/composables/useToast'
import {
  useLogs,
  resetLogs,
  flushPendingLogs,
  MAX_LOG_ENTRIES,
  mapSystemLogToLogEntry,
  persistToSessionStorage,
  redactSecretString,
  redactSensitiveData,
  SESSION_STORAGE_KEY,
  type LogEntry,
} from '@/composables/useLogs'
import { mockInvoke, resetMocks, emitMockEvent } from '../setup'

describe('useLogs Composable', () => {
  beforeEach(() => {
    resetMocks()
    resetLogs()
    mockInvoke((command) => {
      if (command === 'get_system_logs') {
        return [
          {
            id: 'backend-1',
            timestamp: '2026-08-23T15:00:00Z',
            level: 'info',
            target: 'syncify_tauri::core',
            module: 'System',
            message: 'Engine boot completed successfully',
            fields: { version: '0.1.0' }
          }
        ]
      }
      if (command === 'clear_system_logs') {
        return null
      }
      if (command === 'export_system_logs') {
        return '[15:00:00] [INFO] [System] Engine boot completed'
      }
      return null
    })
  })

  it('adds structured log entries and respects the 2000 items capacity limit (R15, aligned with the native ring buffer)', () => {
    const { logs, addLog } = useLogs()

    addLog({
      level: 'info',
      provider: 'Qobuz',
      category: 'Downloads',
      message: 'Downloading FLAC 24-bit stream',
      rawCategory: 'downloads',
    })
    flushPendingLogs()

    expect(logs.value.length).toBe(1)
    expect(logs.value[0].provider).toBe('Qobuz')
    expect(logs.value[0].message).toBe('Downloading FLAC 24-bit stream')
    expect(logs.value[0].level).toBe('info')

    // Add 2005 items
    for (let i = 0; i < 2005; i++) {
      addLog({
        level: 'info',
        provider: 'System',
        category: 'Core',
        message: `Log line ${i}`,
        rawCategory: 'system',
      })
    }
    flushPendingLogs()

    expect(logs.value.length).toBe(2000)
    expect(logs.value[0].message).toBe('Log line 2004')
  })

  it('logs a download per phase and outcome, not per byte tick', async () => {
    const { logs, initLogListeners } = useLogs()
    await initLogListeners()
    const downloadEntries = () => logs.value.filter(l => l.category === 'Downloads').length

    for (let pct = 5; pct < 100; pct += 5) {
      emitMockEvent('syncify:download_progress', { queue_id: 7, title: 'Tick', status: 'downloading', phase: 'transfer', percent: pct, progress_percent: pct })
    }
    flushPendingLogs()
    expect(downloadEntries()).toBe(1)

    emitMockEvent('syncify:download_progress', { queue_id: 7, title: 'Tick', status: 'finalizing', phase: 'tagging', percent: 100, progress_percent: 100 })
    emitMockEvent('syncify:download_progress', { queue_id: 7, title: 'Tick', status: 'complete', terminal: true, progress_percent: 100 })
    flushPendingLogs()
    expect(downloadEntries()).toBe(3)
  })

  it('R15: keeps worker progress telemetry (queue_id + progress_percent) out of the audit history', async () => {
    const { logs, initLogListeners } = useLogs()
    await initLogListeners()

    // Telemetría de progreso del worker por queue_id + progress_percent:
    // cada tick NO es una entrada de log y no debe contaminar el histórico.
    for (let pct = 0; pct <= 100; pct += 25) {
      emitMockEvent('syncify:progress', {
        queue_id: 42,
        status: 'downloading',
        progress_percent: pct,
      })
    }
    // El mismo canal para el pipeline single-track (item_id + percent): fuera.
    emitMockEvent('syncify:progress', {
      item_id: 'abc',
      status: 'downloading',
      progress_percent: 50,
    })
    // Eventos de pipeline sin porcentaje (scan/organize): siguen entrando.
    emitMockEvent('syncify:progress', {
      operation: 'scan',
      status: 'completed',
      message: 'Scan finished',
    })
    flushPendingLogs()

    expect(logs.value.some(l => l.details?.queue_id === 42)).toBe(false)
    expect(logs.value.some(l => l.details?.item_id === 'abc')).toBe(false)
    expect(logs.value.some(l => l.message.includes('Scan finished'))).toBe(true)
  })

  it('batches 2,000 burst events into one reactive flush with O(1) deduplication and O(N) total scaling', () => {
    const { logs, addLog } = useLogs()
    let reactiveRuns = 0
    const stopWatch = watchEffect(
      () => {
        void logs.value
        reactiveRuns++
      },
      { flush: 'sync' },
    )
    // Initial synchronous collection run
    expect(reactiveRuns).toBe(1)

    // Baseline O(N^2) algorithm (pre-patch findIndex + unshift per event)
    const baselineBuffer: LogEntry[] = []
    const baselineStart = performance.now()
    for (let i = 0; i < MAX_LOG_ENTRIES; i++) {
      const id = `base-${i}`
      const entry: LogEntry = {
        id,
        time: '12:00:00',
        level: 'info',
        provider: 'System',
        category: 'Benchmark',
        message: `Baseline event ${i}`,
        rawCategory: 'system',
      }
      const existingIdx = baselineBuffer.findIndex(l => l.id === id)
      if (existingIdx >= 0) {
        baselineBuffer[existingIdx] = entry
      } else {
        baselineBuffer.unshift(entry)
      }
      if (baselineBuffer.length > MAX_LOG_ENTRIES) {
        baselineBuffer.pop()
      }
    }
    const baselineMs = performance.now() - baselineStart

    // Patched batched O(1) ingestion + single flush
    const patchedStart = performance.now()
    for (let i = 0; i < MAX_LOG_ENTRIES; i++) {
      addLog({
        id: `burst-${i}`,
        time: '12:00:00',
        level: 'info',
        provider: 'System',
        category: 'Benchmark',
        message: `Patched event ${i}`,
        rawCategory: 'system',
      })
    }
    // Before flush, zero additional reactive triggers have fired
    expect(reactiveRuns).toBe(1)
    flushPendingLogs()
    const patchedMs = performance.now() - patchedStart

    expect(reactiveRuns).toBe(2)
    expect(logs.value).toHaveLength(MAX_LOG_ENTRIES)
    expect(logs.value[0].id).toBe(`burst-${MAX_LOG_ENTRIES - 1}`)
    expect(logs.value[MAX_LOG_ENTRIES - 1].id).toBe('burst-0')

    // O(1) deduplication: updating both an existing committed ID and duplicate pending IDs
    addLog({ id: 'burst-10', level: 'warn', provider: 'System', category: 'Dedup', message: 'Updated v1', rawCategory: 'system' })
    addLog({ id: 'burst-10', level: 'error', provider: 'System', category: 'Dedup', message: 'Updated v2', rawCategory: 'system' })
    addLog({ id: 'new-dup', level: 'info', provider: 'System', category: 'Dedup', message: 'First pending', rawCategory: 'system' })
    addLog({ id: 'new-dup', level: 'success', provider: 'System', category: 'Dedup', message: 'Latest pending', rawCategory: 'system' })
    flushPendingLogs()

    expect(reactiveRuns).toBe(3)
    expect(logs.value).toHaveLength(MAX_LOG_ENTRIES)
    expect(logs.value[0].id).toBe('new-dup')
    expect(logs.value[0].message).toBe('Latest pending')
    const updatedMatches = logs.value.filter(l => l.id === 'burst-10')
    expect(updatedMatches).toHaveLength(1)
    expect(updatedMatches[0].message).toBe('Updated v2')
    expect(updatedMatches[0].level).toBe('error')

    // Patched 2,000-event burst stays fast (linear O(N)) and outperforms or stays well within budget
    expect(patchedMs).toBeLessThan(Math.max(baselineMs * 2, 100))

    stopWatch()
  })

  it('R15: loads the on-disk history pages with stable ids and dated times', async () => {
    mockInvoke((command) => {
      if (command === 'read_log_history') {
        return {
          entries: [
            {
              id: 'hist-abc',
              timestamp: '2026-10-04T09:00:00Z',
              level: 'warn',
              target: 'syncify_tauri::worker',
              module: 'Worker',
              message: 'Old warning from disk',
              fields: null,
            },
          ],
          total: 1,
          offset: 0,
          limit: 500,
        }
      }
      return null
    })

    const { logs, loadLogHistory } = useLogs()
    const page = await loadLogHistory({ from: '2026-10-04', to: '2026-10-05' })
    expect(page.total).toBe(1)
    expect(page.entries[0].message).toBe('Old warning from disk')
    expect(logs.value.some(l => l.id === 'hist-abc')).toBe(true)
    // La entrada no es de hoy: la columna de tiempo lleva la fecha (MM-DD).
    expect(logs.value.find(l => l.id === 'hist-abc')?.time).toMatch(/^\d{2}-\d{2} \d{2}:\d{2}:\d{2}$/)

    // Recargar la misma página no duplica la entrada (id estable).
    await loadLogHistory({ from: '2026-10-04' })
    expect(logs.value.filter(l => l.id === 'hist-abc').length).toBe(1)
  })

  it('R15: exports the history via backend pick_save_file_path grant and export_log_range', async () => {
    const exported: Array<{ command: string; args: Record<string, unknown> | undefined }> = []
    mockInvoke((command, args) => {
      if (command === 'pick_save_file_path') {
        return { path: '/tmp/syncify-history.txt', grantToken: 'grant-token-123' }
      }
      if (command === 'export_log_range') {
        exported.push({ command, args })
        return { path: '/tmp/syncify-history.txt', exportedCount: 3 }
      }
      return null
    })

    const { exportLogHistory } = useLogs()
    const ok = await exportLogHistory({ from: '2026-10-04', to: '2026-10-05', level: 'warn', module: 'tidal' })
    expect(ok).toBe(true)
    expect(exported).toHaveLength(1)
    expect(exported[0].args?.destPath).toBe('/tmp/syncify-history.txt')
    expect(exported[0].args?.grantToken).toBe('grant-token-123')
    expect(exported[0].args?.level).toBe('warn')
    expect(exported[0].args?.module).toBe('tidal')
    expect(exported[0].args?.from).toBe('2026-10-04')
  })

  it('forwards optional module filter to read_log_history and defaults to null when omitted', async () => {
    const readArgs: Array<Record<string, unknown> | undefined> = []
    mockInvoke((command, args) => {
      if (command === 'read_log_history') {
        readArgs.push(args)
        return { entries: [], total: 0, offset: 0, limit: 500 }
      }
      return null
    })

    const { loadLogHistory } = useLogs()
    await loadLogHistory({ module: 'tidal', level: 'warn', query: 'oauth' })
    await loadLogHistory({ from: '2026-10-04' })

    expect(readArgs).toHaveLength(2)
    expect(readArgs[0]?.module).toBe('tidal')
    expect(readArgs[0]?.level).toBe('warn')
    expect(readArgs[0]?.query).toBe('oauth')
    expect(readArgs[1]?.module).toBeNull()
  })

  it('exports in-memory log entries without invoking backend disk commands', () => {
    const invoked: string[] = []
    mockInvoke((command) => {
      invoked.push(command)
      return null
    })

    const createObjectURLSpy = vi.spyOn(URL, 'createObjectURL').mockReturnValue('blob:mock-url')
    const revokeObjectURLSpy = vi.spyOn(URL, 'revokeObjectURL').mockImplementation(() => {})
    const clickSpy = vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(() => {})

    const { exportMemoryLogs } = useLogs()
    const ok = exportMemoryLogs(
      [
        {
          id: 'mem-1',
          time: '10:14:22',
          level: 'success',
          provider: 'Tidal',
          category: 'Tidal',
          message: 'Synced 248 liked tracks from Tidal API',
          rawCategory: 'system',
        },
      ],
      { level: 'success', module: 'tidal' },
    )

    expect(ok).toBe(true)
    expect(invoked).toEqual([])
    expect(createObjectURLSpy).toHaveBeenCalledTimes(1)
    expect(clickSpy).toHaveBeenCalledTimes(1)
    expect(revokeObjectURLSpy).toHaveBeenCalledWith('blob:mock-url')

    const emptyOk = exportMemoryLogs([], { level: 'success' })
    expect(emptyOk).toBe(false)

    createObjectURLSpy.mockRestore()
    revokeObjectURLSpy.mockRestore()
    clickSpy.mockRestore()
  })

  it('R15: returns false without invoking export_log_range when save dialog is cancelled', async () => {
    const invoked: string[] = []
    mockInvoke((command) => {
      invoked.push(command)
      if (command === 'pick_save_file_path') {
        return null
      }
      return null
    })

    const { exportLogHistory } = useLogs()
    const ok = await exportLogHistory({ from: '2026-10-04' })
    expect(ok).toBe(false)
    expect(invoked).toEqual(['pick_save_file_path'])
  })

  it('redacts signed URL parameters and provider cookies before sessionStorage persistence', () => {
    const signedUrlError =
      'error sending request for url (https://audio.tidal.com/stream?Signature=dummy_sig&Expires=1789000000&Key-Pair-Id=K12345&code=oauth_code_999)'
    const redactedError = redactSecretString(signedUrlError)
    expect(redactedError).not.toContain('dummy_sig')
    expect(redactedError).not.toContain('1789000000')
    expect(redactedError).not.toContain('K12345')
    expect(redactedError).not.toContain('oauth_code_999')
    expect(redactedError).toContain('Signature=[REDACTED]')
    expect(redactedError).toContain('Expires=[REDACTED]')
    expect(redactedError).toContain('Key-Pair-Id=[REDACTED]')
    expect(redactedError).toContain('code=[REDACTED]')

    const redactedCookieString = redactSecretString('arl=deezer_arl_secret sp_dc=spotify_dc_secret sp_key=spotify_key_secret')
    expect(redactedCookieString).not.toContain('deezer_arl_secret')
    expect(redactedCookieString).not.toContain('spotify_dc_secret')
    expect(redactedCookieString).not.toContain('spotify_key_secret')

    const redactedDetails = redactSensitiveData({
      arl: 'dummy_arl_secret',
      sp_dc: 'dummy_sp_dc_secret',
      sp_key: 'dummy_sp_key_secret',
      early_exit: false,
      segment_idx: 3,
      attempt: 2,
      error: signedUrlError,
    })
    expect(redactedDetails.arl).toBe('[REDACTED]')
    expect(redactedDetails.sp_dc).toBe('[REDACTED]')
    expect(redactedDetails.sp_key).toBe('[REDACTED]')
    expect(redactedDetails.early_exit).toBe(false)
    expect(redactedDetails.segment_idx).toBe(3)
    expect(redactedDetails.attempt).toBe(2)

    const mapped = mapSystemLogToLogEntry({
      id: 'backend-signed-url',
      timestamp: '2026-08-23T15:05:00Z',
      level: 'warn',
      target: 'syncify_tidal_downloader',
      module: 'Tidal',
      message: 'DASH segment retry failed',
      fields: {
        arl: 'dummy_arl_secret',
        sp_dc: 'dummy_sp_dc_secret',
        sp_key: 'dummy_sp_key_secret',
        segment_idx: 5,
        error: signedUrlError,
      },
    })

    persistToSessionStorage([mapped], true)

    const storedRaw = window.sessionStorage.getItem(SESSION_STORAGE_KEY)
    expect(storedRaw).not.toBeNull()
    for (const secret of [
      'dummy_arl_secret',
      'dummy_sp_dc_secret',
      'dummy_sp_key_secret',
      'dummy_sig',
      '1789000000',
      'K12345',
      'oauth_code_999',
    ]) {
      expect(storedRaw).not.toContain(secret)
    }

    const parsed = JSON.parse(storedRaw!)
    expect(parsed[0].details.arl).toBe('[REDACTED]')
    expect(parsed[0].details.sp_dc).toBe('[REDACTED]')
    expect(parsed[0].details.sp_key).toBe('[REDACTED]')
    expect(parsed[0].details.segment_idx).toBe(5)
    expect(parsed[0].details.error).toContain('Signature=[REDACTED]')
    expect(parsed[0].details.error).toContain('Expires=[REDACTED]')
    expect(parsed[0].details.error).toContain('Key-Pair-Id=[REDACTED]')
    expect(parsed[0].details.error).toContain('code=[REDACTED]')
  })

  it('exposes loadError when fetchLogs rejects and clears it on the next successful fetch', async () => {
    const warnSpy = vi.spyOn(console, 'warn').mockImplementation(() => {})
    let shouldFail = true
    mockInvoke((command) => {
      if (command === 'get_system_logs') {
        if (shouldFail) throw new Error('IPC ring buffer unavailable')
        return [
          {
            id: 'recovered-1',
            timestamp: '2026-08-23T15:10:00Z',
            level: 'info',
            target: 'syncify_tauri::core',
            module: 'System',
            message: 'Recovered log entry',
            fields: null,
          },
        ]
      }
      return null
    })

    const { loadError, logs, fetchLogs } = useLogs()
    expect(loadError.value).toBeNull()

    await fetchLogs({ limit: 500 })
    expect(loadError.value).toBe('IPC ring buffer unavailable')
    expect(logs.value).toHaveLength(0)

    shouldFail = false
    await fetchLogs({ limit: 500 })
    expect(loadError.value).toBeNull()
    expect(logs.value).toHaveLength(1)
    expect(logs.value[0].id).toBe('recovered-1')

    warnSpy.mockRestore()
  })

  it('reports an error toast instead of a false success toast when clear_system_logs rejects', async () => {
    const warnSpy = vi.spyOn(console, 'warn').mockImplementation(() => {})
    const { clearAllHistory, toasts, dismiss } = useToast()
    clearAllHistory()
    toasts.value.forEach((t) => dismiss(t.id))

    mockInvoke((command) => {
      if (command === 'clear_system_logs') {
        throw new Error('Ring buffer locked')
      }
      return null
    })

    const { addLog, clearLogs, logs } = useLogs()
    addLog({ level: 'info', provider: 'System', category: 'Core', message: 'Buffered entry', rawCategory: 'system' })
    flushPendingLogs()
    expect(logs.value).toHaveLength(1)

    await clearLogs()

    expect(logs.value).toHaveLength(0)
    expect(toasts.value).toHaveLength(1)
    expect(toasts.value[0].type).toBe('error')
    expect(toasts.value[0].title).not.toBe('Logs Cleared')
    expect(toasts.value[0].description).toContain('Ring buffer locked')

    warnSpy.mockRestore()
  })
})
