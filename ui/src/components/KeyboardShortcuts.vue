<template>
  <div class="keyboard-shortcuts-system">
    <!-- Keyboard Shortcuts Help Modal -->
    <BaseModal
      v-model:open="showHelpModal"
      class="shortcuts-modal"
      title="Keyboard Shortcuts"
      :icon="ICONS.settings.shortcuts"
      size="lg"
      close-label="Close keyboard shortcuts"
    >
      <!-- Search -->
      <div class="print-hidden relative">
        <AppIcon :name="ICONS.library.search" size="md" class="absolute left-3 top-1/2 -translate-y-1/2 text-ink-3" />
        <input
          v-model="searchQuery"
          type="text"
          placeholder="Search shortcuts..."
          aria-label="Search shortcuts"
          class="shortcut-search form-field pl-10"
          @keydown.escape.stop="searchQuery = ''"
        >
      </div>

      <!-- Single-key shortcuts toggle (WCAG 2.2 SC 2.1.4) -->
      <div class="print-hidden mt-3 px-3 py-2 rounded-lg bg-elevated/60 border border-line">
        <BaseToggle
          title="Enable single-key shortcuts"
          subtitle="Turn off to prevent accidental single-key triggers. Modifier shortcuts (Ctrl+…) remain active."
          :checked="singleKeyShortcutsEnabled"
          test-id="modal-single-key-shortcuts-toggle"
          @click="toggleSingleKeyShortcuts()"
        />
        <p
          v-if="!singleKeyShortcutsEnabled"
          role="status"
          data-testid="single-key-disabled-notice"
          class="mt-1 text-xs text-ink-2"
        >
          Single-key shortcuts are currently disabled. Modifier shortcuts such as Ctrl+/ and Ctrl+K remain active.
        </p>
      </div>

      <!-- Shortcuts List -->
      <div class="shortcuts-list mt-4">
        <div v-for="section in filteredSections" :key="section.name" class="shortcut-section mb-6 last:mb-0">
          <!-- Section Header -->
          <button 
            @click="toggleSection(section.name)"
            class="w-full flex items-center justify-between py-2 group"
          >
            <h3 class="text-sm font-semibold text-ink-2 uppercase tracking-wide">{{ section.name }}</h3>
            <AppIcon :name="ICONS.nav.expand" size="md" class="text-ink-3 transition-transform" :class="{ 'rotate-180': !collapsedSections.includes(section.name) }" />
          </button>
          
          <!-- Section Content -->
          <Transition name="accordion">
            <div v-if="!collapsedSections.includes(section.name)" class="space-y-1 mt-2">
              <div 
                v-for="shortcut in section.shortcuts" 
                :key="`${shortcut.action}:${shortcut.keys.join('+')}`"
                class="shortcut-row flex items-center justify-between py-2.5 px-3 rounded-lg hover:bg-elevated transition-colors"
                :class="{ 'opacity-50 shortcut-row--disabled': isShortcutDisabled(shortcut) }"
                :data-shortcut-disabled="isShortcutDisabled(shortcut) ? 'true' : undefined"
              >
                <span class="text-sm text-ink-2 flex items-center gap-2">
                  <span>
                    <template v-for="(seg, segIdx) in highlightSegments(shortcut.action)" :key="segIdx">
                      <mark v-if="seg.match" class="rounded bg-accent-soft px-0.5 text-accent-ink">{{ seg.text }}</mark>
                      <template v-else>{{ seg.text }}</template>
                    </template>
                  </span>
                  <span
                    v-if="isShortcutDisabled(shortcut)"
                    data-testid="shortcut-disabled-label"
                    class="inline-flex items-center rounded px-2 py-0.5 text-[11px] font-medium bg-elevated text-ink-3 border border-line"
                  >
                    Disabled
                  </span>
                </span>
                <div class="flex items-center gap-1">
                  <template v-for="(key, index) in shortcut.keys" :key="index">
                    <span v-if="index > 0" class="text-ink-3 text-xs">+</span>
                    <kbd class="keyboard-key">{{ key }}</kbd>
                  </template>
                </div>
              </div>
            </div>
          </Transition>
        </div>
        
        <!-- No Results -->
        <EmptyState
          v-if="filteredSections.length === 0"
          kind="filtered"
          compact
          :icon="ICONS.library.noResults"
          title="No shortcuts found"
          :hint="`Nothing matches &quot;${searchQuery}&quot;.`"
        />
      </div>

      <template #footer>
        <!-- FE-12: real print support for the cheat sheet. The
             "Customize Shortcuts" button was removed: the shortcut
             registry has no rebinding support, so the button was dead. -->
        <button type="button" class="btn btn--ghost" @click="printCheatSheet">
          <AppIcon :name="ICONS.action.print" size="sm" />
          Print Cheat Sheet
        </button>
      </template>
    </BaseModal>

    <!-- First-time hint (shows once) -->
    <Transition name="fade">
      <div 
        v-if="showFirstTimeHint && !hasSeenHint"
        class="fixed right-6 z-50 bg-accent text-on-accent px-4 py-3 rounded-xl shadow-xl max-w-xs"
        style="bottom: calc(var(--status-bar-h, 48px) + 16px)"
      >
        <button type="button" aria-label="Dismiss keyboard shortcuts hint" @click="dismissHint" class="absolute -top-2 -right-2 h-8 w-8 bg-surface text-ink-2 rounded-full shadow flex items-center justify-center hover:bg-elevated">
          <span class="material-symbols-outlined text-[14px]">close</span>
        </button>
        <p class="text-sm font-medium mb-1">Pro tip</p>
        <p class="text-xs text-on-accent">Press <kbd class="keyboard-key keyboard-key-sm">?</kbd> anytime to see all keyboard shortcuts</p>
        <div class="absolute -bottom-2 right-8 w-4 h-4 bg-accent transform rotate-45"></div>
      </div>
    </Transition>
  </div>
</template>

<script setup lang="ts">
import { matchesQuery } from '@/utils/searchText'
import { ref, computed, onMounted, onUnmounted } from 'vue'
import { useRouter } from 'vue-router'
import BaseModal from '@/components/ui/BaseModal.vue'
import BaseToggle from '@/components/settings/BaseToggle.vue'
import AppIcon from '@/components/ui/AppIcon.vue'
import EmptyState from '@/components/ui/EmptyState.vue'
import { ICONS } from '@/design/icons'
import { ALL_NAV_ITEMS } from '@/components/shell/navigation'
import { escapeRegExp, highlightMatch as safeHighlightMatch } from '@/utils/sanitize'
import {
  useKeyboardShortcuts,
  registerShortcut,
  formatKeys,
  isSingleCharacterShortcut,
  PLAYBACK_SHORTCUTS,
} from '@/composables/useKeyboardShortcuts'

const router = useRouter()

// Composable integration
const {
  showShortcutsHelp,
  openShortcutsHelp,
  closeShortcutsHelp,
  toggleShortcutsHelp,
  singleKeyShortcutsEnabled,
  toggleSingleKeyShortcuts,
} = useKeyboardShortcuts()

// Two-way reactive connection with showShortcutsHelp
const showHelpModal = computed({
  get: () => showShortcutsHelp.value,
  set: (val: boolean) => {
    showShortcutsHelp.value = val
  }
})

const searchQuery = ref('')
const collapsedSections = ref<string[]>([])
const showFirstTimeHint = ref(true)
const hasSeenHint = ref(false)

// Shortcut definitions. Single source of truth: every entry is registered as a
// real key binding AND listed in the sheet, so the help can no longer advertise
// a combination that nobody handles (audit 8).
//
// `external: true` marks a documented shortcut handled by someone else (App,
// the playback registry, Library, Lyrics): it is listed but not registered
// here, because this component's document listener runs before App's and its
// preventDefault() would make the owner bail out on `event.defaultPrevented`.
interface ShortcutDef {
  section: string
  action: string
  keys: string[]
  combo: string
  external?: boolean
  ignoreWhenTyping?: boolean
  ignoreOnControls?: boolean
  when?: () => boolean
  run: () => void
}

function externalShortcut(section: string, action: string, combo: string): ShortcutDef {
  return { section, action, combo, keys: formatKeys(combo), external: true, run: () => {} }
}

const navShortcuts: ShortcutDef[] = ALL_NAV_ITEMS.map((item): ShortcutDef => ({
  section: 'Navigation',
  action: `Go to ${item.label}`,
  keys: formatKeys(item.shortcut),
  combo: item.shortcut,
  run: () => router.push(item.to),
}))

const shortcutDefs: ShortcutDef[] = [
  {
    section: 'Global',
    action: 'Show keyboard shortcuts',
    keys: ['?'],
    combo: '?',
    ignoreOnControls: true,
    run: () => openShortcutsHelp()
  },
  {
    section: 'Global',
    action: 'Open command palette',
    keys: ['Ctrl', 'K'],
    combo: 'Ctrl+K',
    external: true,
    run: () => {}
  },
  {
    section: 'Global',
    action: 'Toggle this shortcuts sheet',
    keys: ['Ctrl', '/'],
    combo: 'Ctrl+/',
    run: () => toggleShortcutsHelp()
  },
  {
    section: 'Global',
    action: 'Toggle this shortcuts sheet',
    keys: ['Ctrl', 'H'],
    combo: 'Ctrl+H',
    run: () => toggleShortcutsHelp()
  },
  {
    section: 'Global',
    action: 'Close this sheet',
    keys: ['Escape'],
    combo: 'Escape',
    when: () => showShortcutsHelp.value,
    run: () => closeShortcutsHelp()
  },
  {
    section: 'Global',
    action: 'Reload the app window',
    keys: ['Ctrl', 'R'],
    combo: 'Ctrl+R',
    ignoreWhenTyping: true,
    run: () => router.go(0)
  },
  ...navShortcuts,
  externalShortcut('Global', 'Search your library', 'Ctrl+F'),
  ...PLAYBACK_SHORTCUTS.map(entry => externalShortcut('Playback', entry.description, entry.keys)),
  externalShortcut('Library tracks', 'Download the selected tracks', 'D'),
  externalShortcut('Library tracks', 'Add the selected tracks to Downloads', 'Q'),
  externalShortcut('Library tracks', 'Play next', 'N'),
  externalShortcut('Library tracks', 'Add to or remove from favorites', 'F'),
  externalShortcut('Library tracks', 'Switch between list and grid', 'V'),
  externalShortcut('Lyrics editor', 'Save the lyrics', 'Ctrl+S')
]

interface ListedShortcut {
  action: string
  keys: string[]
  combo: string
  isSingleKey: boolean
}

const shortcutSections = computed(() => {
  const sections: Array<{ name: string; shortcuts: ListedShortcut[] }> = []
  for (const def of shortcutDefs) {
    let section = sections.find(s => s.name === def.section)
    if (!section) {
      section = { name: def.section, shortcuts: [] }
      sections.push(section)
    }
    section.shortcuts.push({
      action: def.action,
      keys: def.keys,
      combo: def.combo,
      isSingleKey: isSingleCharacterShortcut(def.combo),
    })
  }
  return sections
})

function isShortcutDisabled(shortcut: ListedShortcut): boolean {
  return !singleKeyShortcutsEnabled.value && shortcut.isSingleKey
}

// Computed
const filteredSections = computed(() => {
  if (!searchQuery.value.trim()) return shortcutSections.value
  
  return shortcutSections.value
    .map(section => ({
      ...section,
      shortcuts: section.shortcuts.filter(s => matchesQuery(searchQuery.value, s.action, s.keys.join(' ')))
    }))
    .filter(section => section.shortcuts.length > 0)
})

// Methods
function toggleSection(name: string) {
  const index = collapsedSections.value.indexOf(name)
  if (index === -1) {
    collapsedSections.value.push(name)
  } else {
    collapsedSections.value.splice(index, 1)
  }
}

function highlightSegments(text: string): Array<{ text: string; match: boolean }> {
  const query = searchQuery.value.trim()
  if (!query) return [{ text, match: false }]
  const regex = new RegExp(`(${escapeRegExp(query)})`, 'gi')
  return text
    .split(regex)
    .map((part, idx) => ({ text: part, match: idx % 2 === 1 }))
    .filter(seg => seg.text.length > 0)
}

function highlightMatch(text: string): string {
  return safeHighlightMatch(text, searchQuery.value)
}

// FE-12: print only the cheat sheet. The @media print rules below hide
// everything else and force a light, ink-friendly palette.
function printCheatSheet() {
  window.print()
}

function dismissHint() {
  showFirstTimeHint.value = false
  hasSeenHint.value = true
  if (typeof localStorage !== 'undefined' && localStorage && typeof localStorage.setItem === 'function') {
    localStorage.setItem('syncify_seen_shortcut_hint', 'true')
  }
}

// Register shortcuts using the composable
const unregisterShortcuts = shortcutDefs
  .filter(def => !def.external)
  .map(def => registerShortcut(def.combo, def.run, {
    description: def.action,
    when: def.when,
    ignoreWhenTyping: def.ignoreWhenTyping,
    ignoreOnControls: def.ignoreOnControls,
  }))
onUnmounted(() => unregisterShortcuts.forEach(unregister => unregister()))

onMounted(() => {
  hasSeenHint.value = typeof localStorage !== 'undefined' && localStorage && typeof localStorage.getItem === 'function'
    ? localStorage.getItem('syncify_seen_shortcut_hint') === 'true'
    : false
  
  // Show hint after delay on first visit
  if (!hasSeenHint.value) {
    setTimeout(() => {
      showFirstTimeHint.value = true
    }, 3000)
  }
})

// Expose for external control
defineExpose({
  show: () => openShortcutsHelp(),
  hide: () => closeShortcutsHelp(),
  toggle: () => toggleShortcutsHelp(),
  showHelpModal,
  showShortcutsHelp,
  highlightMatch,
  searchQuery,
})
</script>

<style scoped>
/* Accordion Transition */
.accordion-enter-active,
.accordion-leave-active {
  transition: all 0.2s ease;
  overflow: hidden;
}

.accordion-enter-from,
.accordion-leave-to {
  opacity: 0;
  max-height: 0;
}

.accordion-enter-to,
.accordion-leave-from {
  max-height: 500px;
}

/* Focus visible for accessibility */
:deep(.focus-visible) {
  outline: 2px solid var(--accent);
  outline-offset: 2px;
}

button:focus-visible,
input:focus-visible {
  outline: 2px solid var(--accent);
  outline-offset: 2px;
}
</style>

<!-- FE-12: print stylesheet for the cheat sheet. Not scoped on purpose: the
     modal is teleported to <body> and the rules must reach the whole page. -->
<style>
@media print {
  body * {
    visibility: hidden !important;
  }

  .shortcuts-modal,
  .shortcuts-modal * {
    visibility: visible !important;
  }

  .shortcuts-modal {
    position: static !important;
    inset: auto !important;
    background: #fff !important;
    padding: 0 !important;
    color: #111 !important;
  }

  .shortcuts-modal > div {
    max-height: none !important;
    max-width: none !important;
    box-shadow: none !important;
    background: #fff !important;
  }

  .shortcuts-modal .print-hidden,
  .shortcuts-modal .modal-close,
  .shortcuts-modal .modal-footer {
    display: none !important;
  }

  .shortcuts-modal .modal-body {
    overflow: visible !important;
    max-height: none !important;
  }

  /* Show every section, not just what fits the on-screen scroll area. */
  .shortcuts-modal .shortcuts-list {
    overflow: visible !important;
    max-height: none !important;
  }

  .shortcuts-modal .keyboard-key {
    background: #fff !important;
    border-color: #999 !important;
    box-shadow: none !important;
    color: #000 !important;
  }

  .shortcuts-modal h2,
  .shortcuts-modal h3,
  .shortcuts-modal span {
    color: #111 !important;
  }
}
</style>
