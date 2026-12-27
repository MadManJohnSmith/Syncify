<template>
  <div class="space-y-8 animate-in fade-in duration-300">
<section class="space-y-4">
       <h3 class="text-lg font-semibold text-ink pb-2 border-b border-line">Application Behavior</h3>
       <BaseToggle
         title="Start on system boot"
         subtitle="Launch Syncify when you log in (registers an entry in your OS startup configuration)"
         :checked="generalSettings.settings.start_on_boot"
         @click="generalSettings.toggleStartupPreference('start_on_boot')"
       />
       <BaseToggle
         title="Start minimized to tray"
         subtitle="Keep the window hidden in the system tray when Syncify starts"
         :checked="generalSettings.settings.start_minimized"
         @click="generalSettings.toggleStartupPreference('start_minimized')"
       />
       <BaseToggle
         title="Close to tray instead of exit"
         subtitle="Keep running in the background when closing the window"
         :checked="generalSettings.settings.close_to_tray"
         @click="generalSettings.toggleStartupPreference('close_to_tray')"
       />
    </section>

    <section class="space-y-4" data-testid="notification-preferences">
      <h3 class="text-lg font-semibold text-ink pb-2 border-b border-line">Notifications</h3>
      <p class="text-sm text-ink-2">Choose which events create in-app and tray notifications; downloads continue to update the task list and logs.</p>
      <BaseToggle title="Enable notifications" :checked="trayNotifications.notificationsEnabled" @click="setNotificationPreference('notificationsEnabled')" />
      <!-- S-03: con el general apagado, las categorías no cuentan; se ven en gris. -->
      <BaseToggle title="Download completion" :disabled="!trayNotifications.notificationsEnabled" :checked="trayNotifications.notifyDownloadComplete" @click="setNotificationPreference('notifyDownloadComplete')" />
      <BaseToggle title="Sync completion" :disabled="!trayNotifications.notificationsEnabled" :checked="trayNotifications.notifySyncComplete" @click="setNotificationPreference('notifySyncComplete')" />
      <BaseToggle title="Errors" :disabled="!trayNotifications.notificationsEnabled" :checked="trayNotifications.notifyErrors" @click="setNotificationPreference('notifyErrors')" />
      <BaseToggle title="Backups and updates" subtitle="Backup export and restore results" :disabled="!trayNotifications.notificationsEnabled" :checked="trayNotifications.notifyUpdates" @click="setNotificationPreference('notifyUpdates')" />
      <p v-if="!trayNotifications.notificationsEnabled" class="text-xs text-ink-2">Sign-in and reconnect notices still show, because the app can't work without them.</p>
    </section>

    <section class="space-y-4">
       <h3 class="text-lg font-semibold text-ink pb-2 border-b border-line">Storage & Database</h3>
       <!-- #197 (SB02): la KV `db_location` se oculta — el motor gestiona la
            ubicación de la BD él mismo y la KV no tenía lector (AJ-01). -->
       <PathSelector 
         label="Download directory" 
         v-model="generalSettings.settings.download_dir" 
         placeholder="Select download directory..."
         subtitle="Primary root folder for downloaded audio and album structures"
         hasReset
         @change="handleDownloadDirChange"
         @reset="handleDownloadDirReset"
       />
       <p class="text-xs text-ink-2" data-testid="download-dir-status" role="status">
         Folder status: <strong :class="folderStatus.tone">{{ folderStatus.label }}</strong>
         <span v-if="freeSpace"> · Free space: {{ freeSpace }}</span>
       </p>
       <PathSelector 
         label="Temporary files location" 
         :modelValue="derivedStagingPath" 
         placeholder="Derived staging directory..."
         subtitle="Derived automatically as .staging inside download directory for atomic file operations" 
         disabled
       />
       
       <!-- Reset Database Button -->
       <div class="pt-4 border-t border-line">
         <div class="flex items-center justify-between gap-4">
           <div>
<h4 class="text-sm font-medium text-ink">Reset Database</h4>
            <p class="text-xs text-ink-2 mt-0.5">Delete all library data (tracks, albums, artists, playlists). Your service accounts and every settings value are kept. This cannot be undone.</p>
           </div>
           <button 
             @click="confirmResetDatabase"
             :disabled="resettingDatabase"
             :aria-busy="resettingDatabase"
             data-testid="reset-database"
             class="btn btn--danger-solid shrink-0 disabled:cursor-progress"
           >
             <span v-if="resettingDatabase" class="material-symbols-outlined text-[18px] animate-spin">progress_activity</span>
             {{ resettingDatabase ? 'Resetting…' : 'Reset Database' }}
           </button>
         </div>
       </div>
</section>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import { resetLibraryDatabase } from '@/api/library'
// R13: unified confirm/alert (previously native plugin-dialog, outside the window).
import { confirm, alert } from '@/composables/useToast'
import { useGeneralSettings } from '@/composables/useGeneralSettings'
import { useDownloadSettings } from '@/composables/useDownloadSettings'
import { useToast } from '@/composables/useToast'
import { reportActionError } from '@/composables/useActionError'
import { trayApi, type TraySettings } from '@/api/tray'
import { deriveStagingRoot, settingsApi } from '@/api/settings'
import BaseToggle from '@/components/settings/BaseToggle.vue'
import PathSelector from '@/components/settings/PathSelector.vue'

const generalSettings = useGeneralSettings()
const downloadSettings = useDownloadSettings()
const toast = useToast()
const trayNotifications = ref<TraySettings>({
  closeToTray: true, startMinimized: false, startOnBoot: false,
  notificationsEnabled: true, notifyDownloadComplete: true,
  notifySyncComplete: true, notifyErrors: true, notifyUpdates: true,
  notificationSound: false, notifyWhenVisible: false,
  showTrayIcon: true, trayIconStyle: 'color',
})

async function setNotificationPreference(
  key: 'notificationsEnabled' | 'notifyDownloadComplete' | 'notifySyncComplete' | 'notifyErrors' | 'notifyUpdates',
) {
  // S-02: se parte de lo guardado ahora, no de la copia del montaje. Esa
  // copia llevaba un «Start on boot» viejo y el guardado lo revertía.
  // Sin leer lo guardado no se escribe: una copia por defecto lo pisaría.
  try {
    const current = await trayApi.getTraySettings()
    const next = { ...current, [key]: !trayNotifications.value[key] }
    await trayApi.updateTraySettings(next)
    trayNotifications.value = next
    // S-03: las ventanas emergentes siguen lo guardado sin reiniciar.
    applyPopupPreferences(next)
  } catch (error) {
    toast.error('Could not save notification preferences', String(error))
  }
}

function applyPopupPreferences(settings: TraySettings) {
  toast.applyTrayPreferences({
    notify_download_complete: settings.notifyDownloadComplete,
    notify_sync_complete: settings.notifySyncComplete,
    notify_updates: settings.notifyUpdates,
    notifications_enabled: settings.notificationsEnabled,
    notify_errors: settings.notifyErrors,
  })
}

/** Lo que antes solo enseñaba el panel de Descargas (D-12). */
const FOLDER_STATUS: Record<string, { label: string; tone: string }> = {
  valid: { label: 'Valid', tone: 'text-ok' },
  missing: { label: 'Missing', tone: 'text-warn' },
  not_writable: { label: 'Read-only', tone: 'text-error' },
  unavailable: { label: 'Unavailable', tone: 'text-error' },
}
const folderStatus = computed(
  () => FOLDER_STATUS[downloadSettings.downloadDto.path_status] ?? { label: 'Unknown', tone: 'text-ink-2' },
)
const freeSpace = computed(() => {
  const bytes = downloadSettings.downloadDto.free_space_bytes
  if (!bytes || bytes <= 0) return null
  const gb = bytes / (1024 * 1024 * 1024)
  return gb >= 1000 ? `${(gb / 1024).toFixed(1)} TB` : `${gb.toFixed(1)} GB`
})

const derivedStagingPath = computed(() => {
  const root = generalSettings.settings.download_dir || downloadSettings.downloadDto.library_root
  return deriveStagingRoot(root)
})

async function handleDownloadDirChange(newPath: string) {
  if (newPath) {
    const val = await downloadSettings.validateDirectory(newPath)
    if (!val.valid) {
      console.warn(`[SettingsGeneral] Invalid path entered (${val.error_message})`)
      toast.warning('Invalid download directory', val.error_message || 'Directory is not accessible or invalid')
      generalSettings.settings.download_dir = downloadSettings.lastValidLibraryRoot.value || ''
      return
    }
  }
  generalSettings.settings.download_dir = newPath
  generalSettings.settings.temp_dir = deriveStagingRoot(newPath)
  downloadSettings.downloadDto.library_root = newPath
  downloadSettings.downloadDto.staging_root = deriveStagingRoot(newPath)
  await generalSettings.saveSettings()
}

async function handleDownloadDirReset() {
  try {
    const defaultPath = await settingsApi.getDefaultDownloadPath()
    if (defaultPath) {
      await handleDownloadDirChange(defaultPath)
    }
  } catch (err) {
    reportActionError({
      title: 'Could not reset download folder',
      error: err,
      context: 'Failed to reset download dir:',
      retry: () => handleDownloadDirReset(),
    })
  }
}

onMounted(async () => {
  await generalSettings.loadSettings()
  try {
    trayNotifications.value = await trayApi.getTraySettings()
  } catch (error) {
    console.warn('Could not load notification preferences:', error)
  }
  if (downloadSettings.downloadDto.library_root && !generalSettings.settings.download_dir) {
    generalSettings.settings.download_dir = downloadSettings.downloadDto.library_root
    generalSettings.settings.temp_dir = deriveStagingRoot(downloadSettings.downloadDto.library_root)
  }
})

watch(() => downloadSettings.downloadDto.library_root, (newRoot) => {
  if (newRoot && newRoot !== generalSettings.settings.download_dir) {
    generalSettings.settings.download_dir = newRoot
    generalSettings.settings.temp_dir = deriveStagingRoot(newRoot)
  }
})

const resettingDatabase = ref(false)

// Reset database with confirmation (R13: unified guard in the app)
async function confirmResetDatabase() {
  const confirmed = await confirm('Are you sure you want to reset your library? This will delete all tracks, albums, artists, and playlists. Your accounts and settings will be PRESERVED.', {
    title: 'Reset Database',
    variant: 'warning'
  })

  if (confirmed !== true) return

  // #490: con ~20k pistas el borrado tarda; el botón muestra que sigue trabajando.
  resettingDatabase.value = true
  try {
    const result = await resetLibraryDatabase()
    await alert(result, { title: 'Database Reset', variant: 'info' })
  } catch (err) {
    console.error('Failed to reset database:', err)
    await alert('Failed to reset database: ' + err, { title: 'Error', variant: 'danger' })
  } finally {
    resettingDatabase.value = false
  }
}
</script>
