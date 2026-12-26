<template>
  <!-- Cabecera del marco (Stitch «Estructura Base», Tinta): marca, atrás /
       adelante, miga de pan de la sección, búsqueda global y avisos. 64px,
       ancho completo; la barra de progreso global va justo debajo (App.vue). -->
  <header
    class="h-16 w-full bg-shell border-b border-line flex items-center justify-between gap-4 px-4 md:px-6 shrink-0 z-30 relative select-none"
    data-tauri-drag-region
    data-testid="app-header"
  >
    <div class="flex items-center gap-3 min-w-0 flex-1">
      <!-- Ventana estrecha: la barra lateral es un panel superpuesto y este es
           su botón. En escritorio el plegado vive en la propia barra lateral. -->
      <button
        v-if="overlay"
        type="button"
        data-testid="nav-drawer-toggle"
        :aria-label="navOpen ? 'Close menu' : 'Open menu'"
        :aria-expanded="navOpen"
        aria-controls="app-nav-drawer"
        class="target-min w-9 h-9 -ml-1 rounded-lg flex items-center justify-center text-ink-2 hover:bg-surface hover:text-ink transition-colors"
        @click="emit('toggle-nav')"
      >
        <span class="material-symbols-outlined">menu</span>
      </button>

      <router-link to="/dashboard" class="flex items-center gap-2 shrink-0" aria-label="Syncify, go to Dashboard">
        <BrandMark :size="28" />
      </router-link>

      <span class="h-5 w-px bg-line hidden md:block shrink-0"></span>

      <div class="hidden md:flex items-center gap-1 shrink-0" role="group" aria-label="History">
        <button
          type="button"
          data-testid="header-nav-back"
          class="target-min w-8 h-8 rounded-md flex items-center justify-center text-ink-2 hover:bg-surface hover:text-ink disabled:opacity-35 disabled:pointer-events-none transition-colors"
          :disabled="!canGoBack"
          aria-label="Back"
          title="Back"
          @click="goBack"
        >
          <span class="material-symbols-outlined text-[20px]">chevron_left</span>
        </button>
        <button
          type="button"
          data-testid="header-nav-forward"
          class="target-min w-8 h-8 rounded-md flex items-center justify-center text-ink-2 hover:bg-surface hover:text-ink disabled:opacity-35 disabled:pointer-events-none transition-colors"
          :disabled="!canGoForward"
          aria-label="Forward"
          title="Forward"
          @click="goForward"
        >
          <span class="material-symbols-outlined text-[20px]">chevron_right</span>
        </button>
      </div>

      <nav
        v-if="crumbs.length"
        aria-label="Breadcrumb"
        class="hidden sm:flex items-center gap-1 min-w-0 text-[13px]"
        data-testid="header-breadcrumb"
      >
        <template v-for="(crumb, index) in crumbs" :key="`${index}-${crumb.label}`">
          <span v-if="index > 0" class="material-symbols-outlined text-[14px] text-ink-2 shrink-0" aria-hidden="true">chevron_right</span>
          <span
            v-if="index === crumbs.length - 1"
            aria-current="page"
            class="px-2 py-0.5 rounded-md bg-accent-soft text-ink font-semibold truncate"
          >{{ crumb.label }}</span>
          <button
            v-else-if="crumb.to"
            type="button"
            class="px-2 py-0.5 rounded-md text-ink-2 hover:bg-surface hover:text-ink transition-colors truncate"
            @click="router?.push(crumb.to)"
          >{{ crumb.label }}</button>
          <span v-else class="px-2 py-0.5 text-ink-2 truncate">{{ crumb.label }}</span>
        </template>
      </nav>
    </div>

    <div class="flex items-center gap-2 shrink-0">
      <!-- Búsqueda global: abre el buscador (biblioteca y proveedores), igual
           que Ctrl/⌘+F. Tiene forma de campo para que se lea como búsqueda. -->
      <button
        type="button"
        data-tour="search"
        data-testid="header-search"
        class="flex items-center gap-2 h-9 md:w-64 lg:w-80 xl:w-96 px-3 md:pl-3 md:pr-2 rounded-lg bg-surface border border-line hover:border-line-strong text-ink-2 hover:text-ink transition-colors"
        aria-label="Search"
        aria-keyshortcuts="Control+F Meta+F"
        @click="emit('open-search')"
      >
        <span class="material-symbols-outlined text-[20px]">search</span>
        <span class="hidden md:inline flex-1 text-left text-[13px] text-ink-2 truncate">Search tracks, artists, albums…</span>
        <kbd class="hidden md:inline px-2 py-0.5 rounded bg-base border border-line text-[11px] text-ink-2">{{ searchHint }}</kbd>
      </button>

      <!-- Spacing density toggle (Cozy / Compact) -->
      <div
        class="hidden md:inline-flex items-center bg-surface border border-line rounded-lg p-0.5 shrink-0"
        role="group"
        aria-label="Spacing density"
        data-testid="header-density-toggle"
      >
        <button
          type="button"
          data-testid="density-cozy"
          class="target-min min-h-8 px-2.5 rounded-md text-xs font-medium whitespace-nowrap transition-colors"
          :class="density === 'cozy' ? 'bg-accent-soft text-accent-ink' : 'text-ink-2 hover:text-ink'"
          :aria-pressed="density === 'cozy'"
          @click="setDensity('cozy')"
        >Cozy</button>
        <button
          type="button"
          data-testid="density-compact"
          class="target-min min-h-8 px-2.5 rounded-md text-xs font-medium whitespace-nowrap transition-colors"
          :class="density === 'compact' ? 'bg-accent-soft text-accent-ink' : 'text-ink-2 hover:text-ink'"
          :aria-pressed="density === 'compact'"
          @click="setDensity('compact')"
        >Compact</button>
      </div>

      <div class="relative">
        <button
          ref="notificationTrigger"
          type="button"
          class="target-min notification-button notification-bell-btn relative w-9 h-9 rounded-lg flex items-center justify-center text-ink-2 hover:bg-surface hover:text-ink transition-colors"
          title="Notifications"
          aria-label="Notifications"
          :aria-expanded="showNotifications"
          @click="showNotifications = !showNotifications"
        >
          <span class="material-symbols-outlined">notifications</span>
          <span
            v-if="unreadCount > 0"
            class="notification-badge absolute -top-0.5 -right-0.5 min-w-[18px] h-[18px] bg-error rounded-full text-[10px] font-bold flex items-center justify-center text-on-accent px-1"
          >
            {{ unreadCount > 99 ? '99+' : unreadCount }}
          </span>
        </button>

        <Transition name="dropdown">
          <div
            v-if="showNotifications"
            class="notification-dropdown absolute top-full right-0 mt-2 w-96 max-w-[calc(100vw-2rem)] bg-surface rounded-xl shadow-2xl border border-line overflow-hidden z-50"
          >
            <div class="px-4 py-3 border-b border-line flex items-center justify-between">
              <h4 class="font-semibold text-ink text-sm">Notifications</h4>
              <div class="flex gap-1">
                <button
                  type="button"
                  :class="[
                    'px-3 py-1 rounded-lg text-xs font-medium transition-colors',
                    historyFilter === 'all' ? 'bg-accent-soft text-ink' : 'text-ink-2 hover:bg-elevated',
                  ]"
                  :aria-pressed="historyFilter === 'all'"
                  @click="historyFilter = 'all'"
                >
                  All
                </button>
                <button
                  type="button"
                  :class="[
                    'px-3 py-1 rounded-lg text-xs font-medium transition-colors',
                    historyFilter === 'unread' ? 'bg-accent-soft text-ink' : 'text-ink-2 hover:bg-elevated',
                  ]"
                  :aria-pressed="historyFilter === 'unread'"
                  @click="historyFilter = 'unread'"
                >
                  Unread
                </button>
              </div>
            </div>

            <div class="max-h-80 overflow-y-auto custom-scrollbar">
              <div v-if="filteredNotifications.length === 0" class="p-6 text-center">
                <span class="material-symbols-outlined text-3xl text-ink-3 mb-1 block">notifications_off</span>
                <p class="text-xs text-ink-2">No notifications</p>
              </div>

              <div
                v-for="notification in filteredNotifications"
                :key="notification.id"
                :class="[
                  'px-4 py-3 border-b border-line hover:bg-elevated transition-colors cursor-pointer',
                  !notification.read && 'bg-accent-soft',
                ]"
                @click="notification.actionLabel ? runHistoryAction(notification.id) : markAsRead(notification.id)"
              >
                <div class="flex items-start gap-3">
                  <div
                    :class="[
                      'w-7 h-7 rounded-lg flex items-center justify-center shrink-0 mt-0.5',
                      notification.type === 'success' ? 'bg-ok/20 text-ok'
                        : notification.type === 'error' ? 'bg-error/20 text-error'
                        : notification.type === 'warning' ? 'bg-warn/20 text-warn'
                        : 'bg-info/20 text-info',
                    ]"
                  >
                    <span class="material-symbols-outlined text-[16px]">
                      {{ notification.type === 'success' ? 'check_circle'
                        : notification.type === 'error' ? 'error'
                        : notification.type === 'warning' ? 'warning' : 'info' }}
                    </span>
                  </div>
                  <div class="flex-1 min-w-0">
                    <p class="text-xs text-ink font-medium truncate">{{ notification.title }}</p>
                    <p v-if="notification.description" class="text-[11px] text-ink-2 mt-0.5 line-clamp-2">{{ notification.description }}</p>
                    <p class="text-[10px] text-ink-2 mt-0.5">{{ notification.timestamp }}</p>
                  </div>
                  <div v-if="!notification.read" class="w-1.5 h-1.5 bg-accent rounded-full shrink-0 mt-2"></div>
                </div>
              </div>
            </div>

            <div class="px-4 py-3 border-t border-line flex items-center justify-between text-xs">
              <button type="button" class="text-ink-2 hover:text-ink" @click="clearAllHistory">
                Clear All
              </button>
              <button type="button" class="text-accent hover:underline" @click="markAllAsRead">
                Mark all as read
              </button>
            </div>
          </div>
        </Transition>
      </div>
    </div>
  </header>
</template>

<script setup lang="ts">
import BrandMark from '@/components/ui/BrandMark.vue'
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { useToast } from '../../composables/useToast'
import { useDensity } from '@/composables/useDensity'
import { useEscapeLayer } from '@/composables/useEscapeLayer'
import { breadcrumbFor } from './navigation'

defineProps<{
  overlay: boolean
  navOpen: boolean
}>()

// X-78: the shortcut hint names the key of this system.
const searchHint = /Mac|iPhone|iPad/.test(navigator.userAgent) ? '⌘F' : 'Ctrl+F'

const emit = defineEmits<{
  (e: 'toggle-nav'): void
  (e: 'open-search'): void
}>()

// `route`/`router` faltan cuando el marco se monta sin router (tests del shell).
const route = useRoute()
const router = useRouter()
const routePath = computed(() => route?.path ?? '')
const crumbs = computed(() => breadcrumbFor(routePath.value))

// vue-router guarda en `history.state` si hay entrada anterior/siguiente.
const historyState = ref<{ back?: unknown; forward?: unknown } | null>(readHistoryState())
function readHistoryState() {
  try {
    return (window.history.state as { back?: unknown; forward?: unknown } | null) ?? null
  } catch {
    return null
  }
}
watch(() => route?.fullPath, () => { historyState.value = readHistoryState() })
const canGoBack = computed(() => !!historyState.value?.back)
const canGoForward = computed(() => !!historyState.value?.forward)
function goBack() { router?.back() }
function goForward() { router?.forward() }

const toast = useToast()
const { density, setDensity } = useDensity()
const { unreadCount, history: notificationHistory, markAsRead, markAllAsRead, clearAllHistory, runHistoryAction } = toast
const showNotifications = ref(false)
const historyFilter = ref<'all' | 'unread'>('all')
const filteredNotifications = computed(() =>
  historyFilter.value === 'unread'
    ? notificationHistory.value.filter((n) => !n.read)
    : notificationHistory.value,
)

function handleOutsideClick(e: MouseEvent) {
  const target = e.target as HTMLElement
  if (!target.closest('.notification-dropdown') && !target.closest('.notification-button')) {
    showNotifications.value = false
  }
}

// X-68: Escape closes the notifications panel. Focus goes back to the bell only
// if closing would drop it; a keyboard user who moved elsewhere stays there.
const notificationTrigger = ref<HTMLButtonElement | null>(null)
useEscapeLayer(() => showNotifications.value, () => {
  const focused = document.activeElement
  showNotifications.value = false
  if (focused === document.body || focused?.closest('.notification-dropdown')) {
    notificationTrigger.value?.focus()
  }
})

onMounted(() => {
  document.addEventListener('click', handleOutsideClick)
})
onUnmounted(() => {
  document.removeEventListener('click', handleOutsideClick)
})
</script>
