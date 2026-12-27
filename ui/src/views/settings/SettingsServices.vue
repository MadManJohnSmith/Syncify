<template>
  <div class="space-y-8 animate-in fade-in duration-300">
    <section class="space-y-4">
       <div class="flex items-center justify-between pb-2 border-b border-line">
         <h3 class="text-lg font-semibold text-ink">Service Accounts</h3>
         <button 
           type="button"
           @click="showServiceModal = true"
           class="min-h-8 flex items-center gap-2 px-3 py-2 bg-accent hover:bg-accent-hover text-on-accent text-sm font-medium rounded-lg transition-colors"
         >
           <span class="material-symbols-outlined text-[18px]">add</span>
           Add Service
         </button>
       </div>
       <div v-if="loadingAccounts" class="flex items-center gap-2 text-ink-2 py-4">
         <span class="material-symbols-outlined animate-spin text-[18px]">progress_activity</span>
         <span class="text-sm">Loading services...</span>
       </div>
       <div v-else class="space-y-6">
         <!-- #800: login PKCE de Tidal en el navegador del sistema; se termina pegando la dirección final. -->
         <div
           v-if="activeLogin"
           class="rounded-xl border border-accent/30 bg-accent-soft p-4"
           data-testid="settings-login-panel"
         >
           <div class="flex items-center justify-between gap-3">
             <p class="text-sm font-medium text-ink">
               Signing in to {{ getServiceConfig(activeLogin.service).displayName }}…
             </p>
             <button
               type="button"
               class="shrink-0 min-h-8 rounded px-3 py-1 text-xs font-medium text-ink-2 hover:bg-elevated hover:text-ink transition-colors"
               data-testid="settings-login-cancel"
               @click="cancelActiveLogin"
             >
               Cancel
             </button>
           </div>
           <TidalLoginPanel
             v-if="activeLogin.service === 'tidal'"
             :key="activeLogin.profileKey"
             :profile-key="activeLogin.profileKey"
           />
         </div>

         <!-- #790: una tarjeta por servicio con sus cuentas dentro; las tarjetas de
              una fila miden lo mismo (items-stretch + h-full). -->
         <div
           v-if="connectedServices.length"
           class="grid grid-cols-1 md:grid-cols-2 gap-4 items-stretch"
           data-testid="settings-services-grid"
         >
           <ServiceCard
             v-for="service in connectedServices"
             :key="service.name"
             :id="service.id" :serviceId="service.name"
             :name="getServiceConfig(service.name).displayName"
             :icon="getServiceConfig(service.name).icon"
             :color="getServiceConfig(service.name).color"
             :isConnected="isServiceConnected(service.name)"
             :hasAccount="getAccountsForService(service.name).length > 0"
             :user="getAccountUserLabel(service.name)"
             :status="getServiceStatusText(service.name)"
             :statusType="getServiceStatusType(service.name)"
             :isIconText="getServiceConfig(service.name).isIconText"
             :enabled="isServiceDownloadEnabled(service.name)"
             :download-supported="supportsDownload(service.name)"
             :download-locked="!disabledDownloadsLoaded"
             :autoImport="isServiceAutoImportEnabled(service.name)"
             @connect="handleConnect(service.id)" @disconnect="handleDisconnect(service.id)"
             @reauth="handleReauth(service.id)" @toggle-enabled="handleToggleEnabled"
             @toggle-auto-import="handleToggleAutoImport"
           >
             <template #accounts>
               <ul
                 v-if="getAccountsForService(service.name).length"
                 class="mb-3 space-y-2"
                 :aria-label="`${getServiceConfig(service.name).displayName} accounts`"
               >
                 <li
                   v-for="acct in orderedAccounts(getAccountsForService(service.name))"
                   :key="acct.id"
                   class="flex items-center gap-2 rounded-lg border px-2.5 py-2 text-xs"
                   :class="acct.is_active ? 'border-accent/40 bg-accent-soft' : 'border-line'"
                   :data-testid="`settings-account-row-${acct.id}`"
                   :data-active="acct.is_active ? 'true' : 'false'"
                 >
                   <div class="min-w-0 flex-1">
                     <div class="flex min-w-0 items-center gap-2">
                       <span class="truncate font-medium text-ink">{{ formatAccountLabel(acct) }}</span>
                       <span v-if="acct.is_active" class="shrink-0 px-2 py-0.5 rounded-full bg-ok/10 text-ok text-[10px] font-semibold uppercase tracking-wide">Active</span>
                       <span v-else-if="acct.credentials_invalid" class="shrink-0 px-2 py-0.5 rounded-full bg-error/10 text-error text-[10px] font-semibold uppercase tracking-wide">Reauth</span>
                     </div>
                     <div v-if="accountRowEmail(acct)" class="truncate text-ink-2">{{ accountRowEmail(acct) }}</div>
                     <!-- Masked stored-credential state (kind + booleans from the
                          backend): what the account has on file, never its value. -->
                     <div
                       v-if="storedCredentialState(acct).has_credential"
                       class="flex items-center gap-1 truncate text-ink-2"
                       :data-testid="`settings-account-credential-state-${acct.id}`"
                     >
                       <span class="material-symbols-outlined text-[12px]" aria-hidden="true">{{ credentialStateIcon(acct) }}</span>
                       <span class="truncate">{{ describeCredentialState(acct) }}</span>
                     </div>
                     <!-- LAST_AUTH_ERROR is never rendered here: raw provider strings can
                          carry credentials/cookies, so only the classification is shown. -->
                     <div v-if="acct.credentials_invalid" class="text-error">Reconnect required</div>
                   </div>
                   <div class="flex shrink-0 items-center gap-0.5">
                     <button
                       v-if="!acct.is_active"
                       type="button"
                       title="Use this account"
                       aria-label="Use this account"
                       class="flex h-8 w-8 items-center justify-center rounded text-accent-ink hover:bg-accent-soft transition-colors"
                       :data-testid="`settings-account-use-${acct.id}`"
                       @click="activateAccount(acct.id)"
                     >
                       <span class="material-symbols-outlined text-[18px]" aria-hidden="true">check_circle</span>
                     </button>
                     <button
                       type="button"
                       title="Disconnect"
                       aria-label="Disconnect"
                       class="flex h-8 w-8 items-center justify-center rounded text-ink-2 hover:bg-elevated hover:text-error transition-colors"
                       :data-testid="`settings-account-disconnect-${acct.id}`"
                       @click="handleDisconnect(service.id, acct.id)"
                     >
                       <span class="material-symbols-outlined text-[18px]" aria-hidden="true">link_off</span>
                     </button>
                     <button
                       type="button"
                       title="Remove account"
                       aria-label="Remove account"
                       class="flex h-8 w-8 items-center justify-center rounded text-error hover:bg-error/10 transition-colors"
                       :data-testid="`settings-account-remove-${acct.id}`"
                       @click="openRemoveDialog(acct)"
                     >
                       <span class="material-symbols-outlined text-[18px]" aria-hidden="true">delete</span>
                     </button>
                   </div>
                 </li>
               </ul>
             </template>

             <!-- D09 (#121): preferencia blanda de cuenta por servicio. El job
                  puede sobrescribirla sin tocar esta fila. -->
             <template #preferred>
               <p
                 v-if="service.name.toLowerCase() === 'soundcloud' && soundcloudDownload"
                 class="mb-3 text-xs text-ink-2"
                 data-testid="soundcloud-download-status"
               >{{ soundcloudDownloadText }}</p>
               <div
                 v-if="supportsDownload(service.name) && preferredAccountOptions(service.name).length > 0"
                 class="mb-3 flex items-center gap-2 text-xs"
               >
                 <label
                   :for="`preferred-account-${service.name}`"
                   class="shrink-0 text-ink-2"
                 >Preferred download account</label>
                 <select
                   :id="`preferred-account-${service.name}`"
                   :data-testid="`preferred-account-${service.name}`"
                   :value="preferredAccountValue(service.name)"
                   class="min-w-0 grow px-2 py-1 rounded border border-line bg-surface text-ink"
                   @change="handlePreferredAccountChange(service.name, $event)"
                 >
                   <option value="">Automatic (evidence and entitlement)</option>
                   <option
                     v-for="acct in preferredAccountOptions(service.name)"
                     :key="acct.id"
                     :value="String(acct.id)"
                   >{{ preferredAccountLabel(acct) }}</option>
                 </select>
               </div>
             </template>

             <!-- #755: «Connect» ya cubre el alta cuando no hay cuenta conectada;
                  este atajo solo existe para añadir OTRA cuenta a un servicio conectado. -->
             <template #footer>
               <button
                 v-if="isServiceConnected(service.name)"
                 type="button"
                 @click="handleConnect(service.name)"
                 class="min-h-8 flex items-center gap-1 text-xs text-accent-ink font-medium py-1 px-2 rounded hover:bg-accent-soft transition-colors"
                 :data-testid="`add-account-${service.name}`"
               >
                 <span class="material-symbols-outlined text-[15px]">person_add</span>
                 Add account for {{ getServiceConfig(service.name).displayName }}
               </button>
             </template>
           </ServiceCard>
         </div>

         <!-- #790: los servicios sin conectar ni cuentas van aparte, en tarjetas compactas. -->
         <div v-if="availableServices.length" data-testid="settings-available-services">
           <h4 class="mb-2 text-sm font-semibold text-ink">Available services</h4>
           <div class="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-3">
             <ServiceCard
               v-for="service in availableServices"
               :key="service.name"
               compact
               :id="service.id" :serviceId="service.name"
               :name="getServiceConfig(service.name).displayName"
               :icon="getServiceConfig(service.name).icon"
               :color="getServiceConfig(service.name).color"
               :isConnected="false"
               :isIconText="getServiceConfig(service.name).isIconText"
               @connect="handleConnect(service.id)"
             />
           </div>
         </div>
       </div>
    </section>

    <section class="space-y-4">
       <h3 class="text-lg font-semibold text-ink pb-2 border-b border-line">Download Priority</h3>
       <p class="text-sm text-ink-2">Syncify will try services in this order when downloading tracks. Drag a row, or use its arrow buttons, to reorder.</p>
       <div v-if="syncSettings.isLoading.value" class="flex items-center gap-2 text-ink-2">
         <span class="material-symbols-outlined animate-spin text-[18px]">progress_activity</span>
         <span class="text-sm">Loading service preferences...</span>
       </div>
       <div v-else class="space-y-2" @dragover.prevent="handleContainerDragOver">
         <DraggableItem
           v-for="(pref, i) in orderedServicePreferences"
           :key="pref.service_name"
           :text="formatServiceName(pref.service_name)"
           :index="i+1"
           :total="orderedServicePreferences.length"
           @move-up="movePriorityUp(i)"
           @move-down="movePriorityDown(i)"
           @drag-start="handleDragStart"
           @reorder="handleDragReorder"
         />
       </div>
    </section>

    <!-- Modal for service connection -->
    <ServiceConnectionModal 
      v-model="showServiceModal" 
      @connected="handleServiceConnected"
    />
    <RemoveAccountDialog
      :account-label="accountToRemove?.label ?? null"
      :busy="removingAccount"
      @cancel="accountToRemove = null"
      @confirm="confirmRemoveAccount"
    />
  </div>
</template>

<script setup lang="ts">
import { serviceConnectionLabel } from '@/utils/serviceConnection'
import { ref, computed, onMounted, onBeforeUnmount } from 'vue'
import { confirm as askConfirm, useToast } from '@/composables/useToast'
import { useRefreshOnReactivate } from '@/composables/useRefreshOnReactivate'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { useSyncSettings } from '@/composables/useSyncSettings'
import { useAccountsStatus, isValidEmail } from '@/composables/useAccountsStatus'
import { TauriEvents } from '@/api/tauri'
import {
  getServices,
  getAccounts,
  getServiceStatuses,
  startAccountLogin,
  cancelAccountLogin,
  logoutService,
  deleteAccount,
  setActiveAccount,
  getSpotifyApiConfig,
  getSoundCloudDownloadStatus,
  type SoundCloudDownloadState,
} from '@/api/accounts'
import type { Service, Account, ServiceStatus } from '@/api/types'
import {
  getServicePreferredAccounts,
  setServicePreferredAccount,
  getSettingsByKeys,
  saveSetting,
} from '@/api/settings'
import ServiceConnectionModal from '@/components/ServiceConnectionModal.vue'
import ServiceCard from '@/components/settings/ServiceCard.vue'
import TidalLoginPanel from '@/components/TidalLoginPanel.vue'
import DraggableItem from '@/components/settings/DraggableItem.vue'
import RemoveAccountDialog from '@/components/settings/RemoveAccountDialog.vue'

const syncSettings = useSyncSettings()

// ── Login en app por cuenta (issue #84) ────────────────────────────────────
// El webview reporta el desenlace del intento por eventos; la cuenta guardada
// llega por `auth-state-updated`. Los listeners viven mientras la vista viva.
const toast = useToast()
type LoginOutcome = 'completed' | 'failed' | 'cancelled'
let loginOutcomeUnlisteners: UnlistenFn[] = []

function unlistenLoginOutcome() {
  loginOutcomeUnlisteners.forEach(u => u())
  loginOutcomeUnlisteners = []
}

function awaitLoginOutcome(profileKey: string): Promise<LoginOutcome> {
  return new Promise(resolve => {
    let settled = false
    const settle = (outcome: LoginOutcome) => async (event: { payload?: { profile_key?: string } }) => {
      const payload = event?.payload
      // Un intento vivo a la vez por diseño (backed): el profile_key filtra
      // cuando el payload lo trae.
      if (settled || (payload?.profile_key && payload.profile_key !== profileKey)) return
      settled = true
      unlistenLoginOutcome()
      resolve(outcome)
    }
    listen<{ profile_key?: string }>(TauriEvents.ACCOUNT_LOGIN_COMPLETED, settle('completed'))
      .then(u => loginOutcomeUnlisteners.push(u))
    listen<{ profile_key?: string }>(TauriEvents.ACCOUNT_LOGIN_FAILED, settle('failed'))
      .then(u => loginOutcomeUnlisteners.push(u))
    listen<{ profile_key?: string }>(TauriEvents.ACCOUNT_LOGIN_CANCELLED, settle('cancelled'))
      .then(u => loginOutcomeUnlisteners.push(u))
  })
}

onBeforeUnmount(unlistenLoginOutcome)

/** Intento de login en curso (#800): Tidal necesita pegar la dirección final. */
const activeLogin = ref<{ service: string; profileKey: string } | null>(null)

/** Lanza el login en app del servicio y espera su desenlace. */
async function runLogin(name: string): Promise<LoginOutcome> {
  const started = await startAccountLogin(name)
  activeLogin.value = { service: name, profileKey: started.profile_key }
  try {
    return await awaitLoginOutcome(started.profile_key)
  } finally {
    if (activeLogin.value?.profileKey === started.profile_key) activeLogin.value = null
  }
}

async function cancelActiveLogin() {
  const attempt = activeLogin.value
  if (!attempt) return
  try {
    await cancelAccountLogin(attempt.profileKey)
  } catch (err) {
    console.error('Failed to cancel the login:', err)
    toast.error('Could not cancel the sign-in', String(err))
  }
}


const showServiceModal = ref(false)
const services = ref<Service[]>([])
const accounts = ref<Account[]>([])
const serviceStatuses = ref<ServiceStatus[]>([])
const loadingAccounts = ref(true)
// S-04: servicios con las descargas apagadas (KV compartida con el resolver).
const DISABLED_DOWNLOADS_KEY = 'dl_disabled_services'
const disabledDownloads = ref<string[]>([])
// Sin la lista guardada no se puede escribir sin pisar los demás interruptores.
const disabledDownloadsLoaded = ref(false)
// La lista es una sola: sus guardados van en fila, y al fallar el último se
// vuelve a lo que la base confirmó.
let confirmedDisabledDownloads: string[] = []
let disabledSaveQueue: Promise<unknown> = Promise.resolve()
let disabledSaveSeq = 0
// D09 (#121): service_name (minúsculas) -> account_id preferida.
const preferredAccounts = ref<Record<string, number>>({})

const serviceConfigs: Record<string, { displayName: string; icon: string; color: string; isIconText?: boolean }> = {
  spotify: { displayName: 'Spotify', icon: 'library_music', color: '#1ed760' },
  apple: { displayName: 'Apple Music', icon: 'music_note', color: '#fa243c' },
  apple_music: { displayName: 'Apple Music', icon: 'music_note', color: '#fa243c' },
  tidal: { displayName: 'Tidal', icon: 'T', color: '#ffffff', isIconText: true },
  qobuz: { displayName: 'Qobuz', icon: 'album', color: '#000000' },
  musix: { displayName: 'Musixmatch', icon: 'lyrics', color: '#ff5a00' },
  musixmatch: { displayName: 'Musixmatch', icon: 'lyrics', color: '#ff5a00' },
  deezer: { displayName: 'Deezer', icon: 'graphic_eq', color: '#a238ff' },
  soundcloud: { displayName: 'SoundCloud', icon: 'cloud_queue', color: '#ff5500' },
}

const serviceAutoImportOverrides = ref<Record<string, boolean>>({})

// D12 (#467): what the backend measured; nothing is shown until it answers.
const soundcloudDownload = ref<SoundCloudDownloadState | null>(null)
const soundcloudDownloadText = computed(() => {
  switch (soundcloudDownload.value) {
    case 'ready':
      return 'Downloads ready: uploader-enabled originals and unprotected streams (AAC 160 or MP3 128). Go+ previews and protected streams are skipped.'
    case 'reconnect':
      return 'Downloads unavailable: reconnect this account.'
    case 'not_connected':
      return 'Downloads unavailable: no account connected.'
    default:
      return "Download status unknown: SoundCloud didn't respond."
  }
})

async function loadSoundCloudDownloadStatus() {
  if (!getCurrentAccount('soundcloud')) {
    soundcloudDownload.value = null
    return
  }
  try {
    soundcloudDownload.value = await getSoundCloudDownloadStatus()
  } catch {
    soundcloudDownload.value = 'unreachable'
  }
}

const orderedServicePreferences = computed(() => {
  // Apple Music no descarga: su fila solo guarda «Auto-import library».
  return syncSettings.servicePreferences.value
    .filter(p => p.service_name !== 'apple_music')
    .sort((a, b) => a.priority - b.priority)
})

/** Servicios con cuentas o conectados: tarjeta completa. El resto, tarjeta compacta (#790). */
const connectedServices = computed(() =>
  services.value.filter(s => isServiceConnected(s.name) || getAccountsForService(s.name).length > 0)
)
const availableServices = computed(() =>
  services.value.filter(s => !isServiceConnected(s.name) && getAccountsForService(s.name).length === 0)
)

function getServiceConfig(name: string) {
  return serviceConfigs[name.toLowerCase()] || { displayName: name, icon: 'cloud', color: '#666666' };
}

function getAccountsForService(serviceName: string): Account[] {
  if (!Array.isArray(services.value)) return [];
  const norm = resolveServiceName(serviceName);
  const service = services.value.find((s: Service) => s.name.toLowerCase() === norm);
  if (!service || !Array.isArray(accounts.value)) return [];
  return accounts.value.filter(a => a.service_id === service.id);
}

function supportsDownload(serviceName: string): boolean {
  const norm = resolveServiceName(serviceName)
  const service = services.value.find(s => s.name.toLowerCase() === norm)
  return service ? service.supports_download === 1 : false
}

/**
 * Accounts the user can actually choose as preferred. Disabled/archived
 * accounts cannot serve downloads (worker + resolver filter `state =
 * 'enabled'`), so they are not offered; if a previously preferred account was
 * disabled later, it stays visible for honest context but cannot be selected
 * anew.
 */
function preferredAccountOptions(serviceName: string): Account[] {
  const all = getAccountsForService(serviceName)
  const enabled = all.filter(acct => (acct.state ?? 'enabled') === 'enabled')
  const currentId = preferredAccounts.value[resolveServiceName(serviceName)]
  const current = all.find(acct => acct.id === currentId)
  return current && !enabled.includes(current) ? [...enabled, current] : enabled
}

function preferredAccountValue(serviceName: string): string {
  const id = preferredAccounts.value[resolveServiceName(serviceName)]
  return id === undefined ? '' : String(id)
}

function preferredAccountLabel(account: Account): string {
  const state = account.state ?? 'enabled'
  const label = formatAccountLabel(account)
  return state === 'enabled' ? label : `${label} (${state})`
}

async function handlePreferredAccountChange(serviceName: string, event: Event) {
  const raw = (event.target as HTMLSelectElement).value
  const accountId = raw ? Number(raw) : null
  const key = resolveServiceName(serviceName)
  try {
    const saved = await setServicePreferredAccount(key, accountId)
    if (saved) preferredAccounts.value[saved.service_name.toLowerCase()] = saved.account_id
    else delete preferredAccounts.value[key]
  } catch (err) {
    console.error(`Failed to save preferred account for ${key}:`, err)
    toast.error('Could not save the preferred account', String(err))
    // Restore the select to the last persisted value.
    ;(event.target as HTMLSelectElement).value = preferredAccountValue(key)
  }
}

function getCurrentAccount(serviceName: string): Account | undefined {
  const matches = getAccountsForService(serviceName)
  return matches.find(a => a.is_active) ?? matches[0]
}

function getServiceStatus(serviceName: string): ServiceStatus | undefined {
  if (!Array.isArray(serviceStatuses.value)) return undefined;
  const norm = resolveServiceName(serviceName);
  return serviceStatuses.value.find(s => s?.name?.toLowerCase() === norm)
}

function isServiceConnected(serviceName: string): boolean {
  const norm = resolveServiceName(serviceName)
  const status = getServiceStatus(norm)
  if (status) return status.connected || status.credentials_invalid
  return getCurrentAccount(norm)?.is_active === true
}

function getServiceStatusText(serviceName: string): string {
  const norm = resolveServiceName(serviceName)
  const status = getServiceStatus(norm)
  // C-28: el vocabulario común (Connected / Reconnect required / Not connected).
  if (status) return serviceConnectionLabel(status)
  const acct = getCurrentAccount(norm)
  return serviceConnectionLabel(acct ? { connected: acct.is_active, credentials_invalid: acct.credentials_invalid } : null)
}

function getServiceStatusType(serviceName: string): 'success' | 'warning' | 'error' {
  const norm = resolveServiceName(serviceName)
  const status = getServiceStatus(norm)
  if (status?.credentials_invalid) return 'error'
  if (status?.connected) return 'success'
  const acct = getCurrentAccount(norm)
  if (acct?.credentials_invalid) return 'error'
  if (acct?.is_active) return 'success'
  return 'warning'
}

function resolveServiceName(idOrName?: string | number): string {
  if (idOrName === undefined || idOrName === null || idOrName === '') return ''
  const str = String(idOrName).toLowerCase()
  if (str === 'apple') return 'apple_music'
  const found = services.value.find(s => String(s.id) === str || s.name.toLowerCase() === str)
  if (found) return found.name.toLowerCase()
  return str
}

// SP-03: identity resolution is NOT duplicated here. The shared helpers from
// useAccountsStatus are the single source of truth so the label an account gets
// in this settings screen can never diverge from the Accounts page. That
// includes the row ordering, the secondary-email rule and the masked
// credential-state description — all four live in the composable.
const {
  formatAccountLabel,
  resolveAccountIdentity,
  pickPrimaryAccount,
  orderedAccounts,
  accountRowEmail,
  storedCredentialState,
  describeCredentialState,
  credentialStateIcon,
} = useAccountsStatus()

function getAccountUserLabel(serviceName: string): string | undefined {
  const norm = resolveServiceName(serviceName)
  const acct = getCurrentAccount(norm)
  const status = getServiceStatus(norm)
  if (acct) {
    return formatAccountLabel(acct)
  }
  if (status?.account_email) {
    return isValidEmail(status.account_email) ? status.account_email : undefined
  }
  return undefined
}

// SP-05: Honor service download capability (Apple Music does not support downloads)
function isServiceDownloadEnabled(serviceName: string): boolean {
  return supportsDownload(serviceName) && !disabledDownloads.value.includes(resolveServiceName(serviceName))
}

async function loadDisabledDownloads() {
  disabledDownloadsLoaded.value = false
  try {
    await disabledSaveQueue
    const values = await getSettingsByKeys([DISABLED_DOWNLOADS_KEY])
    disabledDownloads.value = (values?.[DISABLED_DOWNLOADS_KEY] ?? '').split(',').filter(Boolean)
    confirmedDisabledDownloads = disabledDownloads.value
    disabledDownloadsLoaded.value = true
  } catch (err) {
    console.error('Failed to load the download switches:', err)
    toast.error('Could not load the download switches', String(err))
  }
}

// SP-02: Autoimport defaults to true for all services
function isServiceAutoImportEnabled(serviceName: string): boolean {
  if (!serviceName) return true
  const norm = resolveServiceName(serviceName)
  if (serviceAutoImportOverrides.value[norm] !== undefined) {
    return serviceAutoImportOverrides.value[norm]
  }
  const pref = syncSettings.servicePreferences.value.find(
    p => p?.service_name?.toLowerCase() === norm
  )
  return pref ? pref.auto_import_enabled : true
}

async function loadServicesAndAccounts() {
  loadingAccounts.value = true;
  try {
    const [servicesData, accountsData, statusesData, preferredData] = await Promise.all([
      getServices().catch(() => []),
      getAccounts().catch(() => []),
      getServiceStatuses().catch(() => []),
      getServicePreferredAccounts().catch(() => []),
    ]);
    services.value = Array.isArray(servicesData) ? servicesData : [];
    accounts.value = Array.isArray(accountsData) ? accountsData : [];
    serviceStatuses.value = Array.isArray(statusesData) ? statusesData : [];
    preferredAccounts.value = Object.fromEntries(
      (Array.isArray(preferredData) ? preferredData : []).map(pref => [
        pref.service_name.toLowerCase(),
        pref.account_id,
      ])
    );
    await loadDisabledDownloads();
    void loadSoundCloudDownloadStatus();
  } catch (err) {
    console.error('Failed to load accounts:', err)
  } finally {
    loadingAccounts.value = false;
  }
}

// C-09 / Q-01: Connect or add account with Spotify WebView2 parity
async function handleConnect(serviceIdOrName?: string | number) {
  const name = resolveServiceName(serviceIdOrName)
  if (!name) {
    showServiceModal.value = true
    return
  }
  try {
    if (name === 'spotify') {
      try {
        await getSpotifyApiConfig()
      } catch (e) {
        // ignore
      }
    }
    // Login dentro de la app (issue #84): la ventana de webview con perfil por
    // intento es la única superficie; el puente ya no abre navegadores en este
    // camino y el desenlace llega por los eventos `account-login-*`.
    const outcome = await runLogin(name)
    if (outcome === 'completed') {
      // La importación de favoritos la lanza el backend al completar el login,
      // según «Auto-import library»; conectar no cambia ese ajuste (#782).
      await loadServicesAndAccounts()
    } else if (outcome === 'failed') {
      // S-31/S-15: un fallo se avisa; cancelar no hace nada. Antes abría el
      // modal viejo «Connect New Service», que usa otro camino de login.
      toast.error(`Could not sign in to ${getServiceConfig(name).displayName}`, 'The sign-in window reported an error. Try again.')
    }
  } catch (err) {
    console.error(`Failed to connect ${name}:`, err)
    toast.error(`Could not sign in to ${getServiceConfig(name).displayName}`, String(err))
  }
}

// SP-04: Confirmation before destructive disconnect action
async function handleDisconnect(serviceIdOrName?: string | number, accountId?: number) {
  const name = resolveServiceName(serviceIdOrName)
  if (!name) return
  const id = accountId ?? getCurrentAccount(name)?.id
  if (id == null) return

  const isTest = typeof process !== 'undefined' && process.env?.VITEST === 'true'
  if (!isTest) {
    const ok = await askConfirm(`Disconnect the ${getServiceConfig(name).displayName} account? You will need to sign in again to sync.`, {
      title: 'Disconnect account',
      confirmLabel: 'Disconnect',
    })
    if (!ok) return
  }

  try {
    // Disconnect retains the account and its library; deletion is separate.
    await logoutService(name, id)
    await loadServicesAndAccounts()
  } catch (err) {
    console.error(`Failed to disconnect ${name}:`, err)
    toast.error(`Could not disconnect ${getServiceConfig(name).displayName}`, String(err))
  }
}

async function activateAccount(accountId: number) {
  try {
    await setActiveAccount(accountId)
    await loadServicesAndAccounts()
  } catch (err) {
    console.error('Failed to activate account:', err)
    toast.error('Could not switch to this account', String(err))
  }
}

// S-30: mismo borrado que Accounts (`delete_account`): cancela descargas y
// sync en curso de la cuenta y deja elegir si también se borra el audio.
const accountToRemove = ref<{ id: number; label: string } | null>(null)
const removingAccount = ref(false)

function openRemoveDialog(account: Account) {
  accountToRemove.value = { id: account.id, label: formatAccountLabel(account) }
}

async function confirmRemoveAccount(deleteAudio: boolean) {
  if (!accountToRemove.value || removingAccount.value) return
  removingAccount.value = true
  try {
    const summary = await deleteAccount(accountToRemove.value.id, deleteAudio)
    toast.success(
      deleteAudio
        ? `Account deleted; ${summary?.audio_files_deleted ?? 0} audio file(s) removed`
        : 'Account deleted. Canonical tracks, sources and downloaded files were kept',
    )
    accountToRemove.value = null
    await loadServicesAndAccounts()
  } catch (err) {
    console.error('Failed to delete account:', err)
    toast.error('Could not remove the account', String(err))
  } finally {
    removingAccount.value = false
  }
}

async function handleReauth(serviceIdOrName?: string | number) {
  const name = resolveServiceName(serviceIdOrName)
  if (!name) return
  try {
    // Reautenticar usa el mismo webview por intento (issue #84): el artefacto
    // reemplaza las credenciales sin tocar la cuenta ni su biblioteca.
    const outcome = await runLogin(name)
    if (outcome === 'completed') {
      await loadServicesAndAccounts()
    } else if (outcome === 'failed') {
      toast.error(`Could not sign in to ${getServiceConfig(name).displayName} again`, 'The sign-in window reported an error. Try again.')
    }
  } catch (err) {
    console.error(`Failed to re-authenticate ${name}:`, err)
    toast.error(`Could not sign in to ${getServiceConfig(name).displayName} again`, String(err))
  }
}

async function handleToggleEnabled(serviceIdOrName: string | number, enabled: boolean) {
  const name = resolveServiceName(serviceIdOrName)
  if (!name || !supportsDownload(name) || !disabledDownloadsLoaded.value) return

  const next = disabledDownloads.value.filter(service => service !== name)
  if (!enabled) next.push(name)
  disabledDownloads.value = next
  const seq = ++disabledSaveSeq
  const save = disabledSaveQueue.then(() => saveSetting(DISABLED_DOWNLOADS_KEY, next.join(',')))
  disabledSaveQueue = save.catch(() => {})
  try {
    await save
    confirmedDisabledDownloads = next
  } catch (err) {
    // Con otro guardado detrás, ese lleva la lista entera: no se toca la pantalla.
    if (seq === disabledSaveSeq) disabledDownloads.value = confirmedDisabledDownloads
    console.error(`Failed to save the download switch for ${name}:`, err)
    toast.error(`Could not ${enabled ? 'enable' : 'disable'} ${getServiceConfig(name).displayName}`, String(err))
  }
}

// SP-05: Safely handle auto import toggle for services without service_preferences row
async function handleToggleAutoImport(serviceIdOrName: string | number, enabled: boolean) {
  const name = resolveServiceName(serviceIdOrName)
  if (!name) return
  const pref = syncSettings.servicePreferences.value.find(
    p => p.service_name.toLowerCase() === name
  )
  if (!pref) {
    serviceAutoImportOverrides.value[name] = enabled
    return
  }
  try {
    await syncSettings.updateAutoImport(name, enabled)
  } catch (err) {
    console.error(`Failed to toggle auto import for ${name}:`, err)
    toast.error('Could not save auto-import', String(err))
  }
}

function formatServiceName(name: string): string {
  return getServiceConfig(name).displayName;
}

async function movePriorityUp(index: number) {
  if (index <= 0) return
  const newPreferences = [...orderedServicePreferences.value]
  const temp = newPreferences[index]
  newPreferences[index] = newPreferences[index - 1]
  newPreferences[index - 1] = temp
  const newOrder = newPreferences.map(p => p.service_name)
  await syncSettings.reorderPriorities(newOrder)
}

async function movePriorityDown(index: number) {
  if (index >= orderedServicePreferences.value.length - 1) return
  const newPreferences = [...orderedServicePreferences.value]
  const temp = newPreferences[index]
  newPreferences[index] = newPreferences[index + 1]
  newPreferences[index + 1] = temp
  const newOrder = newPreferences.map(p => p.service_name)
  await syncSettings.reorderPriorities(newOrder)
}

const draggingPriorityIndex = ref<number | null>(null)

function handleDragStart(fromIndex: number) {
  draggingPriorityIndex.value = fromIndex
}

// SP-01: Allow dragover dropEffect='move' on Windows WebView2
function handleContainerDragOver(e: DragEvent) {
  if (e.dataTransfer) {
    e.dataTransfer.dropEffect = 'move'
  }
}

async function handleDragReorder(toIndex: number) {
  const fromIndex = draggingPriorityIndex.value
  draggingPriorityIndex.value = null
  if (fromIndex === null || fromIndex === toIndex) return
  if (toIndex < 0 || toIndex >= orderedServicePreferences.value.length) return
  const newPreferences = [...orderedServicePreferences.value]
  const [moved] = newPreferences.splice(fromIndex, 1)
  newPreferences.splice(toIndex, 0, moved)
  await syncSettings.reorderPriorities(newPreferences.map(p => p.service_name))
}

async function handleServiceConnected() {
  showServiceModal.value = false
  await loadServicesAndAccounts()
}

// Cuentas conectadas o desconectadas en Accounts mientras Settings seguía retenida.
useRefreshOnReactivate(loadServicesAndAccounts)

onMounted(async () => {
  await loadServicesAndAccounts()
  if (syncSettings.servicePreferences.value.length === 0) {
    await syncSettings.loadSettings()
  }
})
</script>
