/**
 * diagnosticReport.spec.ts — el informe de diagnóstico (antes en la cabecera
 * del Dashboard, ahora en Logs). #568: la ruta sale del diálogo de guardar y
 * el fichero lo escribe `write_text_file`, nunca el cwd del proceso.
 */
import { describe, it, expect, beforeEach } from 'vitest'
import { exportDiagnosticReport } from '@/utils/diagnosticReport'
import { mockInvoke, resetMocks } from '../setup'

function stub(
  writes: Array<{ path: string; contents: string; grantToken?: string | null }>,
  dialogResult: { path: string; grantToken: string } | null,
) {
  mockInvoke((command, args) => {
    if (command === 'get_dashboard_snapshot') return { stats: { total_tracks: 3 }, metadata: { total_tracks: 3 }, snapshots: [] }
    if (command === 'get_queue_stats') return { total: 0, queued: 0, downloading: 0, completed: 0, failed: 0, paused: 0 }
    if (command === 'get_accounts') return [{ id: 1, service_id: 1, service_name: 'qobuz', display_name: 'Main', email: 'secret@example.com', is_active: true, last_synced: null, created_at: null }]
    if (command === 'pick_save_file_path') return dialogResult
    if (command === 'write_text_file') {
      const a = args as { path: string; contents: string; grantToken?: string | null }
      writes.push({ path: a.path, contents: a.contents, grantToken: a.grantToken })
      return a.contents.length
    }
    return null
  })
}

describe('exportDiagnosticReport', () => {
  beforeEach(() => {
    resetMocks()
  })

  it('saves through the dialog-resolved path and leaves the account email out', async () => {
    const writes: Array<{ path: string; contents: string; grantToken?: string | null }> = []
    stub(writes, {
      path: '/home/user/Documents/syncify-diagnostic-report.json',
      grantToken: 'grant-diag-1',
    })

    const result = await exportDiagnosticReport()

    expect(result.status).toBe('saved')
    expect(writes).toHaveLength(1)
    expect(writes[0].path).toBe('/home/user/Documents/syncify-diagnostic-report.json')
    expect(writes[0].grantToken).toBe('grant-diag-1')
    const report = JSON.parse(writes[0].contents)
    expect(typeof report.exportedAt).toBe('string')
    expect(report.libraryStats.total_tracks).toBe(3)
    expect(report.accounts[0].label).toBe('Main')
    expect(writes[0].contents).not.toContain('secret@example.com')
  })

  it('writes nothing when the user cancels the save dialog', async () => {
    const writes: Array<{ path: string; contents: string; grantToken?: string | null }> = []
    stub(writes, null)

    const result = await exportDiagnosticReport()

    expect(result.status).toBe('cancelled')
    expect(writes).toHaveLength(0)
  })
})
