<template>
  <div class="h-full flex flex-col bg-base overflow-hidden">
    <div class="page-top">
      <PageHeader
        :icon="ICONS.nav.settings"
        eyebrow="Workspace"
        title="Settings"
        subtitle="Preferences save automatically across all services and local storage"
      >
        <template #badges>
          <!-- #782: todo se guarda solo; este es el único indicador. -->
          <span role="status" aria-live="polite" data-testid="settings-save-status">
            <span v-if="saveStatus === 'saving'" class="text-xs text-ink-2">Saving…</span>
            <span v-else-if="saveStatus === 'saved'" class="text-xs text-ink-2">Changes saved</span>
            <span v-else-if="saveStatus === 'error'" class="select-text text-xs text-error">Could not save: {{ saveError }}</span>
          </span>
        </template>
        <template #actions>
          <div role="tablist" aria-label="Settings groups" class="view-tabs" @keydown="onGroupKeydown">
            <button
              v-for="grp in categoryGroups"
              :key="grp.id"
              type="button"
              role="tab"
              :aria-selected="activeGroup === grp.id"
              :tabindex="activeGroup === grp.id ? 0 : -1"
              :data-testid="`settings-group-${grp.id}`"
              class="view-tab"
              @click="selectGroup(grp.id)"
            >
              {{ grp.label }}
            </button>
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

  <div class="settings-layout page-body flex-1 min-h-0 flex fluid-gap">
    <!-- Settings Sidebar: una categoría a la vez (decisión vigente). -->
    <aside class="settings-nav w-64 flex-shrink-0 rounded-xl border border-line bg-surface overflow-y-auto p-2 custom-scrollbar">
      <nav class="settings-nav-list space-y-1" aria-label="Settings categories">
      <button
        v-for="item in visibleCategories"
        :key="item.id"
        type="button"
        :aria-current="activeCategory === item.id ? 'page' : undefined"
        @click="activeCategory = item.id"
        :class="[
          'settings-nav-item w-full flex items-center gap-3 px-3 h-9 text-sm font-medium rounded-[8px] transition-colors cursor-pointer',
          activeCategory === item.id
            ? 'bg-accent-soft text-accent-ink'
            : 'text-ink-2 hover:bg-elevated hover:text-ink'
        ]"
      >
        <AppIcon :name="item.icon" size="md" :active="activeCategory === item.id" />
        {{ item.name }}
      </button>
      </nav>
    </aside>

    <!-- Settings Content Panel -->
    <main class="settings-main flex-1 rounded-xl border border-line bg-surface overflow-y-auto custom-scrollbar fluid-panel-pad">
      <div class="mx-auto space-y-8 max-w-4xl">
        
        <!-- Headers for Active Category -->
        <div>
          <h2 class="text-2xl font-bold text-ink">{{ activeCategoryName }}</h2>
          <p class="text-ink-2 mt-1">{{ activeCategoryDescription }}</p>
        </div>

        <!-- Global Loader -->
        <SkeletonRows v-if="isLoading" :count="8" label="Loading settings…" />

        <!-- Settings Content (v-else) -->
        <template v-else>
          <!-- #51: cada sección en un solo sitio. Appearance ya no se repite
               dentro de General; vive solo en su categoría. -->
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
import SkeletonRows from '@/components/ui/SkeletonRows.vue'
import AppIcon from '@/components/ui/AppIcon.vue'
import { ICONS, type IconName } from '@/design/icons'
import { ref, computed, onMounted } from 'vue'
import { useRoute } from 'vue-router'
import { useRouteQuery } from '@/composables/useRouteQuery'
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

type CategoryGroup = 'all' | 'core' | 'media' | 'sync'

const categoryGroups: { id: CategoryGroup; label: string }[] = [
  { id: 'all', label: 'All Categories' },
  { id: 'core', label: 'Core & UI' },
  { id: 'media', label: 'Media & Audio' },
  { id: 'sync', label: 'Sync & System' },
]

const settingsCategories: { id: string; group: Exclude<CategoryGroup, 'all'>; name: string; icon: IconName; desc: string }[] = [
  { id: 'general', group: 'core', name: 'General', icon: ICONS.settings.general, desc: 'Application behavior and storage paths' },
  { id: 'appearance', group: 'core', name: 'Appearance', icon: ICONS.settings.appearance, desc: 'Color themes, interface tint and WebKit rendering' },
  { id: 'services', group: 'sync', name: 'Services & Priorities', icon: ICONS.settings.services, desc: 'Manage connections and download order' },
  { id: 'quality', group: 'media', name: 'Audio Quality', icon: ICONS.settings.quality, desc: 'Format preferences and limits' },
  { id: 'metadata', group: 'media', name: 'Metadata & Tags', icon: ICONS.settings.metadata, desc: 'Tagging sources and rules' },
  { id: 'lyrics', group: 'media', name: 'Lyrics', icon: ICONS.settings.lyrics, desc: 'Lyrics providers and storage' },
  // #197 (SB02): la pestaña «Duplicates» se oculta — sus ajustes carecían de
  // lector; reapertura en docs/auditoria/matriz-ajustes.md.
  { id: 'processing', group: 'media', name: 'Audio Processing', icon: ICONS.settings.processing, desc: 'Normalization and transcoding' },
  { id: 'folders', group: 'sync', name: 'Folder Structure', icon: ICONS.settings.folders, desc: 'Naming templates and organization' },
  { id: 'sync', group: 'sync', name: 'Sync & Scheduling', icon: ICONS.settings.sync, desc: 'Auto-sync and intervals' },
  { id: 'backup', group: 'sync', name: 'Backup & Restore', icon: ICONS.settings.backup, desc: 'Export & import full library backups' },
  { id: 'advanced', group: 'core', name: 'Advanced', icon: ICONS.settings.advanced, desc: 'Database, networking, and debug' },
]

const activeGroup = ref<CategoryGroup>('all')

const visibleCategories = computed(() =>
  activeGroup.value === 'all'
    ? settingsCategories
    : settingsCategories.filter(c => c.group === activeGroup.value)
)

const initialCategory = typeof route?.query?.tab === 'string' 
  ? route.query.tab 
  : (typeof route?.query?.category === 'string' ? route.query.category : 'general')

const activeCategory = ref(settingsCategories.some(c => c.id === initialCategory) ? initialCategory : 'general')

function selectGroup(group: CategoryGroup) {
  activeGroup.value = group
  const next = visibleCategories.value
  if (!next.some(c => c.id === activeCategory.value) && next.length > 0) {
    activeCategory.value = next[0].id
  }
}

function onGroupKeydown(event: KeyboardEvent) {
  const step = event.key === 'ArrowRight' ? 1 : event.key === 'ArrowLeft' ? -1 : 0
  if (!step) return
  event.preventDefault()
  const ids = categoryGroups.map(g => g.id)
  const next = ids[(ids.indexOf(activeGroup.value) + step + ids.length) % ids.length]
  selectGroup(next)
  const list = event.currentTarget as HTMLElement
  list.querySelector<HTMLElement>(`[data-testid="settings-group-${next}"]`)?.focus()
}

function applySettingsTabQuery(values: Record<'tab' | 'category', string | null>) {
  const requested = values.tab || values.category
  if (!requested) return
  const target = settingsCategories.find(c => c.id === requested)
  if (!target) return
  activeCategory.value = target.id
  if (activeGroup.value !== 'all' && activeGroup.value !== target.group) {
    activeGroup.value = target.group
  }
}

useRouteQuery(['tab', 'category'], applySettingsTabQuery)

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
  } catch (err) {
    console.error('Failed to initialize settings:', err)
  } finally {
    isLoading.value = false
  }
})
</script>

<style scoped>
/* X-45: collapse sidebar categories into a scrollable horizontal strip on narrow panes. */
@container page-content (min-width: 721px) and (max-width: 900px) {
  .settings-nav {
    width: 13rem;
  }
}

@container page-content (max-width: 720px) {
  .settings-layout {
    flex-direction: column;
  }

  .settings-nav {
    width: 100%;
    flex-shrink: 0;
    overflow-x: auto;
    overflow-y: hidden;
    padding: var(--space-2);
  }

  .settings-nav-list {
    display: flex;
    flex-direction: row;
    flex-wrap: nowrap;
    gap: var(--space-1);
  }

  .settings-nav-list > * {
    margin-top: 0;
  }

  .settings-nav-item {
    width: auto;
    flex-shrink: 0;
    white-space: nowrap;
    min-height: var(--target-min);
  }

  .settings-main {
    width: 100%;
    min-height: 0;
  }
}
</style>
