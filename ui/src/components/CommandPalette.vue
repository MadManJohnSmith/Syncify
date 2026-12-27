<template>
  <BaseModal
    v-model:open="isOpen"
    title="Command Palette"
    size="lg"
    placement="top"
    hide-header
    flush-body
    card-class="command-palette overflow-hidden"
  >
    <!-- Input Field -->
    <div class="palette-input relative border-b border-line shrink-0">
      <AppIcon :name="ICONS.library.search" size="lg" class="absolute left-5 top-1/2 -translate-y-1/2 text-ink-3 pointer-events-none" />
      <input
        ref="searchInput"
        v-model="query"
        type="text"
        role="combobox"
        aria-autocomplete="list"
        aria-controls="command-palette-listbox"
        :aria-expanded="totalResults > 0 ? 'true' : 'false'"
        :aria-activedescendant="activeOptionId"
        aria-label="Search commands, tracks, and settings"
        data-autofocus
        aria-label="Command palette search"
        v-bind="combobox.inputAttrs.value"
        :placeholder="placeholder"
        class="w-full h-16 pl-14 pr-12 bg-transparent text-lg text-ink placeholder:text-ink-3 focus-visible:-outline-offset-2"
        @keydown="handleKeydown"
      >
      <button
        v-if="query"
        type="button"
        aria-label="Clear query"
        class="absolute right-4 top-1/2 -translate-y-1/2 w-8 h-8 flex items-center justify-center text-ink-3 hover:text-ink hover:bg-elevated rounded-md transition-colors target-min"
        @click="clearQuery"
      >
        <AppIcon :name="ICONS.nav.close" size="md" />
      </button>
    </div>

    <!-- Results Panel -->
    <div class="palette-results flex-1 min-h-0 max-h-[500px] overflow-y-auto custom-scrollbar">
      <div
        v-if="combobox.isExpanded.value"
        v-bind="combobox.listboxAttrs.value"
        aria-label="Command palette results"
        class="sr-only"
      ></div>
      <!-- Hint Bar -->
      <div v-if="!query" class="px-5 py-3 border-b border-line flex items-center gap-4 text-xs text-ink-2">
        <span><kbd class="keyboard-key keyboard-key-sm">/</kbd> Actions</span>
        <span><kbd class="keyboard-key keyboard-key-sm">&gt;</kbd> Settings</span>
        <span><kbd class="keyboard-key keyboard-key-sm">@</kbd> Artists</span>
        <span><kbd class="keyboard-key keyboard-key-sm">#</kbd> Tags</span>
      </div>

      <!-- Recent Searches -->
      <div v-if="!query && recentSearches.length > 0" class="result-category">
        <div class="px-5 py-2 flex items-center justify-between">
          <span class="text-label-md font-semibold text-ink-3 uppercase">Recent</span>
          <button type="button" class="btn btn--ghost btn--compact target-min text-xs" @click="clearRecent">Clear</button>
        </div>
        <div
          v-for="(item, index) in recentSearches"
          :key="'recent-' + index"
          v-bind="combobox.optionAttrs(index)"
          :class="[
            'result-item recent-search flex items-center gap-3 px-5 py-2.5 cursor-pointer transition-colors',
            selectedIndex === index ? 'bg-accent-tint' : 'hover:bg-elevated'
          ]"
          @click="selectRecent(item)"
        >
          <AppIcon :name="ICONS.status.history" size="md" class="text-ink-3 shrink-0" />
          <span class="text-sm text-ink-2">{{ item }}</span>
        </div>
      </div>

      <!-- Loading State -->
      <div v-if="isSearching && query" class="py-6 text-center">
        <AppIcon :name="ICONS.status.loading" size="xl" class="text-accent animate-spin" />
        <p class="text-ink-2 text-sm mt-2">Searching...</p>
      </div>

      <!-- Tracks Results -->
      <div v-if="!isSearching && filteredTracks.length > 0" class="result-category">
        <div class="px-5 py-2">
          <span class="text-label-md font-semibold text-ink-3 uppercase">Tracks</span>
        </div>
        <div
          v-for="(track, index) in visibleTracks"
          :key="'track-' + track.id"
          :class="[
            'result-item result-track flex items-center gap-3 px-5 py-2.5 cursor-pointer transition-colors',
            getGlobalIndex('tracks', index) === selectedIndex ? 'bg-accent-tint' : 'hover:bg-elevated'
          ]"
          @click="selectTrack(track)"
        >
          <div
            v-bind="combobox.optionAttrs(getGlobalIndex('tracks', index))"
            class="flex items-center gap-3 flex-1 min-w-0"
          >
            <div class="w-10 h-10 rounded-md bg-elevated border border-line shrink-0 flex items-center justify-center">
              <AppIcon :name="ICONS.media.track" size="md" class="text-accent-ink" />
            </div>
            <div class="flex-1 min-w-0">
              <p class="text-sm font-medium text-ink truncate">
                <template v-for="(seg, sIdx) in highlightSegments(track.title)" :key="sIdx">
                  <mark v-if="seg.hit" class="bg-accent-tint text-accent-ink rounded-sm px-1">{{ seg.text }}</mark>
                  <template v-else>{{ seg.text }}</template>
                </template>
              </p>
              <p class="text-xs text-ink-2 truncate">{{ track.artist }} · {{ track.album }}</p>
            </div>
            <div v-if="track.service || track.quality" class="flex items-center gap-2 shrink-0">
              <AppBadge v-if="track.service" tone="neutral">{{ track.service }}</AppBadge>
              <AppBadge v-if="track.quality" tone="accent">{{ track.quality }}</AppBadge>
            </div>
          </div>
          <button
            type="button"
            class="btn btn--ghost btn--icon target-min shrink-0"
            title="Show in Library (Shift+Enter)"
            aria-label="Show in Library"
            data-testid="palette-show-in-library"
            @click.stop="showInLibrary(track)"
          >
            <AppIcon :name="ICONS.nav.library" size="md" />
          </button>
        </div>

      <!-- Actions Results -->
      <div v-if="filteredActions.length > 0" class="result-category">
        <div class="px-5 py-2">
          <span class="text-label-md font-semibold text-ink-3 uppercase">Actions</span>
        </div>
        <div
          v-for="(action, index) in filteredActions"
          :key="'action-' + action.id"
          v-bind="combobox.optionAttrs(getGlobalIndex('actions', index))"
          :class="[
            'result-item result-action flex items-center gap-3 px-5 py-2.5 cursor-pointer transition-colors',
            getGlobalIndex('actions', index) === selectedIndex ? 'bg-accent-tint' : 'hover:bg-elevated'
          ]"
          @click="executeAction(action)"
        >
          <div class="w-8 h-8 rounded-md bg-accent-tint text-accent-ink flex items-center justify-center shrink-0">
            <span class="material-symbols-outlined icon-md" aria-hidden="true">{{ action.icon }}</span>
          </div>
          <div
            v-for="(track, index) in visibleTracks"
            :key="'track-' + track.id"
            :id="`palette-option-${getGlobalIndex('tracks', index)}`"
            role="option"
            :aria-selected="getGlobalIndex('tracks', index) === selectedIndex ? 'true' : 'false'"
            :class="[
              'result-item result-track flex items-center gap-3 px-5 py-2.5 cursor-pointer transition-colors',
              getGlobalIndex('tracks', index) === selectedIndex ? 'bg-accent-tint' : 'hover:bg-elevated'
            ]"
            @click="selectTrack(track)"
          >
            <div class="w-10 h-10 rounded-md bg-elevated border border-line shrink-0 flex items-center justify-center">
              <AppIcon :name="ICONS.media.track" size="md" class="text-accent-ink" />
            </div>
            <div class="flex-1 min-w-0">
              <p class="text-sm font-medium text-ink truncate">
                <template v-for="(seg, sIdx) in highlightSegments(track.title)" :key="sIdx">
                  <mark v-if="seg.hit" class="bg-accent-tint text-accent-ink rounded-sm px-1">{{ seg.text }}</mark>
                  <template v-else>{{ seg.text }}</template>
                </template>
              </p>
              <p class="text-xs text-ink-2 truncate">{{ track.artist }} · {{ track.album }}</p>
            </div>
            <div class="flex items-center gap-2 shrink-0">
              <AppBadge v-if="track.service" tone="neutral">{{ track.service }}</AppBadge>
              <AppBadge v-if="track.quality" tone="accent">{{ track.quality }}</AppBadge>
              <!-- Secondary pointer shortcut (keyboard equivalent: Shift+Enter);
                   kept out of the accessibility tree to avoid nested-interactive inside role="option". -->
              <span
                class="btn btn--ghost btn--icon target-min inline-flex items-center justify-center"
                title="Show in Library (Shift+Enter)"
                aria-hidden="true"
                data-testid="palette-show-in-library"
                @click.stop="showInLibrary(track)"
              >
                <AppIcon :name="ICONS.nav.library" size="md" />
              </span>
            </div>
          </div>
        </div>

      <!-- Settings Results -->
      <div v-if="filteredSettings.length > 0" class="result-category">
        <div class="px-5 py-2">
          <span class="text-label-md font-semibold text-ink-3 uppercase">Settings</span>
        </div>
        <div
          v-for="(setting, index) in filteredSettings"
          :key="'setting-' + setting.id"
          v-bind="combobox.optionAttrs(getGlobalIndex('settings', index))"
          :class="[
            'result-item result-setting flex items-center gap-3 px-5 py-2.5 cursor-pointer transition-colors',
            getGlobalIndex('settings', index) === selectedIndex ? 'bg-accent-tint' : 'hover:bg-elevated'
          ]"
          @click="openSetting(setting)"
        >
          <div class="w-8 h-8 rounded-md bg-elevated text-ink-2 flex items-center justify-center shrink-0">
            <AppIcon :name="setting.icon" size="md" />
          </div>
          <div
            v-for="(action, index) in filteredActions"
            :key="'action-' + action.id"
            :id="`palette-option-${getGlobalIndex('actions', index)}`"
            role="option"
            :aria-selected="getGlobalIndex('actions', index) === selectedIndex ? 'true' : 'false'"
            :class="[
              'result-item result-action flex items-center gap-3 px-5 py-2.5 cursor-pointer transition-colors',
              getGlobalIndex('actions', index) === selectedIndex ? 'bg-accent-tint' : 'hover:bg-elevated'
            ]"
            @click="executeAction(action)"
          >
            <div class="w-8 h-8 rounded-md bg-accent-tint text-accent-ink flex items-center justify-center shrink-0">
              <span class="material-symbols-outlined icon-md" aria-hidden="true">{{ action.icon }}</span>
            </div>
            <div class="flex-1 min-w-0">
              <p class="text-sm font-medium text-ink">
                <template v-for="(seg, sIdx) in highlightSegments(action.name)" :key="sIdx">
                  <mark v-if="seg.hit" class="bg-accent-tint text-accent-ink rounded-sm px-1">{{ seg.text }}</mark>
                  <template v-else>{{ seg.text }}</template>
                </template>
              </p>
              <p class="text-xs text-ink-2">{{ action.description }}</p>
            </div>
            <AppIcon :name="ICONS.nav.next" size="md" class="text-ink-3 shrink-0" />
          </div>
        </div>

        <!-- Settings Results -->
        <div v-if="filteredSettings.length > 0" class="result-category" role="group" aria-labelledby="palette-heading-settings">
          <div id="palette-heading-settings" role="presentation" class="px-5 py-2">
            <span class="text-label-md font-semibold text-ink-3 uppercase">Settings</span>
          </div>
          <div
            v-for="(setting, index) in filteredSettings"
            :key="'setting-' + setting.id"
            :id="`palette-option-${getGlobalIndex('settings', index)}`"
            role="option"
            :aria-selected="getGlobalIndex('settings', index) === selectedIndex ? 'true' : 'false'"
            :class="[
              'result-item result-setting flex items-center gap-3 px-5 py-2.5 cursor-pointer transition-colors',
              getGlobalIndex('settings', index) === selectedIndex ? 'bg-accent-tint' : 'hover:bg-elevated'
            ]"
            @click="openSetting(setting)"
          >
            <div class="w-8 h-8 rounded-md bg-elevated text-ink-2 flex items-center justify-center shrink-0">
              <AppIcon :name="ICONS.nav.settings" size="md" />
            </div>
            <div class="flex-1 min-w-0">
              <p class="text-sm font-medium text-ink">
                <template v-for="(seg, sIdx) in highlightSegments(setting.name)" :key="sIdx">
                  <mark v-if="seg.hit" class="bg-accent-tint text-accent-ink rounded-sm px-1">{{ seg.text }}</mark>
                  <template v-else>{{ seg.text }}</template>
                </template>
              </p>
              <p class="text-xs text-ink-2">{{ setting.path }}</p>
            </div>
          </div>
        </div>

        <!-- Navigation Results -->
        <div v-if="filteredNav.length > 0" class="result-category" role="group" aria-labelledby="palette-heading-nav">
          <div id="palette-heading-nav" role="presentation" class="px-5 py-2">
            <span class="text-label-md font-semibold text-ink-3 uppercase">Navigation</span>
          </div>
          <div
            v-for="(nav, index) in filteredNav"
            :key="'nav-' + nav.id"
            :id="`palette-option-${getGlobalIndex('nav', index)}`"
            role="option"
            :aria-selected="getGlobalIndex('nav', index) === selectedIndex ? 'true' : 'false'"
            :class="[
              'result-item result-nav flex items-center gap-3 px-5 py-2.5 cursor-pointer transition-colors',
              getGlobalIndex('nav', index) === selectedIndex ? 'bg-accent-tint' : 'hover:bg-elevated'
            ]"
            @click="navigate(nav)"
          >
            <div class="w-8 h-8 rounded-md bg-lowest border border-line text-ok flex items-center justify-center shrink-0">
              <span class="material-symbols-outlined icon-md" aria-hidden="true">{{ nav.icon }}</span>
            </div>
            <div class="flex-1 min-w-0">
              <p class="text-sm font-medium text-ink">
                <template v-for="(seg, sIdx) in highlightSegments(nav.name)" :key="sIdx">
                  <mark v-if="seg.hit" class="bg-accent-tint text-accent-ink rounded-sm px-1">{{ seg.text }}</mark>
                  <template v-else>{{ seg.text }}</template>
                </template>
              </p>
            </div>
            <kbd class="keyboard-key keyboard-key-sm">{{ nav.shortcut }}</kbd>
          </div>
        </div>
      </div>

      <!-- Navigation Results -->
      <div v-if="filteredNav.length > 0" class="result-category">
        <div class="px-5 py-2">
          <span class="text-label-md font-semibold text-ink-3 uppercase">Navigation</span>
        </div>
        <div
          v-for="(nav, index) in filteredNav"
          :key="'nav-' + nav.id"
          v-bind="combobox.optionAttrs(getGlobalIndex('nav', index))"
          :class="[
            'result-item result-nav flex items-center gap-3 px-5 py-2.5 cursor-pointer transition-colors',
            getGlobalIndex('nav', index) === selectedIndex ? 'bg-accent-tint' : 'hover:bg-elevated'
          ]"
          @click="navigate(nav)"
        >
          <div class="w-8 h-8 rounded-md bg-lowest border border-line text-ok flex items-center justify-center shrink-0">
            <span class="material-symbols-outlined icon-md" aria-hidden="true">{{ nav.icon }}</span>
          </div>
          <div class="flex-1 min-w-0">
            <p class="text-sm font-medium text-ink">
              <template v-for="(seg, sIdx) in highlightSegments(nav.name)" :key="sIdx">
                <mark v-if="seg.hit" class="bg-accent-tint text-accent-ink rounded-sm px-1">{{ seg.text }}</mark>
                <template v-else>{{ seg.text }}</template>
              </template>
            </p>
          </div>
          <kbd class="keyboard-key keyboard-key-sm">{{ nav.shortcut }}</kbd>
        </div>
      </div>

      <!-- No Results -->
      <EmptyState
        v-if="query && !hasResults && !isSearching"
        class="no-results"
        compact
        kind="filtered"
        :icon="ICONS.library.noResults"
        title="No results found"
        hint="Try different keywords, or use / for actions and > for settings."
      />

      <!-- Empty State (when no query and no recent) -->
      <EmptyState
        v-if="!query && recentSearches.length === 0"
        compact
        :icon="ICONS.library.search"
        title="Search for tracks, actions, or settings"
        hint="Start typing or use prefixes for specific categories."
      />
    </div>

    <!-- Footer -->
    <div class="px-5 py-3 bg-shell border-t border-line flex items-center justify-between text-xs text-ink-2 shrink-0">
      <div class="flex items-center gap-4">
        <span><kbd class="keyboard-key keyboard-key-sm">↑↓</kbd> navigate</span>
        <span><kbd class="keyboard-key keyboard-key-sm">↵</kbd> select</span>
        <span><kbd class="keyboard-key keyboard-key-sm">esc</kbd> close</span>
      </div>
      <span class="flex items-center gap-1">
        <AppIcon :name="ICONS.settings.shortcuts" size="xs" />
        <kbd class="keyboard-key keyboard-key-sm">Ctrl</kbd>+<kbd class="keyboard-key keyboard-key-sm">K</kbd>
      </span>
    </div>
  </BaseModal>
</template>

<script setup lang="ts">
import { ref, computed, watch, nextTick, onMounted, onUnmounted } from 'vue'
import { useRouter } from 'vue-router'
import { searchTracks } from '@/api/library'
import { getServiceStatuses } from '@/api/accounts'
import { clearQueue, retryAllFailed } from '@/api/queue'
import { useToast } from '@/composables/useToast'
import type { LibraryTrack } from '@/api/types'
import { escapeRegex } from '@/utils/sanitize'
import { foldText } from '@/utils/searchText'
import { playFailureToast } from '@/utils/playFailure'
import { usePlayer } from '@/composables/usePlayer'
import { useCombobox } from '@/composables/useCombobox'
import { formatServiceName, parseServiceAndPhase } from '@/composables/useGlobalTasks'
import { usePaletteCommandRunner } from '@/composables/usePaletteCommandRunner'
import { ALL_NAV_ITEMS } from '@/components/shell/navigation'
import { SETTINGS_CATEGORIES } from '@/views/settings/settingsCategories'
import { AppBadge, AppIcon, BaseModal, EmptyState } from '@/components/ui'
import { ICONS } from '@/design/icons'

const props = withDefaults(
  defineProps<{
    modelValue?: boolean
  }>(),
  {
    modelValue: undefined,
  }
)

const emit = defineEmits<{
  (e: 'update:modelValue', value: boolean): void
  (e: 'close'): void
  (e: 'action', action: any): void
}>()

const router = useRouter()
const toast = useToast()
const player = usePlayer()
const commandRunner = usePaletteCommandRunner()

// State
const internalOpen = ref(false)
const isOpen = computed({
  get: () => (props.modelValue !== undefined ? props.modelValue : internalOpen.value),
  set: (val: boolean) => {
    const wasOpen = props.modelValue !== undefined ? props.modelValue : internalOpen.value
    internalOpen.value = val
    emit('update:modelValue', val)
    if (!val && wasOpen) {
      emit('close')
    }
  },
})

const query = ref('')
const selectedIndex = ref(0)
const searchInput = ref<HTMLInputElement | null>(null)
const recentSearches = ref<string[]>([])
const tracks = ref<LibraryTrack[]>([])
const isSearching = ref(false)
let searchDebounceTimer: ReturnType<typeof setTimeout> | null = null
let latestSearchId = 0

// FE-12: real pagination for the track results. The palette renders one page
// and "Show N more tracks..." reveals the next page on click (also expanded
// automatically when keyboard navigation moves past the last visible track).
const TRACKS_PAGE_SIZE = 5
const visibleTrackCount = ref(TRACKS_PAGE_SIZE)

// Placeholder with context hint
const placeholder = computed(() => {
  if (query.value.startsWith('/')) return 'Search actions...'
  if (query.value.startsWith('>')) return 'Search settings...'
  if (query.value.startsWith('@')) return 'Search artists...'
  if (query.value.startsWith('#')) return 'Search tags/genres...'
  return 'Search tracks, settings, or type a command...'
})

// Search tracks from database with debounce
// The rows belong to `tracksQuery`. While it differs from what is typed (the
// debounce or the request is pending) none of them can be played or opened.
const tracksQuery = ref('')

function setTracks(rows: LibraryTrack[], forQuery: string) {
  tracks.value = rows
  tracksQuery.value = forQuery
}

function tracksArePending(): boolean {
  const typed = query.value
  return !!typed.trim() && !typed.startsWith('/') && !typed.startsWith('>') && typed !== tracksQuery.value
}

// A newer query with nothing to ask for also ends the previous request's
// «Searching…»: that request is obsolete and will not clear it.
function finishWithNoTracks(forQuery: string, searchId: number) {
  if (searchId !== latestSearchId) return
  setTracks([], forQuery)
  isSearching.value = false
}

async function performSearch(searchQuery: string, searchId = ++latestSearchId) {
  if (!searchQuery.trim() || searchQuery.startsWith('/') || searchQuery.startsWith('>')) {
    finishWithNoTracks(searchQuery, searchId)
    return
  }

  // X-07: «@» searches artists, «#» genres.
  const scope = searchQuery.startsWith('@') ? 'artist' : searchQuery.startsWith('#') ? 'genre' : undefined
  // The backend tokenizes and prefix-matches the raw text, so «AC/DC» and
  // accented or non-Latin names reach the index as typed.
  const text = (scope ? searchQuery.slice(1) : searchQuery).trim()

  if (!text) {
    finishWithNoTracks(searchQuery, searchId)
    return
  }

  if (searchId === latestSearchId) isSearching.value = true
  try {
    const results = scope ? await searchTracks(text, undefined, undefined, scope) : await searchTracks(text)
    if (searchId === latestSearchId) setTracks(results.tracks, searchQuery)
  } catch (error) {
    if (searchId === latestSearchId) {
      console.error('Search failed:', error)
      setTracks([], searchQuery)
    }
  } finally {
    if (searchId === latestSearchId) isSearching.value = false
  }
}

interface PaletteAction {
  id: string
  kind: 'download-favorites' | 'sync' | 'clear-queue' | 'retry-failed' | 'fetch-lyrics' | 'export-library'
  name: string
  description: string
  icon: string
  service?: string
}

const connectedServices = ref<Array<{ id: string; label: string }>>([])

async function refreshConnectedServices() {
  try {
    const statuses = await getServiceStatuses()
    const seen = new Set<string>()
    const next: Array<{ id: string; label: string }> = []
    for (const status of statuses) {
      if (!status?.connected) continue
      const { rootService, formattedName } = parseServiceAndPhase(status.name)
      if (!rootService || seen.has(rootService)) continue
      seen.add(rootService)
      next.push({
        id: rootService,
        label: formattedName || formatServiceName(rootService) || status.name,
      })
    }
    connectedServices.value = next
  } catch {
    // Keep existing service list if statuses cannot be queried
  }
}

const actions = computed<PaletteAction[]>(() => [
  {
    id: 'download-favorites',
    kind: 'download-favorites',
    name: 'Download all favorites',
    description: 'Download your favorited tracks',
    icon: ICONS.nav.downloads,
  },
  ...connectedServices.value.map((svc): PaletteAction => ({
    id: `sync:${svc.id}`,
    kind: 'sync',
    service: svc.id,
    name: `Sync ${svc.label}`,
    description: `Refresh your ${svc.label} library`,
    icon: ICONS.sync.sync,
  })),
  {
    id: 'clear-queue',
    kind: 'clear-queue',
    name: 'Clear download queue',
    description: 'Remove all pending downloads',
    icon: 'delete_sweep',
  },
  {
    id: 'retry-failed',
    kind: 'retry-failed',
    name: 'Retry failed downloads',
    description: 'Retry all failed downloads',
    icon: 'refresh',
  },
  {
    id: 'fetch-lyrics',
    kind: 'fetch-lyrics',
    name: 'Fetch lyrics for all tracks',
    description: 'Search and download lyrics',
    icon: ICONS.nav.lyrics,
  },
  {
    id: 'export-library',
    kind: 'export-library',
    name: 'Export library',
    description: 'Export your library to file',
    icon: ICONS.sync.importFile,
  },
])

const settings = SETTINGS_CATEGORIES.map((category) => ({
  id: category.id,
  name: category.name,
  path: `Settings → ${category.name}`,
  desc: category.desc,
  keywords: category.keywords,
  icon: category.icon,
  tab: category.id,
}))

const navigation = ALL_NAV_ITEMS.map((item) => ({
  id: item.to,
  name: `Go to ${item.label}`,
  label: item.label,
  route: item.to,
  icon: item.icon,
  shortcut: item.shortcut,
}))

// Fuzzy search helper
function fuzzyMatch(text: string, query: string): boolean {
  const lowerText = foldText(text)
  const lowerQuery = foldText(query)
  
  // Exact match
  if (lowerText.includes(lowerQuery)) return true
  
  // Fuzzy: all query chars appear in order
  let queryIdx = 0
  for (let i = 0; i < lowerText.length && queryIdx < lowerQuery.length; i++) {
    if (lowerText[i] === lowerQuery[queryIdx]) queryIdx++
  }
  return queryIdx === lowerQuery.length
}

// Filtered results - now uses tracks from database search
const filteredTracks = computed(() => {
  if (!query.value || query.value.startsWith('/') || query.value.startsWith('>')) return []
  // Tracks are already filtered by the database search
  return tracks.value.map(t => ({
    id: t.id,
    title: t.title,
    artist: t.artist_name || 'Unknown Artist',
    album: t.album_name || 'Unknown Album',
    service: t.services || '',
    quality: t.quality || '',
    coverUrl: t.cover_art_url || null,
    downloadStatus: t.download_status
  }))
})

const filteredActions = computed(() => {
  if (!query.value) return []
  let searchQuery = query.value
  if (searchQuery.startsWith('/')) searchQuery = searchQuery.slice(1)
  else if (searchQuery.startsWith('>') || searchQuery.startsWith('@') || searchQuery.startsWith('#')) return []
  return actions.value.filter(a => fuzzyMatch(a.name, searchQuery) || fuzzyMatch(a.description, searchQuery))
})

const filteredSettings = computed(() => {
  if (!query.value) return []
  let searchQuery = query.value
  if (searchQuery.startsWith('>')) searchQuery = searchQuery.slice(1)
  else if (searchQuery.startsWith('/') || searchQuery.startsWith('@') || searchQuery.startsWith('#')) return []
  return settings.filter(
    s =>
      fuzzyMatch(s.name, searchQuery) ||
      fuzzyMatch(s.path, searchQuery) ||
      fuzzyMatch(s.desc, searchQuery) ||
      s.keywords.some(k => fuzzyMatch(k, searchQuery)),
  )
})

const filteredNav = computed(() => {
  if (!query.value) return []
  if (query.value.startsWith('/') || query.value.startsWith('>') || query.value.startsWith('@') || query.value.startsWith('#')) return []
  return navigation.filter(n => fuzzyMatch(n.name, query.value) || fuzzyMatch(n.label, query.value))
})

const visibleTracks = computed(() => filteredTracks.value.slice(0, visibleTrackCount.value))

// Number of track entries that participate in the global selection indices.
const visibleTrackTotal = computed(() =>
  isSearching.value ? 0 : Math.min(filteredTracks.value.length, visibleTrackCount.value),
)

const hasResults = computed(() => {
  return filteredTracks.value.length > 0 ||
         filteredActions.value.length > 0 ||
         filteredSettings.value.length > 0 ||
         filteredNav.value.length > 0
})

const totalResults = computed(() => {
  if (!query.value) return recentSearches.value.length
  return visibleTrackTotal.value +
         filteredActions.value.length +
         filteredSettings.value.length +
         filteredNav.value.length
})

const activeOptionId = computed(() => (
  totalResults.value > 0 && selectedIndex.value >= 0 && selectedIndex.value < totalResults.value
    ? `palette-option-${selectedIndex.value}`
    : undefined
))

// FE-12: reveal the next page of track results.
function showMoreTracks() {
  visibleTrackCount.value += TRACKS_PAGE_SIZE
}

// Get global index for keyboard navigation
function getGlobalIndex(category: string, localIndex: number): number {
  let offset = 0
  if (category === 'tracks') return offset + localIndex
  offset += visibleTrackTotal.value
  if (category === 'actions') return offset + localIndex
  offset += filteredActions.value.length
  if (category === 'settings') return offset + localIndex
  offset += filteredSettings.value.length
  if (category === 'nav') return offset + localIndex
  return localIndex
}

// Split text into highlighted segments without v-html.
function highlightSegments(text: string): Array<{ text: string; hit: boolean }> {
  const cleanQuery = query.value.replace(/^[/>@#]/, '').trim()
  if (!cleanQuery) return [{ text, hit: false }]
  const regex = new RegExp(`(${escapeRegex(cleanQuery)})`, 'gi')
  const parts = text.split(regex).filter(Boolean)
  const lowerQuery = cleanQuery.toLowerCase()
  return parts.map((part) => ({
    text: part,
    hit: part.toLowerCase() === lowerQuery,
  }))
}

const combobox = useCombobox({
  count: totalResults,
  expanded: () => isOpen.value && totalResults.value > 0,
  activeIndex: selectedIndex,
  idPrefix: 'command-palette',
  loop: true,
  onBeforeMoveDown: (prev) => {
    // FE-12: moving down from the last visible track reveals the next
    // page, so keyboard navigation can reach every result.
    if (
      !isSearching.value &&
      filteredTracks.value.length > visibleTrackCount.value &&
      prev === visibleTrackTotal.value - 1
    ) {
      visibleTrackCount.value += TRACKS_PAGE_SIZE
    }
  },
  onEscape: () => close(),
})

// Keyboard handler
function handleKeydown(event: KeyboardEvent) {
  // X-68: Tab is left to the modal's focus trap, so the palette's buttons
  // are reachable; results are walked with the arrows.
  if (combobox.onKeydown(event)) return
  if (event.key === 'Enter') {
    event.preventDefault()
    executeSelected(event.shiftKey)
  }
}

// Execute selected result
function executeSelected(showTrackInLibrary = false) {
  if (!query.value && recentSearches.value.length > 0) {
    selectRecent(recentSearches.value[selectedIndex.value])
    return
  }
  
  // Enter on a list from an earlier query searches now instead of using it.
  if (tracksArePending()) {
    if (searchDebounceTimer) {
      clearTimeout(searchDebounceTimer)
      searchDebounceTimer = null
      void performSearch(query.value)
    }
    return
  }

  let idx = selectedIndex.value

  // Tracks
  const trackCount = visibleTrackTotal.value
  if (idx < trackCount) {
    if (showTrackInLibrary) showInLibrary(filteredTracks.value[idx])
    else void selectTrack(filteredTracks.value[idx])
    return
  }
  idx -= trackCount
  
  // Actions
  if (idx < filteredActions.value.length) {
    executeAction(filteredActions.value[idx])
    return
  }
  idx -= filteredActions.value.length
  
  // Settings
  if (idx < filteredSettings.value.length) {
    openSetting(filteredSettings.value[idx])
    return
  }
  idx -= filteredSettings.value.length
  
  // Navigation
  if (idx < filteredNav.value.length) {
    navigate(filteredNav.value[idx])
    return
  }
}

// Result handlers
// C-45b: the same primary action as the search modal (play), with
// «Show in Library» as the secondary one.
async function selectTrack(track: any) {
  if (tracksArePending()) return
  addToRecent(track.title)
  close()
  try {
    await player.play({
      id: track.id,
      title: track.title,
      artist: track.artist,
      album: track.album,
      coverUrl: track.coverUrl,
    })
  } catch (error) {
    const downloaded = track.downloadStatus ? track.downloadStatus === 'downloaded' : undefined
    const { title, detail } = playFailureToast(track.title, error, downloaded)
    toast.error(title, detail)
  }
}

function showInLibrary(track: any) {
  if (tracksArePending()) return
  addToRecent(track.title)
  close()
  player.closeFullscreen()
  router.push({ path: '/library', query: { track: track.id } })
}

function executeAction(action: PaletteAction) {
  addToRecent(action.name)
  close()
  emit('action', action)
  void runAction(action)
}

async function runAction(action: PaletteAction) {
  try {
    switch (action.kind) {
      case 'download-favorites':
        await commandRunner.runDownloadFavorites()
        return
      case 'sync':
        if (action.service) {
          await commandRunner.runServiceSync(action.service)
        }
        return
      case 'clear-queue': {
        const confirmed = await toast.confirm('Clear the whole download queue?', {
          title: 'Clear download queue',
          message: 'Pending and in-progress downloads will be removed. This cannot be undone.',
          variant: 'danger',
          confirmLabel: 'Clear queue'
        })
        if (!confirmed) return
        const removed = await clearQueue()
        if (removed === 0) toast.info('Queue already empty', 'There was nothing to clear.')
        else toast.success('Download queue cleared', `${removed} item(s) removed.`)
        return
      }
      case 'retry-failed': {
        const retried = await retryAllFailed()
        if (retried === 0) toast.info('Nothing to retry', 'No failed download needs to be queued again.')
        else toast.success('Failed downloads queued again', `${retried} item(s) queued.`)
        return
      }
      case 'fetch-lyrics':
        await commandRunner.runBatchFetchLyrics()
        return
      case 'export-library':
        await commandRunner.runExportLibrary()
        return
      default:
        toast.warning('That action is not wired up yet', action.name)
    }
  } catch (err: any) {
    toast.error(`Failed to run "${action.name}"`, err?.message || String(err))
  }
}

function openSetting(setting: any) {
  addToRecent(setting.name)
  close()
  // Item 47: navigate to the specific sub-tab via the query; SettingsView
  // reads `tab` on mount and with a watcher while it is open.
  player.closeFullscreen()
  router.push({ path: '/settings', query: { tab: setting.tab || 'general' } })
}

function navigate(nav: any) {
  close()
  player.closeFullscreen()
  router.push(nav.route)
}

function selectRecent(item: string) {
  query.value = item
}

// Recent searches
function addToRecent(item: string) {
  const idx = recentSearches.value.indexOf(item)
  if (idx !== -1) recentSearches.value.splice(idx, 1)
  recentSearches.value.unshift(item)
  if (recentSearches.value.length > 5) recentSearches.value.pop()
  localStorage.setItem('syncify_recent_searches', JSON.stringify(recentSearches.value))
}

function clearRecent() {
  recentSearches.value = []
  localStorage.removeItem('syncify_recent_searches')
}

// Control methods
function open() {
  isOpen.value = true
  query.value = ''
  selectedIndex.value = 0
  visibleTrackCount.value = TRACKS_PAGE_SIZE
  void refreshConnectedServices()
  nextTick(() => {
    searchInput.value?.focus()
  })
}

function close() {
  isOpen.value = false
  query.value = ''
}

function clearQuery() {
  query.value = ''
  searchInput.value?.focus()
}

// Watch isOpen to reset state and focus input on open
watch(isOpen, (newVal) => {
  if (newVal) {
    query.value = ''
    selectedIndex.value = 0
    visibleTrackCount.value = TRACKS_PAGE_SIZE
    void refreshConnectedServices()
    nextTick(() => {
      searchInput.value?.focus()
    })
  } else {
    query.value = ''
  }
})

// Reset selection on query change and perform search
watch(query, (newQuery) => {
  selectedIndex.value = 0
  visibleTrackCount.value = TRACKS_PAGE_SIZE
  const searchId = ++latestSearchId

  // Debounce database search
  if (searchDebounceTimer) {
    clearTimeout(searchDebounceTimer)
  }
  searchDebounceTimer = setTimeout(() => {
    searchDebounceTimer = null
    performSearch(newQuery, searchId)
  }, 200) // 200ms debounce
})

// Global keyboard listener for Ctrl+K
function handleGlobalKeydown(event: KeyboardEvent) {
  if ((event.ctrlKey || event.metaKey) && event.key === 'k') {
    event.preventDefault()
    if (isOpen.value) {
      close()
    } else {
      open()
    }
  }
}

onMounted(() => {
  document.addEventListener('keydown', handleGlobalKeydown)
  void refreshConnectedServices()
  const stored = localStorage.getItem('syncify_recent_searches')
  if (stored) {
    try {
      recentSearches.value = JSON.parse(stored)
    } catch {}
  }
})

onUnmounted(() => {
  latestSearchId++
  document.removeEventListener('keydown', handleGlobalKeydown)
  if (searchDebounceTimer) {
    clearTimeout(searchDebounceTimer)
  }
})

// Expose for external use
defineExpose({ open, close, isOpen })
</script>

<style scoped>
/* Result category spacing */
.result-category:not(:last-child) {
  border-bottom: 1px solid var(--border);
  padding-bottom: var(--space-2);
  margin-bottom: var(--space-2);
}
</style>
