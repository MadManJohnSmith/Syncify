// Tras restaurar un backup o resetear, los ajustes retenidos en memoria quedan
// viejos y el siguiente cambio los escribiría encima (S-09, S-10).
import { trayApi } from '@/api/tray'
import { useDownloadSettings } from '@/composables/useDownloadSettings'
import { useMetadataSettings } from '@/composables/useMetadataSettings'
import { useSyncSettings } from '@/composables/useSyncSettings'
import { useTheme } from '@/composables/useTheme'
import { useDensity } from '@/composables/useDensity'
import { useTint } from '@/composables/useTint'
import { useToast } from '@/composables/useToast'

/** Vuelve a aplicar lo guardado de la bandeja: avisos, autoarranque, cerrar a bandeja. */
export async function reapplyTraySettings(): Promise<void> {
  const tray = await trayApi.getTraySettings()
  if (!tray) return
  await trayApi.updateTraySettings(tray)
  useToast().applyTrayPreferences({
    notify_download_complete: tray.notifyDownloadComplete,
    notify_sync_complete: tray.notifySyncComplete,
    notify_updates: tray.notifyUpdates,
    notifications_enabled: tray.notificationsEnabled,
    notify_errors: tray.notifyErrors,
  })
}

/**
 * Recarga las superficies con estado compartido. El resto de pestañas leen la
 * base de datos al montarse.
 */
export async function reloadSettingsAfterRestore(): Promise<void> {
  // Estos cargadores no lanzan: dejan el fallo en `error` o devuelven false.
  const stores = [useDownloadSettings(), useMetadataSettings(), useSyncSettings()]
  const [appearance, density, tint] = await Promise.all([
    useTheme().syncFromBackend(),
    useDensity().syncFromBackend(),
    useTint().syncFromBackend(),
    reapplyTraySettings(),
    ...stores.map(store => store.loadSettings()),
  ])
  const failure = stores.map(store => store.error.value).find(Boolean)
  if (failure) throw new Error(failure)
  if (appearance === false || density === false || tint === false) {
    throw new Error('Appearance settings could not be read')
  }
}
