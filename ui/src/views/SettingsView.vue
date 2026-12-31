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
          <div role="tablist" aria-label="Settings groups" class="view-tabs" @keydown="groupTabs.onKeydown">
            <button
              v-for="grp in categoryGroups"
              :key="grp.id"
              type="button"
              v-bind="groupTabs.getTabAttrs(grp.id)"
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
            data-testid="reset-all-settings"
            :disabled="isLoading"
            @click="handleResetToDefaults"
          >
            <AppIcon :name="ICONS.sync.retry" size="sm" />
            Reset all settings
          </button>
        </template>
      </PageHeader>

    </div>

  <div v-bind="groupTabs.getPanelAttrs(activeGroup)" class="settings-layout page-body flex-1 min-h-0 flex fluid-gap">
    <!-- Settings Sidebar: una categoría a la vez (decisión vigente). -->
    <div class="settings-nav w-64 flex-shrink-0 rounded-xl border border-line bg-surface overflow-y-auto p-2 custom-scrollbar">
      <div class="settings-search relative mb-2">
        <AppIcon
          :name="ICONS.library.search"
          size="sm"
          class="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 text-ink-3"
        />
        <input
          v-model="searchQuery"
          type="search"
          placeholder="Search settings…"
          aria-label="Search settings"
          data-testid="settings-search-input"
          class="settings-search-input w-full h-9 pl-8 pr-9 rounded-[8px] border border-line-control bg-lowest text-sm text-ink placeholder:text-ink-3 focus-visible:focus-ring"
        />
        <button
          v-if="searchQuery"
          type="button"
          aria-label="Clear search"
          data-testid="settings-search-clear"
          class="absolute right-0.5 top-1/2 -translate-y-1/2 inline-flex items-center justify-center size-8 rounded text-ink-3 hover:text-ink hover:bg-elevated cursor-pointer"
          @click="clearSearch"
        >
          <AppIcon :name="ICONS.nav.close" size="xs" />
        </button>
      </div>
      <nav v-if="visibleCategories.length > 0" class="settings-nav-list space-y-1" aria-label="Settings categories">
        <div
          v-for="item in visibleCategories"
          :key="item.id"
          class="settings-nav-group space-y-1"
        >
          <button
            type="button"
            :aria-current="activeCategory === item.id ? 'page' : undefined"
            :data-testid="`settings-category-${item.id}`"
            @click="selectCategory(item.id)"
            :class="[
              'settings-nav-item w-full flex items-center gap-3 px-3 h-9 text-sm font-medium rounded-[8px] transition-colors cursor-pointer text-left',
              activeCategory === item.id
                ? 'bg-accent-soft text-accent-ink border border-accent/30'
                : 'text-ink-2 hover:bg-elevated hover:text-ink border border-transparent'
            ]"
          >
            <AppIcon :name="item.icon" size="md" :active="activeCategory === item.id" />
            <span class="truncate">{{ item.name }}</span>
          </button>
          <div
            v-if="normalizedSearch && matchingSectionsByCategory[item.id]?.length"
            class="settings-nav-sections pl-3 space-y-0.5"
            :data-testid="`settings-section-matches-${item.id}`"
          >
            <button
              v-for="section in matchingSectionsByCategory[item.id]"
              :key="section.id"
              type="button"
              :data-testid="`settings-section-jump-${section.id}`"
              :class="[
                'settings-nav-section w-full flex items-center justify-between gap-2 pl-3 pr-2.5 py-1 rounded-r-[8px] text-xs transition-colors cursor-pointer text-left',
                activeCategory === item.id && activeSectionId === section.id
                  ? 'border-l-2 border-accent bg-accent-soft/70 text-accent-ink font-medium'
                  : 'border-l border-control text-ink-2 hover:text-ink hover:bg-elevated'
              ]"
              @click="jumpToSection(item.id, section.id)"
            >
              <span class="truncate">{{ section.label }}</span>
              <AppIcon
                v-if="activeCategory === item.id && activeSectionId === section.id"
                :name="ICONS.nav.breadcrumb"
                size="xs"
                class="shrink-0 text-accent-ink"
              />
            </button>
          </div>
        </div>
      </nav>
      <div
        v-else
        data-testid="settings-search-empty"
        class="px-3 py-6 text-center space-y-2"
      >
        <p class="text-xs text-ink-2">No settings match "{{ searchQuery.trim() }}".</p>
        <button
          type="button"
          data-testid="settings-search-clear-empty"
          class="btn btn--compact btn--secondary"
          @click="clearSearch"
        >
          Clear search
        </button>
      </div>
    </div>

    <!-- Settings Content Panel -->
    <div ref="settingsMainRef" class="settings-main flex-1 rounded-xl border border-line bg-surface overflow-y-auto custom-scrollbar fluid-panel-pad">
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
          <ErrorMessage
            v-if="loadError"
            variant="card"
            title="Could not load settings"
            :message="loadError"
            retry-label="Retry"
            retry-testid="settings-load-retry"
            data-testid="settings-load-error"
            @retry="loadAllSettings"
          />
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
          <SettingsDownloads v-if="activeCategory === 'downloads'" />
          <SettingsFolders v-if="activeCategory === 'folders'" />
          <SettingsSync v-if="activeCategory === 'sync'" />
          <SettingsScrobbling v-if="activeCategory === 'scrobbling'" />
          <SettingsBackup v-if="activeCategory === 'backup'" />
          <SettingsAdvanced v-if="activeCategory === 'advanced'" />
        </template>
        </div>
      </div>
  </div>
  </div>
</template>

<script setup lang="ts">
import { formatActionError } from '@/composables/useActionError'
import { provideHeadingLevel } from '@/composables/useHeadingLevel'
// FE-PERF-01: nombre explícito — el `include` de <KeepAlive> (App.vue /
// keepAliveViews.ts) filtra por `name`, y debe coincidir exactamente.
defineOptions({ name: 'SettingsView' })
// SettingsView renders each category title as `<h2>`, so child settings panels
// render their section headings at `<h3>`.
provideHeadingLevel(2)
import PageHeader from '@/components/ui/PageHeader.vue'
import ErrorMessage from '@/components/ui/ErrorMessage.vue'
import SkeletonRows from '@/components/ui/SkeletonRows.vue'
import AppIcon from '@/components/ui/AppIcon.vue'
import { ICONS } from '@/design/icons'
import {
  SETTINGS_CATEGORIES,
  SETTINGS_CATEGORY_GROUPS,
  getMatchingSections,
  matchesCategorySearch,
  type SettingsCategoryGroup,
  type SettingsSection,
} from './settings/settingsCategories'
import { ref, computed, watch, onMounted, onBeforeUnmount, nextTick } from 'vue'
import { useTablist } from '@/composables/useTablist'
import { useRoute } from 'vue-router'
import { useRouteQuery } from '@/composables/useRouteQuery'
import { resetSaveStatus, useSaveStatus } from '@/api/saveStatus'
// R13: unified confirm (previously the native plugin-dialog, outside the window).
import { confirmDestructive } from '@/composables/useToast'
import { useToast } from '@/composables/useToast'
import { useDownloadSettings } from '@/composables/useDownloadSettings'
import { useLyricsSettings } from '@/composables/useLyricsSettings'
import { useAdvancedSettings } from '@/composables/useAdvancedSettings'
import { useGeneralSettings } from '@/composables/useGeneralSettings'
import { useMetadataSettings } from '@/composables/useMetadataSettings'
import { useSyncSettings } from '@/composables/useSyncSettings'
import SettingsMetadata from './settings/SettingsMetadata.vue'
import SettingsSync from './settings/SettingsSync.vue'
import SettingsScrobbling from './settings/SettingsScrobbling.vue'
import SettingsDownloads from './settings/SettingsDownloads.vue'
import SettingsFolders from './settings/SettingsFolders.vue'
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
const loadError = ref<string | null>(null)
const { status: saveStatus, error: saveError } = useSaveStatus()


async function handleResetToDefaults() {
  const confirmed = await confirmDestructive('Reset all settings to their default values? This cannot be undone.', {
    title: 'Reset all settings',
    confirmLabel: 'Reset all settings'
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
    const errorMsg = formatActionError(err)
    toast.error('Failed to reset settings', errorMsg || 'An error occurred while resetting settings.')
  } finally {
    isLoading.value = false
  }
}

type CategoryGroup = SettingsCategoryGroup

const categoryGroups = SETTINGS_CATEGORY_GROUPS

const settingsCategories = SETTINGS_CATEGORIES

const activeGroup = ref<CategoryGroup>('all')
const searchQuery = ref('')
const normalizedSearch = computed(() => searchQuery.value.trim().toLowerCase())
const settingsMainRef = ref<HTMLElement | null>(null)
const activeSectionId = ref<string | null>(null)
let highlightedSectionEl: HTMLElement | null = null
let highlightTimer: ReturnType<typeof setTimeout> | null = null
const SECTION_HIGHLIGHT_MS = 2400

const visibleCategories = computed(() => {
  const query = normalizedSearch.value
  if (query) {
    return settingsCategories.filter(c => matchesCategorySearch(c, query))
  }
  return activeGroup.value === 'all'
    ? settingsCategories
    : settingsCategories.filter(c => c.group === activeGroup.value)
})

const matchingSectionsByCategory = computed<Record<string, SettingsSection[]>>(() => {
  const query = normalizedSearch.value
  if (!query) return {}
  const map: Record<string, SettingsSection[]> = {}
  for (const category of visibleCategories.value) {
    const matches = getMatchingSections(category, query)
    if (matches.length > 0) {
      map[category.id] = matches
    }
  }
  return map
})

const initialCategory = typeof route?.query?.tab === 'string' 
  ? route.query.tab 
  : (typeof route?.query?.category === 'string' ? route.query.category : 'general')

const activeCategory = ref(settingsCategories.some(c => c.id === initialCategory) ? initialCategory : 'general')

function clearSectionHighlight() {
  if (highlightTimer) {
    clearTimeout(highlightTimer)
    highlightTimer = null
  }
  if (highlightedSectionEl) {
    highlightedSectionEl.classList.remove('settings-section-highlighted')
    highlightedSectionEl = null
  }
}

function selectCategory(categoryId: string) {
  activeCategory.value = categoryId
  activeSectionId.value = null
  clearSectionHighlight()
}

async function jumpToSection(categoryId: string, sectionId: string) {
  activeCategory.value = categoryId
  activeSectionId.value = sectionId
  clearSectionHighlight()
  await nextTick()
  const root = settingsMainRef.value
  const escapedId = typeof CSS !== 'undefined' && typeof CSS.escape === 'function'
    ? CSS.escape(sectionId)
    : sectionId.replace(/[^a-zA-Z0-9_-]/g, '\\$&')
  const target = (root?.querySelector(`#${escapedId}`) ?? document.getElementById(sectionId)) as HTMLElement | null
  if (!target) return
  if (typeof target.scrollIntoView === 'function') {
    target.scrollIntoView({ behavior: 'smooth', block: 'start' })
  }
  target.classList.add('settings-section-highlighted')
  highlightedSectionEl = target
  highlightTimer = setTimeout(() => {
    target.classList.remove('settings-section-highlighted')
    if (highlightedSectionEl === target) {
      highlightedSectionEl = null
    }
    highlightTimer = null
  }, SECTION_HIGHLIGHT_MS)
}

function clearSearch() {
  searchQuery.value = ''
  activeSectionId.value = null
  clearSectionHighlight()
}

watch(visibleCategories, (next) => {
  if (next.length > 0 && !next.some(c => c.id === activeCategory.value)) {
    activeCategory.value = next[0].id
  }
})

watch(normalizedSearch, (query) => {
  if (!query) {
    activeSectionId.value = null
    clearSectionHighlight()
  }
})

function selectGroup(group: CategoryGroup) {
  if (searchQuery.value) {
    searchQuery.value = ''
  }
  activeGroup.value = group
  const next = visibleCategories.value
  if (!next.some(c => c.id === activeCategory.value) && next.length > 0) {
    activeCategory.value = next[0].id
  }
}

const groupTabs = useTablist<CategoryGroup>({
  tabs: () => categoryGroups.map((grp) => ({ value: grp.id })),
  active: activeGroup,
  onSelect: selectGroup,
  idPrefix: 'settings-groups',
})

function applySettingsTabQuery(values: Record<'tab' | 'category', string | null>) {
  const requested = values.tab || values.category
  if (!requested) return
  const target = settingsCategories.find(c => c.id === requested)
  if (!target) return
  searchQuery.value = ''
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

async function loadAllSettings() {
  isLoading.value = true
  loadError.value = null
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
    loadError.value = formatActionError(err, 'Failed to load settings')
  } finally {
    isLoading.value = false
  }
}

// Lifecycle
onMounted(async () => {
  resetSaveStatus()
  await loadAllSettings()
})

onBeforeUnmount(() => {
  clearSectionHighlight()
})
</script>

<style scoped>
.settings-search-input::-webkit-search-cancel-button {
  -webkit-appearance: none;
  appearance: none;
}

.settings-main :deep([id]) {
  scroll-margin-top: 1rem;
  transition: box-shadow 0.25s ease, background-color 0.25s ease, border-color 0.25s ease;
}

.settings-main :deep(.settings-section-highlighted) {
  border-radius: 0.75rem;
  padding: 1rem;
  margin-left: -1rem;
  margin-right: -1rem;
  background-color: color-mix(in srgb, var(--accent) 6%, transparent);
  box-shadow: 0 0 0 1px color-mix(in srgb, var(--accent) 60%, transparent);
}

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
    overflow: visible;
    padding: var(--space-2);
  }

  .settings-nav-list {
    display: flex;
    flex-direction: row;
    flex-wrap: nowrap;
    gap: var(--space-1);
    overflow-x: auto;
    overflow-y: hidden;
  }

  .settings-nav-list > * {
    margin-top: 0;
  }

  .settings-nav-group {
    display: flex;
    flex-direction: row;
    align-items: center;
    gap: var(--space-1);
    flex-shrink: 0;
  }

  .settings-nav-sections {
    display: flex;
    flex-direction: row;
    padding-left: 0;
    gap: var(--space-1);
  }

  .settings-nav-section {
    width: auto;
    white-space: nowrap;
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
