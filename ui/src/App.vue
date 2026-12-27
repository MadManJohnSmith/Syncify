<template>
  <!-- Splash Screen -->
  <Transition name="fade">
    <SplashScreen
      v-if="showSplash"
      :error="splashError"
      :status-text="splashStatusText"
      :progress="splashProgress"
      @complete="handleSplashComplete"
      @ready="handleSplashComplete"
      @retry="retryInitialization"
    />
  </Transition>

  <!-- Main App: marco Tinta (Stitch «Estructura Base de Aplicación»).
       Cabecera de ancho completo, barra de progreso global de 4px debajo,
       barra lateral agrupada a la izquierda y barra de estado fija abajo. -->
  <div class="bg-base text-ink font-display overflow-hidden h-screen w-full flex flex-col">
    <a
      href="#page-content"
      data-testid="skip-to-main"
      class="sr-only focus:not-sr-only focus:fixed focus:top-3 focus:left-3 focus:z-50 focus:px-4 focus:py-2 focus:rounded-lg focus:bg-accent focus:text-on-accent focus:font-semibold focus:text-sm focus:shadow-lg"
      @click.prevent="focusMainContent"
      @keydown.enter.prevent="focusMainContent"
    >
      Skip to main content
    </a>
    <AppHeader
      :overlay="sidebarOverlay"
      :nav-open="sidebarOpenOnMobile"
      @toggle-nav="toggleSidebarCollapsed"
      @open-search="openSearchModal"
    />

    <!-- Global progress bar (G-03, BP-02, BP-05): only user-started background
         processes paint it. Full width, 4px, right under the header. A click
         opens "Background Processes" in the status bar, where the detail of
         each process lives (G-04/BP-01). -->
    <button
      type="button"
      class="status-section relative h-1 w-full shrink-0 bg-shell overflow-hidden cursor-pointer z-30"
      data-testid="global-progress"
      :aria-label="gpLabel"
      :title="gpLabel"
      @click="openBackgroundProcesses"
    >
      <span
        v-if="gpHasActive && gpIndeterminate"
        class="absolute inset-y-0 left-0 bg-accent rounded-r-full animate-loading-bar"
        role="progressbar"
        aria-label="Background processes"
        data-testid="global-progress-indeterminate"
      ></span>
      <span
        v-else-if="gpHasActive"
        class="absolute inset-y-0 left-0 bg-accent rounded-r-full transition-[width] duration-300"
        role="progressbar"
        aria-label="Background processes"
        aria-valuemin="0"
        aria-valuemax="100"
        :aria-valuenow="gpProgress"
        :style="{ width: gpProgress + '%' }"
        data-testid="global-progress-bar"
      ></span>
    </button>

    <div class="flex flex-1 min-h-0 min-w-0 overflow-hidden">
    <!-- X-73: the narrow-window drawer closes on a tap outside. -->
    <button
      v-if="sidebarOverlay && sidebarOpenOnMobile && !showOnboarding"
      type="button"
      class="fixed inset-x-0 bottom-0 top-[68px] z-[170] bg-(--modal-backdrop)"
      aria-label="Close navigation"
      data-testid="nav-backdrop"
      @click="sidebarOpenOnMobile = false"
    ></button>
    <AppSidebar
      v-if="sidebarVisible"
      :collapsed="sidebarCollapsed"
      :overlay="sidebarOverlay"
      :route-path="routePath"
      :track="current"
      @toggle="toggleSidebarCollapsed"
      @open-player="openFullscreenPlayer"
    />
    <main class="flex-1 min-w-0 min-h-0 flex flex-col overflow-hidden relative">

      <!-- Page Content. SCROLL CONTRACT (wave 3, virtualization):
           this is NOT the scrolling element — it is `overflow-hidden` on
           purpose. Each view brings its own scroller (`LibraryView.vue:519`,
           `:685`, `:752`, `:802`; `MetadataView.vue:144`;
           `LyricsView.vue:181`), and that is where virtualization must
           hook in. What this container guarantees is that the view
           fills the height available between header and bottom bar without fighting
           the shell.

           UI-CORR-1 (Oct 10, 2026): `pb-8` reserved ONLY 32px, but the bottom
           bar grew to its real height (StatusBar.vue: `min-h-12` + `h-auto`)
           so the mini player would fit: the result was that the bar
           covered the player and the end of every view. Now the reserve is
           the MEASURED height of the bar, which StatusBar publishes in
           `--status-bar-h` on mount and on every resize; `48px` is the fallback
           minimum for the first frame and for jsdom. The `+ 8px` is the same
           visual cushion as before.
           `#page-content` + `data-testid="view-scroll-host"` are the stable
           anchor for computing heights, NOT each view's scroller. -->
      <div
        id="page-content"
        ref="pageContentRef"
        tabindex="-1"
        data-testid="view-scroll-host"
        class="flex-1 min-h-0 overflow-hidden relative"
        style="padding-bottom: calc(var(--status-bar-h, 48px) + 8px)"
      >
        <router-view v-slot="{ Component }">
          <!-- FE-PERF-01 (#49): KeepAlive ACOTADO, nunca global.
               El conjunto incluido es la lista fija KEEP_ALIVE_INCLUDE
               (ui/src/keepAliveViews.ts, con la justificación de cada vista)
               y `:max` fija el techo duro de instancias retenidas. Los
               nombres del include son `name`s de componente declarados con
               defineOptions en cada vista incluida (verificados por test).
               DECISIÓN de transición: `mode="out-in"` se MANTIENE también en
               las vistas cacheadas. Coste fijo (~2x150 ms de fade) a cambio
               de no solapar dos vistas de altura completa en el mismo
               contenedor flex durante el modo concurrente; el ahorro real lo
               da el cacheo (sin remontaje ni repetición de llamadas IPC), y
               la sonda de navegación mide ambos regímenes.
               El detalle de param por vista (AlbumDetail/ArtistDetail) queda
               excluido del include en keepAliveViews.ts. -->
          <transition :name="viewTransitionName" mode="out-in">
            <KeepAlive :include="KEEP_ALIVE_INCLUDE" :max="KEEP_ALIVE_MAX">
              <component :is="Component" />
            </KeepAlive>
          </transition>
        </router-view>
      </div>

      <!-- Status Bar -->
      <StatusBar v-if="!isPrototypeRoute" :overlay-active="showOnboarding" @open-nav="openMobileNav" />
    </main>
    </div>
    <!-- Global Components -->
    <ToastNotifications />
    <CommandPalette v-model="showCommandPalette" @close="showCommandPalette = false" />
    <SearchView
      v-if="showSearchModal"
      :initial-query="searchRequest?.query"
      :initial-tab="searchRequest?.tab"
      @close="closeSearchModal"
    />
    <KeyboardShortcuts @search="openSearchModal" @command-palette="showCommandPalette = true" />
    <OnboardingWizard
      v-if="showOnboarding"
      @complete="closeOnboarding"
      @skip="closeOnboarding"
    />
  </div>
</template>


<script setup lang="ts">
import { ref, computed, onMounted, onUnmounted, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'

// Global Components
import SplashScreen from './components/SplashScreen.vue'
import StatusBar from './components/StatusBar.vue'
import AppHeader from './components/shell/AppHeader.vue'
import AppSidebar from './components/shell/AppSidebar.vue'
import { OPEN_BACKGROUND_PROCESSES_EVENT } from './components/shell/navigation'
import ToastNotifications from './components/ToastNotifications.vue'
import CommandPalette from './components/CommandPalette.vue'
import KeyboardShortcuts from './components/KeyboardShortcuts.vue'
import SearchView from './views/SearchView.vue'
import OnboardingWizard from './components/OnboardingWizard.vue'
import { OPEN_SEARCH_EVENT, type OpenSearchRequest } from './utils/searchEvents'

// Composables & APIs
import { useGlobalTasks } from './composables/useGlobalTasks'
import { useToast } from './composables/useToast'
import { useNotificationListener, NAVIGATE_EVENT } from './composables/useNotificationListener'
import { useLogs } from './composables/useLogs'
import { usePlayer } from './composables/usePlayer'
import { applyTintFromCover, resetTint } from './composables/useTint'
import { startDynamicAccent } from './composables/useDynamicAccent'
import { KEEP_ALIVE_INCLUDE, KEEP_ALIVE_MAX } from './keepAliveViews'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { TauriEvents } from './api/tauri'
import { accountsApi } from './api/accounts'
import { runHealthCheck, getDownloadSettings } from './api/settings'
import { trayApi } from './api/tray'

const route = useRoute()

// `route` can be undefined if the component mounts without a router (shell
// tests). Deriving the path here keeps the template from breaking on render.
const routePath = computed(() => route?.path ?? '')
const router = useRouter()
const pageContentRef = ref<HTMLElement | null>(null)

function focusMainContent(): void {
  pageContentRef.value?.focus()
}

const LIBRARY_TAB_PATHS = new Set([
  '/library',
  '/library/albums',
  '/library/artists',
  '/library/duplicates',
])
const isLibraryTabSwap = ref(false)
const viewTransitionName = computed(() => (isLibraryTabSwap.value ? 'view-instant' : 'view'))
let unregisterBeforeEach: (() => void) | null = null

const NON_TEXT_INPUT_TYPES = new Set([
  'button',
  'checkbox',
  'radio',
  'submit',
  'reset',
  'range',
  'color',
  'file',
])

function isEditableContextTarget(target: EventTarget | null): boolean {
  const el = target instanceof Element ? target : (target as Node | null)?.parentElement ?? null
  if (!el) return false
  if (el.closest('.allow-native-contextmenu')) return true
  const editable = el.closest('input, textarea, [contenteditable=""], [contenteditable="true"]')
  if (!editable) return false
  if (editable.tagName === 'INPUT') {
    const inputType = ((editable as HTMLInputElement).type || 'text').toLowerCase()
    return !NON_TEXT_INPUT_TYPES.has(inputType)
  }
  return true
}

function handleGlobalContextMenu(event: MouseEvent): void {
  if (event.defaultPrevented) return
  if (isEditableContextTarget(event.target)) return
  event.preventDefault()
}
const toast = useToast()
const { startListening: startNotificationListening, stopListening: stopNotificationListening } = useNotificationListener()
const { initLogListeners } = useLogs()
const { current } = usePlayer()

// Dynamic cover color (#791): the accent of any theme follows the cover while the toggle is on.
startDynamicAccent()

// Chameleon tint: publishes the hue of the playing track's cover art
// in --tint-h/--tint-k (the chameleon theme tokens consume them). `current`
// is the shared usePlayer singleton; without a track (or without cover art) the tint
// returns to its default value.
watch(
  () => current.value?.coverUrl ?? null,
  (coverUrl) => {
    if (coverUrl) {
      void applyTintFromCover(coverUrl)
    } else {
      resetTint()
    }
  },
  { immediate: true },
)

let unlistenPythonDeps: UnlistenFn | null = null
let unlistenTrayOpenSettings: UnlistenFn | null = null

// BP-02: the top bar is ONLY for background processes. The
// `useGlobalProgressBar` composable sums ALL tasks (`:107-108`), and it is
// not in this lane's files; the weighted progress of
// background tasks is derived here without including downloads or synchronous operations.
// `scan` starts/awaits in AccountsView.vue:1359-1396, and `import` is also
// created from UI calls (`useGlobalTasks.ts:461-470`): neither is a
// background process of the shell. This type policy matches
// the bottom panel in `StatusBar.vue`.
//
// BP-05: only USER-initiated background processes drive this bar
// (`origin !== 'auto'`). The background enrichment worker emits
// `background-enrichment-status` on its own (enrichment_worker.rs:201,262),
// so its `metadata` tasks are created with `origin: 'auto'` in
// `useGlobalTasks` and must not paint the bar. The bottom panel/indicator in
// `StatusBar.vue` still lists every background process, automatic ones too.
const { activeTasks, initEventListeners } = useGlobalTasks()
const BACKGROUND_TASK_TYPES = new Set(['sync', 'metadata', 'lyrics'])
const backgroundTasks = computed(() =>
  activeTasks.value.filter(t => BACKGROUND_TASK_TYPES.has(t.type) && t.origin !== 'auto')
)
const gpHasActive = computed(() => backgroundTasks.value.length > 0)
const gpIndeterminate = computed(() => backgroundTasks.value.every(t => !t.total || t.total <= 0))
const gpProgress = computed(() => {
  const tasks = backgroundTasks.value
  const totals = tasks.map(t => t.total ?? 0).filter(total => total > 0)
  const fallback = totals.length ? totals.reduce((sum, n) => sum + n, 0) / totals.length : 1
  let weighted = 0
  let weightSum = 0
  for (const task of tasks) {
    const weight = (task.total ?? 0) > 0 ? task.total! : fallback
    weighted += Math.min(100, Math.max(0, task.progress ?? 0)) * weight
    weightSum += weight
  }
  return weightSum ? Math.round(weighted / weightSum) : 0
})
const gpLabel = computed(() => {
  const count = backgroundTasks.value.length
  if (count === 0) return 'Background processes: none running'
  const what = `${count} background ${count === 1 ? 'process' : 'processes'}`
  return gpIndeterminate.value ? `${what} running` : `${what} · ${gpProgress.value}%`
})

function openBackgroundProcesses() {
  window.dispatchEvent(new CustomEvent(OPEN_BACKGROUND_PROCESSES_EVENT))
}

// Global state
// PROTOTIPO desechable: la ruta /__prototype/* se renderiza sin arrancar el
// backend (no hay Tauri en el navegador). Se elimina con la carpeta prototype.
const isPrototypeRoute =
  import.meta.env.DEV && typeof window !== 'undefined' && window.location.pathname.startsWith('/__prototype/')
const showSplash = ref(!isPrototypeRoute)
const splashError = ref<string | null>(null)
const splashStatusText = ref('Initializing...')
const splashProgress = ref(15)
const showCommandPalette = ref(false)
const showSearchModal = ref(false)
const showOnboarding = ref(false)

// --- Sidebar (PL-01) ------------------------------------------------
// During onboarding the sidebar must exist: the tour looks for its targets with
// `document.querySelector` on `[data-tour]` (`OnboardingWizard.vue`) and,
// if the element does not exist, skips that step. `sidebarVisible` covers it.

// Classic sidebar: always visible on desktop, collapsible to icons.
// On narrow screens it mounts as an overlay and starts closed (sidebarOverlay),
// so during onboarding it is forced visible. The collapsed state is persisted.
const SIDEBAR_COLLAPSED_KEY = 'syncify.sidebarCollapsed.v1'
// jsdom (vitest) does not implement matchMedia; it is treated as a wide desktop.
const isNarrowViewport = () => {
  try {
    return window.matchMedia?.('(max-width: 1023px)').matches ?? false
  } catch {
    return false
  }
}

const sidebarCollapsed = ref(false)
const sidebarOverlay = ref(false)
const sidebarOpenOnMobile = ref(false)

function readCollapsedPreference(): boolean {
  try {
    return window.localStorage.getItem(SIDEBAR_COLLAPSED_KEY) === 'true'
  } catch {
    return false
  }
}

function toggleSidebarCollapsed() {
  if (sidebarOverlay.value) {
    sidebarOpenOnMobile.value = !sidebarOpenOnMobile.value
    return
  }
  sidebarCollapsed.value = !sidebarCollapsed.value
  try {
    window.localStorage.setItem(SIDEBAR_COLLAPSED_KEY, String(sidebarCollapsed.value))
  } catch {
    /* private mode: the preference only lives in memory */
  }
}

function syncViewportMode() {
  const narrow = isNarrowViewport()
  sidebarOverlay.value = narrow
  if (narrow) {
    sidebarCollapsed.value = false
    sidebarOpenOnMobile.value = false
  } else {
    sidebarCollapsed.value = readCollapsedPreference()
  }
}

function handleViewportResize() {
  syncViewportMode()
}

const sidebarVisible = computed(() => {
  if (sidebarOverlay.value) return sidebarOpenOnMobile.value || showOnboarding.value
  return true
})

/**
 * PL-10: the fullscreen player is PL-09/PL-10, lane
 * `7-reproductor`, and does not exist yet (grep `fullscreen` in `ui/src` = 0 outside
 * Material icons). What does belong to this lane is the sidebar menu: that it
 * exists and reaches there. A `window` `CustomEvent` is emitted as the hook
 * point; if the wave 7 component does not appear, the link is inert
 * but breaks nothing.
 */
/** «More» de la barra inferior estrecha: abre el menú completo superpuesto. */
function openMobileNav() {
  if (sidebarOverlay.value) sidebarOpenOnMobile.value = true
}

function openFullscreenPlayer() {
  if (sidebarOverlay.value) sidebarOpenOnMobile.value = false
  window.dispatchEvent(new CustomEvent('syncify:open-fullscreen-player'))
}

function onNotificationNavigate(e: Event) {
  const destination = (e as CustomEvent<{ route?: string }>).detail?.route
  if (destination) void router.push(destination)
}

// Global keydown listener (e.g. Ctrl+K)
function handleKeydown(e: KeyboardEvent) {
  if (e.defaultPrevented) return
  if ((e.ctrlKey || e.metaKey) && e.key === 'k') {
    e.preventDefault()
    showCommandPalette.value = true
    return
  }
  if ((e.ctrlKey || e.metaKey) && e.key === 'f') {
    e.preventDefault()
    openSearchModal()
    return
  }
  // On narrow screens Escape closes the overlay navigation.
  if (e.key === 'Escape' && sidebarOverlay.value && sidebarOpenOnMobile.value) {
    // One Escape, one panel: the notifications layer skips a handled key.
    e.preventDefault()
    sidebarOpenOnMobile.value = false
  }
}

// On narrow screens, navigating closes the overlay sidebar;
// on desktop the sidebar always stays visible.
watch(() => route?.path, () => {
  if (sidebarOverlay.value) sidebarOpenOnMobile.value = false
})

const searchRequest = ref<OpenSearchRequest | null>(null)

function openSearchModal() {
  searchRequest.value = null
  showSearchModal.value = true
}

function onOpenSearch(event: Event) {
  searchRequest.value = (event as CustomEvent<OpenSearchRequest>).detail
  showSearchModal.value = true
}

function closeSearchModal() {
  showSearchModal.value = false
}

const ONBOARDING_COMPLETED_KEY = 'syncify_onboarding_completed'
/** Older installs may only carry this one: read, never written. */
const LEGACY_ONBOARDING_KEY = 'syncify_onboarding_complete'

function onboardingDone(): boolean {
  return [ONBOARDING_COMPLETED_KEY, LEGACY_ONBOARDING_KEY].some(key => localStorage.getItem(key) === 'true')
}

/** Set while the wizard is open: without it, quitting midway looks like never started (S-75). */
const ONBOARDING_STARTED_KEY = 'syncify_onboarding_started'
const ACCOUNT_READ_ATTEMPTS = 3
const ACCOUNT_READ_RETRY_MS = 300

/** Null means the accounts could not be read, which is not «no accounts». */
async function readStartupAccounts(): Promise<unknown[] | null> {
  for (let attempt = 1; attempt <= ACCOUNT_READ_ATTEMPTS; attempt++) {
    try {
      const accounts = await accountsApi.getAccounts()
      return Array.isArray(accounts) ? accounts : null
    } catch (error) {
      console.warn(`[App] Could not read the accounts (attempt ${attempt}):`, error)
      if (attempt < ACCOUNT_READ_ATTEMPTS) {
        await new Promise(resolve => setTimeout(resolve, ACCOUNT_READ_RETRY_MS))
      }
    }
  }
  return null
}

/**
 * ADR-0007 decisión 15, enmienda 2026-12-21: el primer arranque sin cuentas
 * abre el asistente; ya terminado o saltado, se aterriza en la pantalla de
 * cuentas. S-75: un asistente empezado y sin terminar vuelve a abrirse aunque
 * ya haya cuentas, y un recuento ilegible avisa y deja reintentar.
 */
function decideFirstRun(accounts: unknown[] | null) {
  if (accounts === null) {
    toast.error(
      'Could not read your accounts',
      'First-time setup could not be checked. Your library and settings are unchanged.',
      [{
        label: 'Retry',
        kind: 'retry',
        handler: async () => decideFirstRun(await readStartupAccounts()),
      }],
    )
    return
  }
  if (onboardingDone()) {
    // `router` puede faltar al montar el shell sin router (tests).
    if (accounts.length === 0) void router?.push('/accounts')
    return
  }
  if (accounts.length === 0 || localStorage.getItem(ONBOARDING_STARTED_KEY) === 'true') {
    localStorage.setItem(ONBOARDING_STARTED_KEY, 'true')
    showOnboarding.value = true
  }
}

/** Finished or skipped: with still no account, land on the accounts screen. */
async function closeOnboarding() {
  localStorage.setItem(ONBOARDING_COMPLETED_KEY, 'true')
  localStorage.removeItem(ONBOARDING_STARTED_KEY)
  showOnboarding.value = false
  try {
    const accounts = await accountsApi.getAccounts()
    // `router` can be missing when the shell mounts without one (tests).
    if (accounts.length === 0) void router?.push('/accounts')
  } catch (error) {
    console.warn('[App] Could not read the accounts after onboarding:', error)
  }
}

async function initializeApp() {
  if (isPrototypeRoute) {
    showSplash.value = false
    return
  }
  splashError.value = null
  splashProgress.value = 15
  splashStatusText.value = 'Initializing system listeners...'

  try {
    // 1. Initialize global task, notification, and log listeners
    initEventListeners()
    startNotificationListening()
    initLogListeners()
    try {
      const preferences = await trayApi.getTraySettings()
      toast.applyTrayPreferences({
        notify_download_complete: preferences.notifyDownloadComplete,
        notify_sync_complete: preferences.notifySyncComplete,
        notify_updates: preferences.notifyUpdates,
        notifications_enabled: preferences.notificationsEnabled,
        notify_errors: preferences.notifyErrors,
      })
    } catch (error) {
      console.warn('Could not load notification preferences:', error)
    }

    // 2. Database and system health check
    splashProgress.value = 45
    splashStatusText.value = 'Checking database...'

    try {
      const health = await runHealthCheck()
      if (health && typeof health.database_ok === 'boolean' && !health.database_ok) {
        const detail = (health.errors && health.errors.length > 0)
          ? health.errors.join('; ')
          : 'Database health check failed'
        throw new Error(`Database error: ${detail}`)
      }
    } catch (err: any) {
      if (err?.message && err.message.toLowerCase().includes('database')) {
        throw err
      }
      console.warn('[App] Health check non-fatal note:', err)
    }

    // 3. Load services and download configuration
    splashProgress.value = 75
    splashStatusText.value = 'Loading services and configuration...'

    const [startupAccounts] = await Promise.all([
      readStartupAccounts(),
      // A settings failure must not discard the account read (S-75).
      getDownloadSettings().catch(err => console.warn('[App] Settings load non-fatal note:', err)),
    ])

    // 4. Finalizing
    splashProgress.value = 100
    splashStatusText.value = 'Ready!'

    // Smooth transition
    showSplash.value = false

    decideFirstRun(startupAccounts)
  } catch (err: any) {
    console.error('[App] Critical initialization failure:', err)
    splashError.value = err?.message || 'Failed to initialize Syncify database and services.'
    splashStatusText.value = 'Initialization error'
  }
}

function retryInitialization() {
  splashError.value = null
  showSplash.value = true
  initializeApp()
}

function handleSplashComplete() {
  showSplash.value = false
}

// Check if first-time user
onMounted(async () => {
  // Initialize the sidebar mode (fixed on desktop / overlay on mobile)
  syncViewportMode()
  window.addEventListener('resize', handleViewportResize)
  window.addEventListener(NAVIGATE_EVENT, onNotificationNavigate)
  window.addEventListener(OPEN_SEARCH_EVENT, onOpenSearch)

  // Listen for missing python dependencies
  try {
    unlistenPythonDeps = await listen(TauriEvents.PYTHON_DEPS_MISSING, (event: any) => {
      toast.error(event.payload.message)
    })
  } catch (err) {
    console.warn('Failed to listen for python_deps_missing:', err)
  }

  // Item 48: the tray menu asks to open Settings. The backend emits the event
  // with this EXACT name; here it is only listened to and navigated.
  try {
    unlistenTrayOpenSettings = await listen(TauriEvents.TRAY_OPEN_SETTINGS, () => {
      void router.push('/settings')
    })
  } catch (err) {
    console.warn('Failed to listen for tray-open-settings:', err)
  }

  // Listen for Ctrl+K and restrict native context menus to editable targets
  document.addEventListener('keydown', handleKeydown)
  window.addEventListener('contextmenu', handleGlobalContextMenu)
  if (router?.beforeEach) {
    unregisterBeforeEach = router.beforeEach((to, from) => {
      isLibraryTabSwap.value = LIBRARY_TAB_PATHS.has(from.path) && LIBRARY_TAB_PATHS.has(to.path)
    })
  }

  // Start reactive initialization cycle
  await initializeApp()
})

onUnmounted(() => {
  unlistenPythonDeps?.()
  unlistenPythonDeps = null
  unlistenTrayOpenSettings?.()
  unlistenTrayOpenSettings = null
  stopNotificationListening()
  window.removeEventListener('resize', handleViewportResize)
  window.removeEventListener(NAVIGATE_EVENT, onNotificationNavigate)
  window.removeEventListener(OPEN_SEARCH_EVENT, onOpenSearch)
  window.removeEventListener('contextmenu', handleGlobalContextMenu)
  document.removeEventListener('keydown', handleKeydown)
  unregisterBeforeEach?.()
  unregisterBeforeEach = null
})

defineExpose({
  showSplash,
  splashError,
  splashStatusText,
  splashProgress,
  initializeApp,
  retryInitialization,
  showOnboarding,
})
</script>

<style>
.fade-enter-active,
.fade-leave-active {
  transition: opacity var(--motion-fast) var(--motion-ease);
}

.fade-enter-from,
.fade-leave-to {
  opacity: 0;
}

/* Cambio de vista: fundido rápido, y la que entra sube unos píxeles (con
   movimiento reducido el token deja solo el fundido). */
.view-enter-active,
.view-leave-active {
  transition: opacity var(--motion-press) var(--motion-ease), transform var(--motion-press) var(--motion-ease);
}

.view-instant-enter-active,
.view-instant-leave-active {
  transition: none;
}

.view-enter-from,
.view-leave-to {
  opacity: 0;
}

.view-enter-from {
  transform: translateY(var(--view-rise, 6px));
}

@keyframes loading-bar {
  0% { transform: translateX(-100%); width: 25%; }
  50% { width: 50%; }
  100% { transform: translateX(400%); width: 25%; }
}

.animate-loading-bar {
  animation: loading-bar 1.5s ease-in-out infinite;
}

/* Slide down animation */
.slide-down-enter-active,
.slide-down-leave-active {
  transition: all 0.2s ease;
}

.slide-down-enter-from,
.slide-down-leave-to {
  opacity: 0;
  transform: translateY(-10px);
}
</style>
