<template>
  <div class="h-full flex flex-col bg-background-light dark:bg-background-dark overflow-hidden">
    <div class="px-8 pt-6 pb-4 shrink-0">
      <PageHeader
        :icon="ICONS.nav.settings"
        eyebrow="Workspace"
        title="Settings"
        subtitle="Preferences save automatically across all services and local storage"
      >
        <template #badges>
          <AppBadge tone="accent">{{ settingsCategories.length }} Categories</AppBadge>
        </template>
        <template #actions>
          <!-- #782: todo se guarda solo; este es el único indicador. -->
          <div class="min-h-4" role="status" aria-live="polite" data-testid="settings-save-status">
            <span v-if="saveStatus === 'saving'" class="text-xs text-ink-2">Saving…</span>
            <span v-else-if="saveStatus === 'saved'" class="text-xs text-ink-2">Changes saved</span>
            <span v-else-if="saveStatus === 'error'" class="select-text text-xs text-error">Could not save: {{ saveError }}</span>
          </div>
          <button
            type="button"
            class="btn btn--compact btn--secondary"
            :disabled="isLoading"
            @click="handleResetToDefaults"
          >
            <AppIcon :name="ICONS.sync.retry" size="sm" />
            Reset to Defaults
          </button>
        </template>
      </PageHeader>
    </div>

  <div class="flex-1 min-h-0 flex">
    <!-- Settings Sidebar: una categoría a la vez (decisión vigente). -->
    <aside class="settings-nav w-64 flex-shrink-0 border-r border-line overflow-y-auto px-3 py-2 custom-scrollbar">
      <nav class="space-y-1" aria-label="Settings categories">
      <button
        v-for="item in settingsCategories"
        :key="item.id"
        type="button"
        :aria-current="activeCategory === item.id ? 'page' : undefined"
        @click="activeCategory = item.id"
        :class="[
          'w-full flex items-center gap-3 px-3 h-9 text-sm font-medium rounded-[8px] transition-colors cursor-pointer',
          activeCategory === item.id
            ? 'bg-accent-soft text-accent'
            : 'text-ink-2 hover:bg-surface-2 hover:text-ink'
        ]"
      >
        <AppIcon :name="item.icon" size="md" :active="activeCategory === item.id" />
        {{ item.name }}
      </button>
      </nav>
    </aside>

    <!-- Settings Content Panel -->
    <main class="flex-1 overflow-y-auto custom-scrollbar p-8">
      <div class="max-w-4xl mx-auto space-y-8">
        
        <!-- Headers for Active Category -->
        <div>
          <h2 class="text-2xl font-bold text-gray-900 dark:text-white">{{ activeCategoryName }}</h2>
          <p class="text-text-secondary mt-1">{{ activeCategoryDescription }}</p>
        </div>

        <!-- Global Loader -->
        <div v-if="isLoading" class="flex flex-col items-center justify-center py-20 animate-in fade-in duration-500">
          <div class="relative w-16 h-16">
            <div class="absolute inset-0 rounded-full border-4 border-primary/20"></div>
            <div class="absolute inset-0 rounded-full border-4 border-primary border-t-transparent animate-spin"></div>
          </div>
          <p class="mt-4 text-gray-600 dark:text-gray-400 font-medium">Loading settings...</p>
        </div>

        <!-- Settings Content (v-else) -->
        <template v-else>
          <SettingsGeneral v-if="activeCategory === 'general'" />
          <SettingsAppearance v-if="activeCategory === 'appearance'" />
          <SettingsComposition v-if="activeCategory === 'appearance'" />
          <SettingsServices v-if="activeCategory === 'services'" />
          <SettingsQuality v-if="activeCategory === 'quality'" />
          <SettingsMetadata v-if="activeCategory === 'metadata'" />
          <SettingsLyrics v-if="activeCategory === 'lyrics'" />
          <!-- LY04b (#419): credenciales por Fuente de letras, sección aparte
               para no tocar la composición de #434. -->
          <SettingsLyricsCredentials v-if="activeCategory === 'lyrics'" />
          <SettingsProcessing v-if="activeCategory === 'processing'" />
          <SettingsDownloads v-if="activeCategory === 'folders'" />
          <SettingsSync v-if="activeCategory === 'sync'" />
          <SettingsBackup v-if="activeCategory === 'backup'" />
          <SettingsAdvanced v-if="activeCategory === 'advanced'" />
        </template>
        </div>
      </main>
  </div>
  </div>
</template>

<script setup lang="ts">
// FE-PERF-01: nombre explícito — el `include` de <KeepAlive> (App.vue /
// keepAliveViews.ts) filtra por `name`, y debe coincidir exactamente.
defineOptions({ name: 'SettingsView' })
import PageHeader from '@/components/ui/PageHeader.vue'
import AppBadge from '@/components/ui/AppBadge.vue'
import AppIcon from '@/components/ui/AppIcon.vue'
import { ICONS } from '@/design/icons'
import { ref, computed, onMounted, watch } from 'vue'
import { useRoute } from 'vue-router'
import { settingsApi } from '@/api/settings'
import { resetSaveStatus, useSaveStatus } from '@/api/saveStatus'
// R13: unified confirm (previously the native plugin-dialog, outside the window).
import { confirm } from '@/composables/useToast'
import { useToast } from '@/composables/useToast'
import { useDownloadSettings } from '@/composables/useDownloadSettings'
import { useLyricsSettings } from '@/composables/useLyricsSettings'
import { useAdvancedSettings } from '@/composables/useAdvancedSettings'
import { useGeneralSettings } from '@/composables/useGeneralSettings'
import { useMetadataSettings } from '@/composables/useMetadataSettings'
import { useSyncSettings } from '@/composables/useSyncSettings'
import SettingsMetadata from './settings/SettingsMetadata.vue'
import SettingsSync from './settings/SettingsSync.vue'
import SettingsDownloads from './settings/SettingsDownloads.vue'
import SettingsQuality from './settings/SettingsQuality.vue'
import SettingsGeneral from './settings/SettingsGeneral.vue'
import SettingsAppearance from './settings/SettingsAppearance.vue'
import SettingsComposition from './settings/SettingsComposition.vue'
import SettingsServices from './settings/SettingsServices.vue'
import SettingsLyrics from './settings/SettingsLyrics.vue'
import SettingsLyricsCredentials from './settings/SettingsLyricsCredentials.vue'
import SettingsProcessing from './settings/SettingsProcessing.vue'
import SettingsBackup from './settings/SettingsBackup.vue'
import SettingsAdvanced from './settings/SettingsAdvanced.vue'

const route = useRoute()
const toast = useToast()
const downloadSettings = useDownloadSettings()
const lyricsSettings = useLyricsSettings()
const advancedSettings = useAdvancedSettings()
const metadataSettings = useMetadataSettings()
const generalSettings = useGeneralSettings()
const syncSettings = useSyncSettings()

const isLoading = ref(true)
const { status: saveStatus, error: saveError } = useSaveStatus()

// Backend state
const healthStatus = ref<{ database_ok: boolean; python_ok: boolean; ffmpeg_available: boolean; chromaprint_available: boolean; services_configured: string[]; errors: string[] } | null>(null)

async function handleResetToDefaults() {
  const confirmed = await confirm('Reset all settings to their default values? This cannot be undone.', {
    title: 'Reset to Defaults',
    variant: 'warning'
  })
  if (confirmed !== true) return
  isLoading.value = true
  try {
    // SB00 (#196): el backend resetea TODAS las superficies y la KV de
    // ajustes en una transacción (`settings_defaults::reset_all_settings`);
    // la UI ya no compensa en cliente.
    await generalSettings.resetToDefaults()
    await Promise.all([
      generalSettings.loadSettings(),
      downloadSettings.loadSettings(),
      lyricsSettings.loadSettings(),
      metadataSettings.loadSettings(),
      syncSettings.loadSettings(),
      advancedSettings.loadSettings()
    ])
    toast.success('Settings Reset', 'All settings are back to their default values.')
  } catch (err) {
    console.error('Failed to reset settings:', err)
    const errorMsg = err instanceof Error ? err.message : String(err)
    toast.error('Failed to reset settings', errorMsg || 'An error occurred while resetting settings.')
  } finally {
    isLoading.value = false
  }
}

const settingsCategories = [
  { id: 'general', name: 'General', icon: ICONS.settings.general, desc: 'Application behavior and storage paths' },
  { id: 'appearance', name: 'Appearance', icon: ICONS.settings.appearance, desc: 'Color themes, interface tint and WebKit rendering' },
  { id: 'services', name: 'Services & Priorities', icon: ICONS.settings.services, desc: 'Manage connections and download order' },
  { id: 'quality', name: 'Audio Quality', icon: ICONS.settings.quality, desc: 'Format preferences and limits' },
  { id: 'metadata', name: 'Metadata & Tags', icon: ICONS.settings.metadata, desc: 'Tagging sources and rules' },
  { id: 'lyrics', name: 'Lyrics', icon: ICONS.settings.lyrics, desc: 'Lyrics providers and storage' },
  // #197 (SB02): la pestaña «Duplicates» se oculta — sus ajustes carecían de
  // lector; reapertura en docs/auditoria/matriz-ajustes.md.
  { id: 'processing', name: 'Audio Processing', icon: ICONS.settings.processing, desc: 'Normalization and transcoding' },
  { id: 'folders', name: 'Folder Structure', icon: ICONS.settings.folders, desc: 'Naming templates and organization' },
  { id: 'sync', name: 'Sync & Scheduling', icon: ICONS.settings.sync, desc: 'Auto-sync and intervals' },
  { id: 'backup', name: 'Backup & Restore', icon: ICONS.settings.backup, desc: 'Export & import full library backups' },
  { id: 'advanced', name: 'Advanced', icon: ICONS.settings.advanced, desc: 'Database, networking, and debug' },
]

const initialCategory = typeof route?.query?.tab === 'string' 
  ? route.query.tab 
  : (typeof route?.query?.category === 'string' ? route.query.category : 'general')

const activeCategory = ref(settingsCategories.some(c => c.id === initialCategory) ? initialCategory : 'general')

watch(() => route?.query?.tab || route?.query?.category, (newTab) => {
  if (typeof newTab === 'string' && settingsCategories.some(c => c.id === newTab)) {
    activeCategory.value = newTab
  }
})

const activeCategoryName = computed(() => {
  return settingsCategories.find(c => c.id === activeCategory.value)?.name || 'Settings'
})
const activeCategoryDescription = computed(() => {
  return settingsCategories.find(c => c.id === activeCategory.value)?.desc || ''
})

// Lifecycle
onMounted(async () => {
  resetSaveStatus()
  try {
    await Promise.all([
      generalSettings.loadSettings(),
      downloadSettings.loadSettings(),
      lyricsSettings.loadSettings(),
      advancedSettings.loadSettings(),
      syncSettings.loadSettings()
    ])

    const health = await settingsApi.runHealthCheck()
    healthStatus.value = health
  } catch (err) {
    console.error('Failed to initialize settings:', err)
  } finally {
    isLoading.value = false
  }
})
</script>

<style scoped>
.custom-scrollbar::-webkit-scrollbar {
  width: 6px;
}
</style>
