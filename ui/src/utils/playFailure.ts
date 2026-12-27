import { TauriError } from '@/api/tauri'
import {
  extractLegacyErrorCode,
  formatUserError,
  parseIpcErrorPayload,
} from '@/api/errorCatalog'

/**
 * C-44: un solo texto para «no se pudo reproducir», igual en Library, Dashboard,
 * Search y las demás vistas. Muestra la causa real y el siguiente paso.
 *
 * `hasLocalFile`: true si la pista tiene archivo descargado, false si consta que
 * no, y undefined si la vista no lo sabe (entonces no se afirma nada del archivo).
 */
export function playFailureToast(
  trackTitle: string,
  error: unknown,
  hasLocalFile?: boolean,
): { title: string; detail: string } {
  const rawMessage = String((error as { message?: string })?.message || error || 'Unknown error')
  const structured =
    error instanceof TauriError && error.code
      ? { code: error.code, params: error.params }
      : parseIpcErrorPayload(error) ?? parseIpcErrorPayload(rawMessage)
  const detectedCode = structured?.code ?? extractLegacyErrorCode(rawMessage)

  // La cascada de fuentes es la misma para reproducir y para descargar: si no
  // encontró fuente, descargar falla igual (C-35: se decide por el código estable).
  const noPlayableSource =
    detectedCode === 'NO_PLAYABLE_SOURCE' || detectedCode === 'NoPlayableSource'

  let message: string
  if (error instanceof TauriError || structured) {
    message = formatUserError(error)
  } else {
    message = rawMessage
  }

  let hint = ''
  if (noPlayableSource) {
    // La cascada solo mira las cuentas conectadas: con Qobuz o Tidal
    // desconectados no se puede afirmar que ningún proveedor la tenga.
    hint = ' None of your connected providers carries this recording, so downloading it would fail the same way. If a provider account is disconnected, reconnect it in Accounts.'
  } else if (hasLocalFile === false) {
    hint = ' This track is not downloaded: local playback requires the file on disk.'
  }
  return { title: `Could not play "${trackTitle}"`, detail: message + hint }
}
