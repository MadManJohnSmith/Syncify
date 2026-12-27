/**
 * Informe de diagnóstico (antes «Export Report» en la cabecera del
 * Dashboard; el usuario lo movió a Logs en las pruebas de v0.6.6). Junta las
 * cifras del snapshot, la cola, el estado de los servicios, las cuentas y la
 * escucha local en un JSON que el usuario guarda donde elija.
 *
 * #568: la ruta la elige el usuario en el diálogo nativo y la escribe el
 * backend; nunca `<a download>`, que WebKitGTK guardaba sin preguntar en el
 * cwd del proceso.
 */
import { formatActionError } from '@/composables/useActionError'
import { getVersion } from '@tauri-apps/api/app'
import { downloadDir } from '@tauri-apps/api/path'
import { dashboardApi } from '@/api/dashboard'
import { queueApi } from '@/api/queue'
import { accountsApi } from '@/api/accounts'
import { getStorageStats } from '@/api/storage'
import { toolsApi } from '@/api/tools'

function settledValue<T>(result: PromiseSettledResult<T>): T | { error: string } {
  if (result.status === 'fulfilled') return result.value
  const reason = result.reason
  return { error: formatActionError(reason) }
}

/** Arma el informe; cada fuente que falle queda como `{ error }` sin tumbar el resto. */
export async function buildDiagnosticReport(): Promise<Record<string, unknown>> {
  const [version, snapshot, queue, services, accounts, storage, listening, duplicates] = await Promise.allSettled([
    getVersion(),
    dashboardApi.getDashboardSnapshot(30),
    queueApi.getQueueStats(),
    accountsApi.getServiceStatuses(),
    accountsApi.getAccounts(),
    getStorageStats(),
    dashboardApi.getListeningOverview(10),
    dashboardApi.getDuplicateStats(),
  ])
  const snap = settledValue(snapshot)
  const accountRows = settledValue(accounts)
  return {
    exportedAt: new Date().toISOString(),
    syncifyVersion: version.status === 'fulfilled' ? version.value : 'unknown',
    libraryStats: 'error' in (snap as object) ? snap : (snap as { stats: unknown }).stats,
    metadataStats: 'error' in (snap as object) ? null : (snap as { metadata: unknown }).metadata,
    duplicateGroups: settledValue(duplicates),
    queueStatus: settledValue(queue),
    serviceStatuses: settledValue(services),
    accounts: Array.isArray(accountRows)
      ? accountRows.map((a) => ({
          id: a.id,
          service: a.service_name,
          label: a.display_name,
          active: a.is_active,
          state: a.state ?? null,
          lastSynced: a.last_synced,
          credentialsInvalid: a.credentials_invalid ?? false,
          streamingEntitled: a.streaming_entitled ?? null,
        }))
      : accountRows,
    storage: settledValue(storage),
    localListening: settledValue(listening),
  }
}

export type DiagnosticExportResult =
  | { status: 'saved'; path: string; bytes: number }
  | { status: 'cancelled' }

/** Pregunta dónde guardar (anclado en Downloads) y escribe el informe. */
export async function exportDiagnosticReport(): Promise<DiagnosticExportResult> {
  const report = await buildDiagnosticReport()
  const fileName = `syncify-diagnostic-report-${new Date().toISOString().slice(0, 10)}.json`
  let defaultPath = fileName
  try {
    const dir = await downloadDir()
    if (dir) defaultPath = `${dir.replace(/\/+$/, '')}/${fileName}`
  } catch {
    // Sin plugin de rutas se queda el nombre suelto; el diálogo manda igual.
  }
  const target = await toolsApi.pickSaveFilePath({
    title: 'Export diagnostic report',
    defaultPath,
    filters: [{ name: 'JSON', extensions: ['json'] }],
  })
  if (!target) return { status: 'cancelled' }
  const bytes = await toolsApi.writeTextFile(target.path, JSON.stringify(report, null, 2), target.grantToken)
  return { status: 'saved', path: target.path, bytes }
}
