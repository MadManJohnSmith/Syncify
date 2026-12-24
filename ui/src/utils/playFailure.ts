/**
 * C-44: un solo texto para «no se pudo reproducir», igual en Library, Dashboard,
 * Search y las demás vistas. Muestra la causa real y el siguiente paso.
 */
export function playFailureToast(
  trackTitle: string,
  error: unknown,
  hasLocalFile = false,
): { title: string; detail: string } {
  const message = String((error as { message?: string })?.message || error || 'Unknown error')
  // La cascada de fuentes es la misma para reproducir y para descargar: si no
  // encontró fuente, descargar falla igual (C-35: se decide por el código estable).
  const noPlayableSource =
    message.includes('NoPlayableSource') || message.includes('No se pudo resolver ninguna fuente reproducible')
  const hint = hasLocalFile
    ? ''
    : noPlayableSource
      ? ' No provider carries this recording, so downloading it would fail the same way.'
      : ' This track is not downloaded: local playback requires the file on disk.'
  return { title: `Could not play "${trackTitle}"`, detail: message + hint }
}
