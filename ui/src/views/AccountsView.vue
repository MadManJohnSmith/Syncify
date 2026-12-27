<template>
  <div class="accounts-page h-full flex flex-col bg-base overflow-hidden">
    
    <!-- Page Header -->
    <div class="page-top">
      <PageHeader
        :icon="ICONS.nav.accounts"
        eyebrow="Sync & Transfer"
        title="Accounts"
        subtitle="Manage your linked services and local library paths"
      >
        <template #badges>
          <AppBadge v-if="!accountsNeverLoaded" :tone="connectedServiceCount > 0 ? 'ok' : 'neutral'" data-testid="accounts-online-badge">
            {{ connectedServiceCount }} / {{ services.length }} Online
          </AppBadge>
        </template>
        <template #actions>
          <div role="tablist" aria-label="Accounts sections" class="view-tabs">
            <button
              v-for="tab in accountTabs"
              :id="`accounts-tab-${tab.id}`"
              :key="tab.id"
              type="button"
              role="tab"
              :aria-selected="activeSection === tab.id"
              :aria-controls="`accounts-${tab.id}`"
              :data-testid="`accounts-tab-${tab.id}`"
              class="view-tab target-min"
              @click="activeSection = tab.id"
            >
              {{ tab.label }}
              <span v-if="tab.count !== null" class="view-tab__count">({{ tab.count }})</span>
            </button>
          </div>
          <button
            type="button"
            class="btn btn--compact btn--secondary"
            data-testid="accounts-sync-all"
            :disabled="connectedServiceCount === 0 || syncingAllServices"
            @click="syncAllServices"
          >
            <span class="material-symbols-outlined" :class="{ 'animate-spin': syncingAllServices }">sync</span>
            {{ syncingAllServices ? 'Syncing…' : 'Sync all' }}
          </button>
          <button
            @click="showSpotifyApiModal = true"
            class="btn btn--compact btn--secondary"
            title="Configure Spotify API credentials"
          >
            <span class="material-symbols-outlined">key</span>
            Spotify Credentials
          </button>
          <button
            @click="showServiceModal = true"
            class="btn btn--compact btn--primary"
          >
            <span class="material-symbols-outlined">add</span>
            Add Connection
          </button>
        </template>
      </PageHeader>

    </div>

    <!-- Scrollable Content -->
    <div class="page-body flex-1 overflow-y-auto custom-scrollbar">

      <!-- Connected Services Section (C-01: visible directly on enter) -->
      <section v-show="activeSection === 'services'" id="accounts-services" role="tabpanel" aria-labelledby="accounts-tab-services" class="mb-10">
        <!-- Cero cuentas es un estado vacío, no un wizard (ADR-0007, decisión 15).
             Las seis tarjetas se renderizan debajo desde el catálogo de servicios
             del backend; cada una ofrece su botón Connect. El titular de la
             sección solo tiene sentido cuando hay algo conectado. -->
        <h2 v-if="rawAccounts.length > 0" class="text-xl font-semibold text-ink mb-4">Connected Services</h2>
        <!-- #894: «no se pudo leer» no es «no hay cuentas». El error se queda en
             la vista hasta que una lectura termina bien; lo ya cargado sigue abajo. -->
        <ErrorMessage
          v-if="accountsError"
          data-testid="accounts-load-error"
          class="mb-4"
          :title="accountsNeverLoaded
            ? 'Could not load your accounts. This does not mean they were removed.'
            : 'Could not refresh your accounts. Showing them as they last loaded.'"
          :message="accountsError"
          retry-label="Retry"
          retry-testid="accounts-load-retry"
          @retry="fetchData"
        />
        <div v-else-if="!isLoading && rawAccounts.length === 0" data-testid="accounts-empty-state" class="mb-4">
          <EmptyState
            compact
            :icon="ICONS.nav.accounts"
            title="No services connected yet"
            hint="Choose one of the six services below to sign in. The login opens inside Syncify; no separate setup is needed."
          />
        </div>

        <!-- Reconectar sin duplicar (issue #94, ADR-0007 decisión 13): tras un
             login, explica si se actualizó una cuenta existente o se añadió una
             nueva, y ofrece abrir su ficha. -->
        <div
          v-if="loginResolution"
          data-testid="login-resolution-notice"
          :data-outcome="loginResolution.outcome"
          role="status"
          :class="[
            'mb-4 rounded-xl border px-4 py-3 flex items-start gap-3',
            loginResolution.outcome === 'reconnected' ? 'border-accent/30 bg-accent-soft' : 'border-ok/30 bg-ok/10',
          ]"
        >
          <span class="material-symbols-outlined text-[20px] text-accent">
            {{ loginResolution.outcome === 'reconnected' ? 'sync_saved_locally' : 'person_add' }}
          </span>
          <div class="flex-1 min-w-0">
            <p class="text-sm font-medium text-ink">
              {{ loginResolution.outcome === 'reconnected' ? 'Existing account reconnected' : 'New account added' }}
            </p>
            <p class="text-xs text-ink-2 mt-1" data-testid="login-resolution-message">{{ loginResolution.message }}</p>
          </div>
          <div class="flex items-center gap-2 shrink-0">
            <button
              type="button"
              data-testid="login-resolution-open"
              class="min-h-8 px-3 py-1 rounded-lg text-xs font-medium bg-accent text-on-accent hover:bg-accent-hover transition-colors"
              @click="openLoginResolutionAccount"
            >
              Open account
            </button>
            <button
              type="button"
              data-testid="login-resolution-dismiss"
              aria-label="Dismiss"
              class="inline-flex h-8 w-8 items-center justify-center rounded-lg text-ink-3 hover:bg-elevated hover:text-ink transition-colors"
              @click="loginResolution = null"
            >
              <span class="material-symbols-outlined text-[18px]">close</span>
            </button>
          </div>
        </div>

        <div class="service-cards fluid-gap">
          
          <!-- Service Card Component -->
          <div 
            v-for="service in services" 
            :key="service.id"
            :data-testid="`service-card-${service.id}`"
            :aria-current="selectedServiceId === service.id ? 'true' : undefined"
            @click="selectedServiceId = service.id"
            :class="[
              'service-card group relative rounded-xl border bg-surface fluid-panel-pad transition-colors',
              selectedServiceId === service.id ? 'ring-2 ring-accent/60' : '',
              service.status === 'connected' ? 'border-line hover:border-accent/50' :
              service.status === 'expiring' ? 'border-warn/50' :
              'border-dashed border-line'
            ]"
          >
            <StretchedButton
              :label="`Select ${service.name} service`"
              :pressed="selectedServiceId === service.id"
              rounded-class="rounded-xl"
            />
            <!-- Spotify API Key button (C-02) -->
            <button
              v-if="service.id === 'spotify'"
              type="button"
              @click.stop="showSpotifyApiModal = true"
              class="absolute top-4 right-12 z-10 inline-flex h-8 w-8 items-center justify-center rounded-lg text-ink-3 hover:bg-elevated hover:text-accent transition-colors opacity-0 group-hover:opacity-100 focus-visible:opacity-100"
              title="Spotify API credentials"
              aria-label="Spotify API credentials"
            >
              <span class="material-symbols-outlined text-[18px]" aria-hidden="true">key</span>
            </button>

            <!-- Settings gear icon -->
            <button v-if="service.status !== 'disconnected'" type="button" @click.stop="openServiceSettings(service)" title="Service settings" aria-label="Service settings" class="absolute top-4 right-4 z-10 inline-flex h-8 w-8 items-center justify-center rounded-lg text-ink-3 hover:bg-elevated hover:text-ink transition-colors opacity-0 group-hover:opacity-100 focus-visible:opacity-100">
              <span class="material-symbols-outlined text-[18px]" aria-hidden="true">settings</span>
            </button>

            <!-- Service Header -->
            <div class="flex items-center gap-4 mb-5">
              <div :class="['h-14 w-14 flex items-center justify-center rounded-2xl text-2xl shrink-0', service.bgClass]">
                <ServiceLogo :service="service.id" size="xl" :fallback-icon="service.icon" />
              </div>
              <div>
                <h3 class="font-semibold text-ink text-lg">{{ service.name }}</h3>
                <div class="flex items-center gap-2 mt-1">
                  <AppBadge
                    :tone="service.status === 'connected' ? 'ok' : service.status === 'expiring' ? 'warn' : service.status === 'invalid' ? 'error' : 'neutral'"
                    :icon="service.status === 'connected' ? ICONS.status.success : service.status === 'expiring' ? ICONS.status.warning : service.status === 'invalid' ? ICONS.status.error : null"
                  >
                    {{ service.status === 'connected' ? 'Connected' : service.status === 'expiring' ? 'Session Expiring' : service.status === 'invalid' ? 'Reconnect Required' : 'Not Connected' }}
                  </AppBadge>
                </div>
              </div>
            </div>
            
            <!-- Stats (if connected) -->
            <div v-if="service.status === 'connected'" class="mb-5">
              <!-- Active-account totals: full real number for that account. Tracks repeated in
                   other accounts/services are not subtracted. Details: useAccountsStatus.ts → services. -->
              <div class="grid grid-cols-3 gap-2 mb-3 rounded-xl bg-lowest border border-line/70 p-2 tabular-nums">
                <div class="text-center p-2 rounded-lg">
                  <div class="flex items-center justify-center gap-1 mb-1">
                    <span class="material-symbols-outlined text-[16px] text-ink-3">music_note</span>
                  </div>
                  <p class="text-sm font-semibold text-ink">{{ service.importedTracks }}</p>
                  <p class="text-label-sm text-ink-2 uppercase">Total Imported</p>
                  <!-- "Reported favorites" is the provider-declared total (snapshot), not what was imported. -->
                  <p class="text-label-sm text-ink-2">Reported favorites: {{ service.reportedTracks }}</p>
                </div>
                <div class="text-center p-2 rounded-lg">
                  <div class="flex items-center justify-center gap-1 mb-1">
                    <span class="material-symbols-outlined text-[16px] text-ink-3">queue_music</span>
                  </div>
                  <p class="text-sm font-semibold text-ink">{{ service.playlists }}</p>
                  <p class="text-label-sm text-ink-2 uppercase">Playlists</p>
                </div>
                <div class="text-center p-2 rounded-lg">
                  <div class="flex items-center justify-center gap-1 mb-1">
                    <span class="material-symbols-outlined text-[16px] text-ink-3">favorite</span>
                  </div>
                  <p class="text-sm font-semibold text-ink">{{ service.favoriteTracks }}</p>
                  <p class="text-label-sm text-ink-2 uppercase">Favorites</p>
                </div>
              </div>
              <p class="text-xs text-ink-2 text-center">Last synced: {{ service.lastSync }}</p>
              <!-- Apple Music: iCloud Music Library actionable hint (C-10) -->
              <div v-if="service.id === 'apple_music' && service.importedTracks === '0' && service.lastSync !== 'Never'" class="mt-3 p-2.5 bg-warn/10 border border-warn/20 rounded-lg text-left">
                <div class="flex items-start gap-2 text-xs text-warn leading-tight">
                  <span class="material-symbols-outlined text-[15px] shrink-0 mt-0.5">info</span>
                  <div>
                    <span>Apple Music sync requires enabling "Sync Library" in your Music or iTunes app.</span>
                      <a
                        href="https://support.apple.com/HT204926"
                        target="_blank"
                        rel="noopener noreferrer"
                        class="relative z-10 inline-flex items-center gap-0.5 text-xs text-accent-ink hover:underline font-medium ml-1"
                      >
                      Official Apple guide <span class="material-symbols-outlined text-[12px]">open_in_new</span>
                    </a>
                  </div>
                </div>
              </div>
            </div>

            <!-- Session expiring message -->
            <div v-else-if="service.status === 'expiring'" class="mb-5">
              <div class="p-3 bg-warn/10 border border-warn/20 rounded-lg">
                <p class="text-xs text-warn">Your session will expire soon. Please re-authenticate to continue syncing.</p>
              </div>
            </div>

            <!-- Session invalid message -->
            <div v-else-if="service.status === 'invalid'" class="mb-5">
              <div class="p-3 bg-error/10 border border-error/20 rounded-lg" role="alert">
                <div class="flex items-start gap-2">
                  <span class="material-symbols-outlined text-[16px] text-error shrink-0 mt-0.5">error</span>
                  <div class="min-w-0">
                    <p class="text-xs text-error font-medium">{{ service.name }} needs reauthentication</p>
                    <!-- LAST_AUTH_ERROR is intentionally NOT rendered in full: the backend
                         stores raw provider strings that may embed credentials or cookies.
                         Only a safe classification plus the reconnect CTA is shown here. -->
                    <p class="text-xs text-ink-2 mt-1">The linked account can no longer access {{ service.name }}. Reconnect to keep syncing.</p>
                    <div class="mt-2 relative z-10">
                      <button
                        type="button"
                        @click.stop="reconnectService(service.id)"
                        :disabled="authLoading !== null"
                        class="min-h-8 px-2.5 py-1 rounded-md bg-error/10 text-error text-xs font-medium hover:bg-error/20 transition-colors"
                      >
                        Reconnect {{ service.name }}
                      </button>
                    </div>
                  </div>
                </div>
              </div>
            </div>

            <!-- Cuentas vinculadas (#801): una fila compacta por cuenta con lo
                 esencial (nombre, estado y un icono de aviso). Cifras, fechas,
                 avisos largos y acciones viven en el modal de detalles. -->
            <div
              v-if="service.accounts.length"
              class="relative z-10 mb-4 space-y-2"
              :data-testid="`account-list-${service.id}`"
            >
              <div
                v-for="account in orderedAccounts(service.accounts)"
                :key="account.id"
                :class="[
                  'relative flex cursor-pointer items-center gap-2 rounded-lg border px-2.5 py-2 text-sm transition-colors hover:border-accent/40',
                  account.is_active
                    ? 'border-accent/40 bg-accent-soft'
                    : 'border-transparent bg-elevated',
                  accountState(account) === 'archived' ? 'border-dashed border-line/60 bg-shell/40' : '',
                  account.credentials_invalid ? 'ring-1 ring-error/40' : ''
                ]"
                :data-testid="`account-row-${account.id}`"
                :data-active="account.is_active ? 'true' : 'false'"
                :data-state="accountState(account)"
                :data-invalid="account.credentials_invalid ? 'true' : 'false'"
                :data-no-streaming="account.streaming_entitled === false ? 'true' : 'false'"
                @click="openAccountDetails(service.id, account.id)"
              >
                <StretchedButton
                  :label="`Open details for ${formatAccountLabel(account)}`"
                  rounded-class="rounded-lg"
                />
                <span
                  role="img"
                  :title="accountStatusIndicator(account).label"
                  :aria-label="accountStatusIndicator(account).label"
                  :data-testid="`account-status-${account.id}`"
                  :data-status="accountStatusIndicator(account).tone"
                  :class="[
                    'material-symbols-outlined shrink-0 text-[18px]',
                    accountStatusIndicator(account).tone === 'error' ? 'text-error'
                      : accountStatusIndicator(account).tone === 'warning' ? 'text-warn'
                      : accountStatusIndicator(account).tone === 'ok' ? 'text-ok'
                      : 'text-ink-2'
                  ]"
                >{{ accountStatusIndicator(account).icon }}</span>
                <div class="min-w-0 flex-1 truncate font-medium text-ink">
                  <span class="relative z-10 max-w-full" @click.stop><AccountEmail :text="formatAccountLabel(account)" :account="account" /></span>
                  <span v-if="accountLabelCollision(service.accounts, account)" class="ml-1 text-xs text-ink-2">(account {{ account.id }})</span>
                </div>
                <div class="flex shrink-0 items-center gap-2">
                  <span
                    v-if="isAccountBusy(account.id)"
                    class="material-symbols-outlined animate-spin text-[14px] text-ink-2"
                    role="status"
                    aria-label="Working…"
                    :data-testid="`account-row-busy-${account.id}`"
                  >progress_activity</span>
                  <AppBadge
                    v-if="accountState(account) === 'archived'"
                    tone="neutral"
                    data-testid="account-state-badge"
                  >Archived</AppBadge>
                  <AppBadge
                    v-else-if="accountState(account) === 'disabled'"
                    tone="warn"
                    data-testid="account-state-badge"
                  >Disabled</AppBadge>
                  <AppBadge
                    v-else-if="account.is_active"
                    tone="ok"
                  >Active</AppBadge>
                  <AppBadge
                    v-if="account.credentials_invalid"
                    tone="error"
                  >Reauth</AppBadge>
                  <button
                    type="button"
                    class="relative z-10 flex min-h-8 items-center gap-1 rounded px-2 py-1 text-xs text-ink-2 hover:bg-elevated hover:text-accent transition-colors"
                    :data-testid="`account-details-${account.id}`"
                    :aria-label="`Details for ${formatAccountLabel(account)}`"
                    title="Account details"
                    @click.stop="openAccountDetails(service.id, account.id)"
                  >
                    <span class="material-symbols-outlined text-[16px]" aria-hidden="true">info</span>
                    Details
                  </button>
                </div>
              </div>
            </div>

            <!-- No account linked yet: the only action is connecting. -->
            <p v-else class="mb-4 text-xs text-ink-2">No account connected yet.</p>

            <!-- Actions -->
            <div class="relative z-10 flex flex-wrap items-center gap-2">
              <template v-if="service.status === 'connected'">
                <button
                  @click="importFromService(service.id)"
                  :disabled="syncingServices[service.id]"
                  title="Sync full catalog"
                  :class="['btn btn--primary btn--compact flex-1', syncingServices[service.id] && 'cursor-wait']"
                >
                  <span v-if="syncingServices[service.id]" class="material-symbols-outlined animate-spin">sync</span>
                  <span v-else class="material-symbols-outlined">sync</span>
                  {{ syncingServices[service.id] ? 'Syncing...' : 'Sync' }}
                </button>
                <button
                  v-if="service.id === 'qobuz'"
                  @click="importQobuzPurchases"
                  :disabled="syncingServices[service.id]"
                  class="btn btn--compact btn--secondary"
                  title="Import your Qobuz purchases into the library"
                >
                  Purchases
                </button>
                <button
                  @click="disconnectService(service.id)"
                  :disabled="authLoading !== null"
                  class="btn btn--secondary btn--compact"
                  title="Disconnect account"
                >
                  {{ authLoading === service.id ? 'Disconnecting...' : 'Disconnect' }}
                </button>
                <!-- Multi-account: link another account for the same service. -->
                <button
                  @click="connectServiceFromCard(service.id)"
                  :disabled="authLoading !== null"
                  class="btn btn--secondary btn--compact"
                  title="Link another account for this service"
                >
                  <span class="material-symbols-outlined">add</span>
                  Add account
                </button>
              </template>
              <template v-else-if="service.status === 'expiring' || service.status === 'invalid'">
                <button 
                  @click="reconnectService(service.id)"
                  :disabled="authLoading !== null"
                  :class="[
                    'btn btn--compact flex-1',
                    service.status === 'invalid' ? 'btn--danger-solid' : 'bg-warn text-on-accent hover:bg-warn/90'
                  ]"
                >
                  <span v-if="authLoading === service.id" class="material-symbols-outlined animate-spin">sync</span>
                  <span v-else class="material-symbols-outlined">refresh</span>
                  {{ authLoading === service.id ? 'Connecting...' : 'Reconnect' }}
                </button>
              </template>
              <template v-else>
                <button 
                  @click="connectServiceFromCard(service.id)"
                  :disabled="authLoading !== null"
                  :data-testid="`connect-service-${service.id}`"
                  class="btn btn--primary btn--compact flex-1"
                >
                  <span v-if="authLoading === service.id" class="material-symbols-outlined animate-spin">sync</span>
                  <span v-else class="material-symbols-outlined">link</span>
                  {{ authLoading === service.id ? 'Connecting...' : 'Connect' }}
                </button>
              </template>
              <!-- #486: salida explícita mientras la ventana de login está abierta. -->
              <button
                v-if="authLoading === service.id && activeLoginProfileKey"
                type="button"
                @click="cancelActiveLogin"
                :data-testid="`cancel-login-${service.id}`"
                class="btn btn--ghost btn--compact"
              >
                Cancel
              </button>
            </div>
            <!-- #546/#800: login PKCE de Tidal en el navegador del sistema; se termina pegando la dirección final -->
            <TidalLoginPanel
              v-if="service.id === 'tidal' && authLoading === 'tidal' && activeLoginProfileKey"
              :key="activeLoginProfileKey"
              :profile-key="activeLoginProfileKey"
            />
          </div>

          <!-- MusicBrainz (Stitch 08): no es una cuenta, es el motor de enriquecimiento. -->
          <div
            class="service-card rounded-xl border border-line bg-surface fluid-panel-pad"
            data-testid="musicbrainz-card"
          >
            <div class="flex items-center gap-4 mb-5">
              <div class="h-14 w-14 flex items-center justify-center rounded-2xl bg-elevated shrink-0">
                <span class="material-symbols-outlined text-2xl text-ink-2" aria-hidden="true">fingerprint</span>
              </div>
              <div>
                <h3 class="font-semibold text-ink text-lg">MusicBrainz</h3>
                <div class="flex items-center gap-2 mt-1">
                  <AppBadge :tone="enrichmentRunning ? 'accent' : 'neutral'" data-testid="musicbrainz-status">
                    {{ enrichmentRunning ? `Enriching ${enrichmentPercent}%` : 'Idle' }}
                  </AppBadge>
                  <AppBadge tone="neutral">Metadata &amp; ISRC</AppBadge>
                </div>
              </div>
            </div>
            <div
              v-if="enrichmentJob"
              class="grid grid-cols-3 gap-2 rounded-xl bg-lowest border border-line/70 p-2 tabular-nums"
              data-testid="musicbrainz-stats"
            >
              <div class="text-center p-2">
                <p class="text-sm font-semibold text-ink">{{ enrichmentJob.processedTracks }}</p>
                <p class="text-label-sm text-ink-2 uppercase">Processed</p>
              </div>
              <div class="text-center p-2">
                <p class="text-sm font-semibold text-ink">{{ enrichmentJob.modifiedTracks }}</p>
                <p class="text-label-sm text-ink-2 uppercase">Enriched</p>
              </div>
              <div class="text-center p-2">
                <p class="text-sm font-semibold text-ink">{{ enrichmentJob.failedTracks }}</p>
                <p class="text-label-sm text-ink-2 uppercase">Failed</p>
              </div>
            </div>
            <p v-else class="text-xs text-ink-2" data-testid="musicbrainz-empty">
              No enrichment run yet. Start one from Metadata.
            </p>
          </div>

        </div>

        <!-- Cuenta seleccionada (Stitch 08): resumen y acciones del servicio elegido. -->
        <div
          v-if="selectedServiceCard"
          class="mt-4 flex flex-wrap items-center gap-x-6 gap-y-2 rounded-xl border border-line bg-surface px-4 py-3 text-sm"
          data-testid="selected-account-panel"
        >
          <span class="text-ink">
            Selected: <strong data-testid="selected-account-name">{{ selectedServiceCard.name }}</strong>
            <span v-if="selectedAccountLabel" class="text-ink-2"> ({{ selectedAccountLabel }})</span>
          </span>
          <template v-if="selectedServiceCard.status === 'connected'">
            <span class="text-ink-2">Playlists: <strong class="text-ink" data-testid="selected-account-playlists">{{ selectedServiceCard.playlists }}</strong></span>
            <span class="text-ink-2">Favorites: <strong class="text-ink" data-testid="selected-account-favorites">{{ selectedServiceCard.favoriteTracks }}</strong></span>
            <span class="ml-auto flex items-center gap-2">
              <!-- Pruebas v0.6.6: botón partido como el de descarga; la
                   flecha ofrece sincronizar todas las cuentas activas. -->
              <SplitActionButton
                testid="selected-account-sync"
                button-class="btn btn--compact btn--secondary"
                menu-label="More sync options"
                :disabled="syncingServices[selectedServiceCard.id] || syncingAllServices"
                :options="[{ id: 'all', label: 'Sync all participating accounts', description: 'The active account of each service, unless paused in its Sync profile' }]"
                @primary="importFromService(selectedServiceCard.id)"
                @choose="syncAllServices"
              >
                {{ syncingAllServices ? 'Syncing all…' : 'Sync now' }}
              </SplitActionButton>
              <button
                type="button"
                class="btn btn--compact btn--danger"
                data-testid="selected-account-disconnect"
                :disabled="authLoading !== null"
                @click="disconnectService(selectedServiceCard.id)"
              >
                Disconnect
              </button>
            </span>
          </template>
          <span v-else-if="selectedServiceCard.status === 'invalid'" class="text-error" data-testid="selected-account-invalid">Session no longer valid. Use Reconnect on its card.</span>
          <span v-else class="text-ink-2" data-testid="selected-account-disconnected">Not connected. Use Connect on its card.</span>
        </div>
      </section>

      <!-- Import Tools Section -->
      <section v-show="activeSection === 'import'" id="accounts-import" role="tabpanel" aria-labelledby="accounts-tab-import" class="import-tools mb-10">
        <h2 class="text-xl font-semibold text-ink mb-4">Import Tools</h2>
        
        <div class="accounts-two-col fluid-gap">
          
          <!-- Import from URL (C-03 & C-04) -->
          <div class="import-card url-import fluid-panel-pad rounded-xl border border-line bg-surface">
            <div class="flex items-center gap-4 mb-4">
              <div class="h-12 w-12 rounded-xl bg-accent-soft text-accent flex items-center justify-center">
                <span class="material-symbols-outlined text-[28px]">link</span>
              </div>
              <div>
                <h3 class="font-semibold text-ink">Import from URL</h3>
                <p class="text-sm text-ink-2">Import individual tracks into the download queue from streaming URLs</p>
              </div>
            </div>

            <div class="space-y-3">
              <div class="relative">
                <input
                  v-model="importUrl"
                  type="text"
                  placeholder="Paste Spotify, Qobuz, Tidal, or Deezer track URL..."
                  class="w-full px-4 py-3 bg-lowest border border-line rounded-lg text-ink placeholder:text-ink-3 focus:outline-none focus:ring-2 focus:ring-accent/50 text-sm"
                  :disabled="importUrlLoading"
                  @keyup.enter="handleImportUrl"
                >
              </div>
              <p class="text-xs text-ink-2">e.g., https://open.spotify.com/track/4cOdK2wGLETKBW3PvgPWqT</p>

              <div class="flex items-center justify-between flex-wrap gap-2">
                <div class="flex items-center gap-2">
                  <span class="text-xs text-ink-2 font-medium">Supported:</span>
                  <div class="flex flex-wrap gap-2">
                    <span class="inline-flex items-center gap-1 px-2 py-0.5 rounded text-xs bg-lowest text-ink-2 border border-line font-medium">
                      <span class="text-provider-spotify text-xs">●</span> Spotify
                    </span>
                    <span class="inline-flex items-center gap-1 px-2 py-0.5 rounded text-xs bg-lowest text-ink-2 border border-line font-medium">
                      <span class="text-provider-qobuz text-xs">●</span> Qobuz
                    </span>
                    <span class="inline-flex items-center gap-1 px-2 py-0.5 rounded text-xs bg-lowest text-ink-2 border border-line font-medium">
                      <span class="text-provider-tidal text-xs">●</span> Tidal
                    </span>
                    <span class="inline-flex items-center gap-1 px-2 py-0.5 rounded text-xs bg-lowest text-ink-2 border border-line font-medium">
                      <span class="text-provider-deezer text-xs">●</span> Deezer
                    </span>
                  </div>
                </div>
                <button
                  @click="handleImportUrl"
                  :disabled="!importUrl || importUrlLoading"
                  class="btn btn--primary btn--compact"
                >
                  <span v-if="importUrlLoading" class="material-symbols-outlined animate-spin">sync</span>
                  {{ importUrlLoading ? 'Importing...' : 'Import' }}
                </button>
              </div>
            </div>
          </div>

          <!-- Import from File (C-05: Documented formats and standard) -->
          <div class="import-card file-import fluid-panel-pad rounded-xl border border-line bg-surface">
            <div class="flex items-center gap-4 mb-4">
              <div class="h-12 w-12 rounded-xl bg-accent-soft text-accent flex items-center justify-center">
                <span class="material-symbols-outlined text-[28px]">description</span>
              </div>
              <div>
                <h3 class="font-semibold text-ink">Import from File</h3>
                <p class="text-sm text-ink-2">Import playlists from standard M3U, CSV, or text files</p>
              </div>
            </div>

            <div
              @dragover.prevent="isDragging = true"
              @dragleave="isDragging = false"
              @drop.prevent="handleFileDrop"
              :class="[
                'drag-drop-area relative p-6 border-2 border-dashed rounded-xl bg-lowest text-center cursor-pointer transition-colors',
                isDragging ? 'border-accent bg-accent-soft' : 'border-line hover:border-accent/50'
              ]"
              @click="triggerFileInput"
            >
              <StretchedButton
                label="Import playlist file: drag file here or click to browse"
                rounded-class="rounded-xl"
                @click.stop="triggerFileInput"
              />
              <input ref="fileInput" type="file" accept=".csv,.m3u,.m3u8,.txt" class="hidden" @change="handleFileSelect">
              <span class="material-symbols-outlined text-[32px] text-ink-3 mb-2" aria-hidden="true">cloud_upload</span>
              <p class="text-sm text-ink-2 mb-1">Drag file here or click to browse</p>
              <p class="text-xs text-ink-2">M3U, M3U8, CSV, TXT (up to 10MB)</p>
            </div>

            <!-- Explicit format documentation and standard (C-05) -->
            <div class="mt-4 p-3 bg-lowest rounded-lg border border-line text-xs space-y-2 text-left">
              <div class="font-semibold text-ink flex items-center gap-2">
                <span class="material-symbols-outlined text-[16px] text-accent">info</span>
                Supported formats and standards
              </div>
              <ul class="space-y-1 text-ink-2 text-label-sm leading-relaxed">
                <li><strong class="text-ink">M3U / M3U8</strong>: Extended M3U standard (<code class="text-accent-ink font-mono text-label-sm">#EXTINF:duration,Artist - Title</code>) or a list of local audio file paths.</li>
                <li><strong class="text-ink">CSV</strong> (RFC 4180): With header (<code class="text-accent-ink font-mono text-label-sm">title, artist, isrc, path</code>) or without header (<code class="text-accent-ink font-mono text-label-sm">Title, Artist</code>).</li>
                <li><strong class="text-ink">TXT</strong>: One track per line as <code class="text-accent-ink font-mono text-label-sm">Artist - Title</code> or a local file path.</li>
              </ul>
              <p class="text-label-sm text-ink-2">
                Tracks are matched automatically against your local library by exact ISRC, download path, or exact title-and-artist match.
              </p>
            </div>

            <div class="mt-3 flex justify-end">
              <button @click="triggerFileInput" class="btn btn--secondary btn--compact">
                Browse Files
              </button>
            </div>
          </div>
          
        </div>
      </section>

      <!-- Local Library Section -->
      <section v-show="activeSection === 'local'" id="accounts-local" role="tabpanel" aria-labelledby="accounts-tab-local" class="local-library">
        <div class="flex items-center justify-between mb-4">
          <h2 class="text-xl font-semibold text-ink">Local Library</h2>
          <span class="text-sm text-ink-2">{{ libraryPaths.length }} folder{{ libraryPaths.length !== 1 ? 's' : '' }}</span>
        </div>
        
        <div class="rounded-xl border border-line bg-surface overflow-hidden">
          <!-- Empty State -->
          <div v-if="libraryPaths.length === 0" class="p-8 text-center" data-testid="library-paths-empty">
            <span class="material-symbols-outlined text-4xl text-ink-3 mb-2">folder_off</span>
            <p class="text-sm font-medium text-ink-2 mb-1">No library folders configured</p>
            <p class="text-xs text-ink-2">Add a local music folder to scan and index your audio files</p>
          </div>

          <!-- Path Items -->
          <div 
            v-for="path in libraryPaths" 
            :key="path.id"
            class="library-path flex items-center justify-between p-5 border-b border-line/50 last:border-0 hover:bg-elevated/40 transition-colors"
          >
            <div class="flex min-w-0 flex-1 items-center gap-4">
              <div class="h-11 w-11 shrink-0 flex items-center justify-center rounded-xl bg-info/10 text-info">
                <span class="material-symbols-outlined text-[24px]">folder</span>
              </div>
              <div class="flex min-w-0 flex-col">
                <span class="truncate text-sm font-medium text-ink font-mono" :title="path.path" data-testid="library-path-name">{{ path.path }}</span>
                <div class="flex flex-wrap items-center gap-x-3 gap-y-1 mt-1">
                  <span class="text-xs text-ink-2">{{ path.tracks }} {{ path.tracks === '1' ? 'track' : 'tracks' }} in library</span>
                  <span class="text-label-sm text-ink-3">•</span>
                  <span :class="['flex items-center gap-1 text-xs', path.status === 'scanned' ? 'text-ok' : 'text-warn']">
                    <span class="w-2 h-2 rounded-full" :class="path.status === 'scanned' ? 'bg-ok' : 'bg-warn'"></span>
                    {{ path.status === 'scanned' ? 'Scanned' : 'Needs Scan' }}
                  </span>
                  <span class="text-label-sm text-ink-3">•</span>
                  <span class="text-xs text-ink-2">Last scan: {{ path.lastScan }}</span>
                </div>
              </div>
            </div>
            
            <div class="flex shrink-0 items-center gap-1">
              <button @click="rescanPath(path)" class="inline-flex h-8 w-8 items-center justify-center text-ink-3 hover:text-accent hover:bg-accent-soft rounded-lg transition-colors" title="Rescan">
                <span class="material-symbols-outlined text-[20px]">sync</span>
              </button>
              <button @click="removePath(path)" class="inline-flex h-8 w-8 items-center justify-center text-ink-3 hover:text-error hover:bg-error/10 rounded-lg transition-colors" title="Remove">
                <span class="material-symbols-outlined text-[20px]">delete</span>
              </button>
            </div>
          </div>
          
          <!-- Add Path Button -->
          <div class="p-4 bg-lowest/60 border-t border-line space-y-3">
            <button @click="showScanDialog = true" class="w-full py-4 border-2 border-dashed border-line rounded-xl text-ink-2 hover:border-accent hover:text-accent hover:bg-accent-soft transition-colors flex items-center justify-center gap-2 text-sm font-medium">
              <span class="material-symbols-outlined text-[20px]">add</span>
              Add Library Path
            </button>

            <!-- F-01/F-02: file-based import. It is NOT another service:
                 it scans a folder and adds it as a local source, with its own scoring. -->
            <button
              @click="showLocalSyncModal = true"
              data-testid="accounts-import-local-folder"
              class="btn btn--primary w-full justify-center"
            >
              <span class="material-symbols-outlined">folder_open</span>
              Import local library from a folder
            </button>
            <p class="text-xs text-ink-2 text-center">
              Reads your audio files (FLAC, MP3, M4A), avoids duplicates, and computes their metadata.
            </p>
          </div>
        </div>
      </section>
      
      <!-- Recent Activity Section (Collapsible) -->
      <section v-show="activeSection === 'activity'" id="accounts-activity" role="tabpanel" aria-labelledby="accounts-tab-activity" class="activity-log">
        <button @click="showActivityLog = !showActivityLog" class="w-full flex items-center justify-between py-4">
          <div class="flex items-center gap-3">
            <h2 class="text-xl font-semibold text-ink">Recent Activity</h2>
            <span class="text-xs text-ink-2">This session</span>
            <span class="px-2 py-0.5 bg-accent-soft text-accent text-xs font-medium rounded-full">{{ activityLog.length }} recent</span>
          </div>
          <span :class="['material-symbols-outlined text-ink-3 transition-transform', showActivityLog ? 'rotate-180' : '']">expand_more</span>
        </button>
        
        <Transition name="expand">
          <div v-if="showActivityLog" class="rounded-xl border border-line bg-surface overflow-hidden">
            <!-- Empty State -->
            <div v-if="activityLog.length === 0" class="p-8 text-center" data-testid="activity-log-empty">
              <span class="material-symbols-outlined text-4xl text-ink-3 mb-2">history</span>
              <p class="text-sm font-medium text-ink-2 mb-1">No recent activity</p>
              <p class="text-xs text-ink-2">Sync events, imports and folder scans will appear here</p>
            </div>

            <table v-else class="w-full">
              <thead>
                <tr class="border-b border-line bg-elevated/50">
                  <th class="px-4 py-3 text-left text-xs font-semibold text-ink-2 uppercase tracking-wide w-24">Time</th>
                  <th class="px-4 py-3 text-left text-xs font-semibold text-ink-2 uppercase tracking-wide w-32">Service</th>
                  <th class="px-4 py-3 text-left text-xs font-semibold text-ink-2 uppercase tracking-wide">Action</th>
                  <th class="px-4 py-3 text-left text-xs font-semibold text-ink-2 uppercase tracking-wide">Result</th>
                  <th class="px-4 py-3 text-center text-xs font-semibold text-ink-2 uppercase tracking-wide w-16">Status</th>
                </tr>
              </thead>
              <tbody>
                <tr 
                  v-for="entry in activityLog" 
                  :key="entry.id"
                  class="activity-entry border-b border-line/50 last:border-0 hover:bg-elevated/40 transition-colors"
                >
                  <td class="px-4 py-3 text-sm text-ink-2" data-testid="activity-time">{{ formatRelativeTime(new Date(entry.at), activityNow) }}</td>
                  <td class="px-4 py-3">
                    <div class="flex items-center gap-2">
                      <ServiceLogo :service="entry.service" size="sm" :fallback-icon="entry.serviceIcon" />
                      <span class="text-sm text-ink-2" data-testid="activity-service">{{ formatServiceName(entry.service) }}</span>
                    </div>
                  </td>
                  <td class="px-4 py-3 text-sm text-ink">{{ entry.action }}</td>
                  <td class="px-4 py-3 text-sm" :class="entry.success ? 'text-ok' : 'text-error'">{{ entry.result }}</td>
                  <td class="px-4 py-3 text-center">
                    <span :class="['material-symbols-outlined text-[18px]', entry.success ? 'text-ok' : 'text-error']">
                      {{ entry.success ? 'check_circle' : 'cancel' }}
                    </span>
                  </td>
                </tr>
              </tbody>
            </table>
          </div>
        </Transition>
      </section>
      
    </div>
    
    <!-- Service Settings Modal -->
    <BaseModal
      :open="showSettingsModal"
      class="service-settings-overlay"
      card-class="service-settings-modal"
      :title="`${selectedService?.name ?? ''} Settings`"
      size="md"
      @close="showSettingsModal = false"
    >
      <template #icon>
        <div :class="['h-10 w-10 rounded-xl flex items-center justify-center shrink-0', selectedService?.bgClass]">
          <ServiceLogo :service="selectedService?.id" size="lg" :fallback-icon="selectedService?.icon" />
        </div>
      </template>
      <div>
        <div class="modal-tabs view-tabs" role="tablist" aria-label="Service settings sections">
          <button
            v-for="tab in settingsTabs"
            :key="tab.id"
            type="button"
            role="tab"
            class="view-tab"
            :aria-selected="activeSettingsTab === tab.id"
            @click="activeSettingsTab = tab.id"
          >{{ tab.label }}</button>
        </div>

            <!-- Tab Content -->
            <div class="pt-5">
              <!-- General Tab (C-09 / Q-01: Manage accounts & add accounts directly from service tab) -->
              <div v-if="activeSettingsTab === 'general'" class="space-y-6">
                <div>
                  <h4 class="text-sm font-semibold text-ink mb-3">Account</h4>
                  <div class="p-4 bg-elevated/60 rounded-lg space-y-3 min-w-0 overflow-x-hidden">
                    <div class="flex flex-wrap items-center justify-between gap-2 min-w-0">
                      <span class="text-sm text-ink-2">Connected as:</span>
                      <span class="text-sm font-medium text-ink"><AccountEmail :text="formatAccountUser(selectedService)" :account="pickPrimaryAccount(selectedService?.accounts)" /></span>
                    </div>

                    <!-- Accounts list for this service (C-09 / Q-01) -->
                    <div v-if="selectedService?.accounts && selectedService.accounts.length > 0" class="space-y-2 pt-2 border-t border-line">
                      <p class="text-xs font-medium text-ink-2">Linked accounts ({{ selectedService.accounts.length }}):</p>
                      <div
                        v-for="acct in orderedAccounts(selectedService.accounts)"
                        :key="acct.id"
                        class="flex flex-col gap-2 min-w-0 p-3 rounded-lg bg-surface border text-xs"
                        :class="acct.is_active ? 'border-accent/40' : 'border-line'"
                        :data-testid="`settings-account-row-${acct.id}`"
                        :data-active="acct.is_active ? 'true' : 'false'"
                      >
                        <!-- Inline rename: the account name is the user's, so it
                             survives logins and the automatic identity refresh. -->
                        <div v-if="renamingAccountId === acct.id" class="flex items-center gap-2 w-full">
                          <input
                            v-model="renameAccountValue"
                            type="text"
                            maxlength="128"
                            class="flex-1 min-w-0 min-h-8 px-2 py-1 rounded border border-line bg-surface text-ink text-xs focus:outline-none focus:border-accent"
                            placeholder="Account name"
                            :data-testid="`account-rename-input-${acct.id}`"
                            @keyup.enter="saveAccountRename(acct.id)"
                            @keyup.escape="cancelAccountRename()"
                          />
                          <button
                            @click="saveAccountRename(acct.id)"
                            class="min-h-8 px-2 py-1 text-accent hover:bg-accent-soft rounded font-medium"
                            :data-testid="`account-rename-save-${acct.id}`"
                          >
                            Save
                          </button>
                          <button
                            @click="cancelAccountRename()"
                            class="min-h-8 px-2 py-1 text-ink-2 hover:text-accent rounded"
                          >
                            Cancel
                          </button>
                        </div>
                        <template v-else>
                          <!-- #41 (pruebas v0.6.6): identidad arriba, acciones
                               debajo a todo el ancho y partiéndose en filas;
                               nada sale del modal ni obliga a desplazarse. -->
                          <div class="flex flex-col min-w-0 w-full">
                            <span class="font-medium text-ink truncate">
                              <AccountEmail :text="formatAccountLabel(acct)" :account="acct" />
                              <span v-if="acct.is_active" class="ml-1 px-2 py-0.5 rounded-full bg-ok/10 text-ok text-[10px] font-semibold uppercase tracking-wide align-middle">Active</span>
                              <span v-else-if="acct.credentials_invalid" class="ml-1 px-2 py-0.5 rounded-full bg-error/10 text-error text-[10px] font-semibold uppercase tracking-wide align-middle">Reauth</span>
                            </span>
                            <span v-if="accountRowEmail(acct)" class="text-ink-2 truncate"><AccountEmail :text="accountRowEmail(acct) ?? ''" :account="acct" /></span>
                            <!-- Masked stored-credential state: what is on file, never its value. -->
                            <span
                              v-if="storedCredentialState(acct).has_credential"
                              class="flex items-center gap-1 text-ink-2 truncate"
                            >
                              <span class="material-symbols-outlined text-[12px]" aria-hidden="true">{{ credentialStateIcon(acct) }}</span>
                              <span class="truncate">{{ describeCredentialState(acct) }}</span>
                            </span>
                            <span v-if="acct.credentials_invalid" class="text-error text-[10px]">Reconnect required to use this account</span>
                          </div>
                          <div class="flex flex-wrap items-center gap-2 w-full min-w-0 pt-2 border-t border-line" :class="{ 'opacity-50 pointer-events-none': isAccountBusy(acct.id) }" :aria-busy="isAccountBusy(acct.id)">
<span v-if="isAccountBusy(acct.id)" class="text-xs text-ink-2 animate-pulse" role="status" :data-testid="`account-busy-${acct.id}`">Working…</span>
                            <button
                              v-if="!acct.is_active"
                              @click="activateAccount(acct.id)"
                              class="min-h-8 px-2 py-1 text-accent hover:bg-accent-soft rounded font-medium"
                            >
                              Use this
                            </button>
                            <button
                              v-if="canUseSyncRunsFor(selectedService?.id)"
                              @click="syncAccountNow(acct)"
                              :disabled="Boolean(liveRuns[acct.id] && !liveRuns[acct.id]!.terminal)"
                              class="min-h-8 px-2 py-1 text-accent hover:bg-accent-soft rounded font-medium disabled:opacity-50"
                              :title="syncRunChannelFor(selectedService?.id) === 'persisted'
                                ? 'Sync this account\'s favorites now (progress, cancellation and history)'
                                : 'Sync this account now (same phases and progress as the service sync)'"
                              :data-testid="`sync-run-start-${acct.id}`"
                            >
                              {{ syncRunChannelFor(selectedService?.id) === 'persisted' ? 'Sync favorites' : 'Sync now' }}
                            </button>
                            <!-- #78 (ADR-0006, decisión 25): sync manual por
                                 cuenta o por colección. Si el servicio ya
                                 sincroniza, la petición espera en cola. -->
                            <select
                              v-if="!scopedSyncs[acct.id]"
                              :value="''"
                              class="min-h-8 px-2 py-1 rounded border border-line bg-transparent text-accent font-medium"
                              title="Sync this account, or only one of its collections"
                              :data-testid="`sync-scope-select-${acct.id}`"
                              @change="onSyncScopeSelected(acct, $event)"
                            >
                              <option value="" disabled>Sync…</option>
                              <option
                                v-for="option in syncScopeOptionsFor(selectedService?.id)"
                                :key="option.value"
                                :value="option.value"
                              >
                                {{ option.label }}
                              </option>
                            </select>
                            <span
                              v-else
                              class="px-2 py-1 text-ink-2 flex items-center gap-1"
                              :data-testid="`sync-scope-status-${acct.id}`"
                            >
                              <span class="material-symbols-outlined text-[14px]" :class="{ 'animate-spin': !scopedSyncs[acct.id]!.queued }" aria-hidden="true">{{ scopedSyncs[acct.id]!.queued ? 'schedule' : 'sync' }}</span>
                              {{ scopedSyncLabel(acct.id) }}
                            </span>
                            <button
                              @click="resyncAccount(selectedService?.id, acct.id)"
                              :disabled="isAccountSyncing(acct.id, selectedService?.id)"
                              class="min-h-8 px-2 py-1 text-accent hover:bg-accent-soft rounded font-medium disabled:opacity-50"
                              :title="isAccountSyncing(acct.id, selectedService?.id) ? SYNCING_REASON : 'Delete this account\'s imported data and sync it again from scratch'"
                              :data-testid="`account-resync-${acct.id}`"
                            >
                              Re-sync
                            </button>
                            <button
                              @click="startAccountRename(acct)"
                              class="min-h-8 px-2 py-1 text-ink-2 hover:text-accent rounded"
                              :data-testid="`account-rename-${acct.id}`"
                            >
                              Rename
                            </button>
                            <button
                              @click="reauthenticateAccount(acct)"
                              class="min-h-8 px-2 py-1 text-ink-2 hover:text-accent rounded"
                            >
                              Reconnect
                            </button>
                            <button
                              @click="disconnectService(selectedService?.id, acct.id)"
                              class="ml-auto min-h-8 px-2 py-1 text-ink-2 hover:text-error hover:bg-error/10 rounded"
                            >
                              Disconnect
                            </button>
                            <button
                              @click="openDeleteDialog(acct)"
                              :disabled="isAccountSyncing(acct.id, selectedService?.id)"
                              class="min-h-8 px-2 py-1 text-error hover:bg-error/10 rounded disabled:opacity-50"
                              :title="isAccountSyncing(acct.id, selectedService?.id) ? SYNCING_REASON : undefined"
                              :data-testid="`account-remove-${acct.id}`"
                            >
                              Remove
                            </button>
                            <span
                              v-if="isAccountSyncing(acct.id, selectedService?.id)"
                              class="w-full text-ink-2"
                              :data-testid="`account-syncing-reason-${acct.id}`"
                            >{{ SYNCING_REASON }}</span>
                          </div>
                        </template>

                        <!-- SyncRun: corrida en vivo (cuenta, fase, progreso,
                             importados, tiempo) e historial reciente
                             (issues #65/#68, ADR-0006). Misma tarjeta para el
                             canal persistido y para el orquestador común. -->
                        <div
                          v-if="isSyncRunVisibleFor(acct)"
                          class="w-full mt-1 p-2 rounded bg-elevated/60 border border-line text-xs space-y-1"
                          :data-testid="`sync-run-panel-${acct.id}`"
                        >
                          <div
                            v-if="liveRuns[acct.id] && !liveRuns[acct.id]!.terminal"
                            class="flex items-center justify-between gap-2"
                          >
                            <div class="flex items-center gap-2 min-w-0">
                              <span class="material-symbols-outlined text-[16px] animate-spin text-accent" aria-hidden="true">sync</span>
                              <span class="font-medium text-ink truncate">
                                {{ syncRunPhaseLabel(liveRuns[acct.id]!.phase) }}
                              </span>
                              <span class="text-ink-2 shrink-0" :data-testid="`sync-run-counters-${acct.id}`">
                                {{ liveRuns[acct.id]!.seen }} seen<span v-if="liveRuns[acct.id]!.reportedTotal != null"> of {{ liveRuns[acct.id]!.reportedTotal }}</span> · {{ liveRuns[acct.id]!.imported }} imported
                              </span>
                            </div>
                            <div class="flex items-center gap-2 shrink-0">
                              <span class="text-ink-2 tabular-nums">{{ syncRunElapsed(acct.id) }}</span>
                              <!-- Solo el canal persistido expone cancelación;
                                   el orquestador no promete una bandera que no tiene. -->
                              <button
                                v-if="liveRuns[acct.id]!.channel === 'persisted'"
                                @click="cancelAccountRun(acct)"
                                class="min-h-8 px-2 py-1 text-error hover:bg-error/10 rounded font-medium"
                                :data-testid="`sync-run-cancel-${acct.id}`"
                              >
                                Cancel
                              </button>
                            </div>
                          </div>
                          <div
                            v-else-if="runHistory[acct.id]?.length"
                            class="space-y-1"
                          >
                            <div
                              class="flex items-center justify-between gap-2"
                              :data-testid="`sync-run-last-${acct.id}`"
                            >
                              <span class="text-ink-2 truncate">
                                Last run:
                                {{ syncRunStatusLabel(runStateOf(runHistory[acct.id]![0])) }} ·
                                {{ runHistory[acct.id]![0].imported_total }} imported
                                <span v-if="runHistory[acct.id]![0].error_count > 0"> · {{ runHistory[acct.id]![0].error_count }} gap(s)</span>
                              </span>
                              <span class="text-ink-2 shrink-0 tabular-nums">
                                {{ formatRunDuration(runHistory[acct.id]![0]) }}
                              </span>
                            </div>

                            <!-- Eje de cobertura agregado por cuenta (issue #71):
                                 última cobertura conocida por colección. Un total
                                 ausente se pinta «unknown», nunca 100 %. -->
                            <div
                              v-if="runStatus[acct.id] && runStatus[acct.id]!.collections.length"
                              class="flex flex-wrap items-center gap-x-2 gap-y-1"
                              :data-testid="`sync-run-coverage-${acct.id}`"
                            >
                              <span
                                v-for="entry in runStatus[acct.id]!.collections"
                                :key="entry.collection"
                                class="px-2 py-0.5 rounded bg-elevated text-ink-2"
                                :data-testid="`sync-run-coverage-${acct.id}-${entry.collection}`"
                              >
                                {{ syncCollectionLabel(entry.collection) }}: {{ formatCoverage(entry) }}
                              </span>
                            </div>

                            <!-- Historial retenido (hasta 20 corridas, decisión 22).
                                 Cada entrada expande su propia cobertura. -->
                            <details v-if="runHistory[acct.id]!.length > 1" class="text-ink-2">
                              <summary class="cursor-pointer select-none min-h-8 flex items-center" :data-testid="`sync-run-history-${acct.id}`">
                                History ({{ runHistory[acct.id]!.length }})
                              </summary>
                              <ul class="mt-1 space-y-0.5">
                                <li v-for="run in runHistory[acct.id]" :key="run.id">
                                  <button
                                    type="button"
                                    class="w-full min-h-8 flex items-center justify-between gap-2 text-left hover:text-accent"
                                    :data-testid="`sync-run-history-entry-${acct.id}-${run.id}`"
                                    @click="toggleRunCoverage(run)"
                                  >
                                    <span class="truncate">
                                      {{ formatRunDate(run.started_at) }} · {{ syncRunStatusLabel(runStateOf(run)) }} ·
                                      {{ run.imported_total }} imported
                                      <span v-if="run.error_count > 0"> · {{ run.error_count }} gap(s)</span>
                                    </span>
                                    <span class="shrink-0 tabular-nums">{{ formatRunDuration(run) }}</span>
                                  </button>
                                  <div
                                    v-if="expandedRuns[run.id]"
                                    class="mt-1 flex flex-wrap items-center gap-x-2 gap-y-1"
                                    :data-testid="`sync-run-history-coverage-${acct.id}-${run.id}`"
                                  >
                                    <span v-if="!runCoverage[run.id]?.length">No coverage recorded</span>
                                    <span
                                      v-for="entry in runCoverage[run.id] || []"
                                      :key="entry.collection"
                                      class="px-2 py-0.5 rounded bg-elevated"
                                    >
                                      {{ syncCollectionLabel(entry.collection) }}: {{ formatCoverage(entry) }}
                                    </span>
                                  </div>
                                </li>
                              </ul>
                            </details>
                          </div>
                          <!-- Canal del orquestador: sin fila de historial, la
                               última corrida cerrada sigue visible mientras la
                               ficha esté abierta. -->
                          <div
                            v-else-if="liveRuns[acct.id]?.terminal"
                            class="flex items-center justify-between gap-2"
                            :data-testid="`sync-run-last-${acct.id}`"
                          >
                            <span class="text-ink-2 truncate">
                              Last run: {{ syncRunStatusLabel(liveRuns[acct.id]!.status) }} ·
                              {{ liveRuns[acct.id]!.imported }} imported
                            </span>
                            <span class="text-ink-2 shrink-0 tabular-nums">
                              {{ syncRunElapsed(acct.id) }}
                            </span>
                          </div>
                        </div>

                        <!-- Perfil de sincronización resuelto (issue #69): la
                             ficha muestra el modo, el intervalo, las colecciones
                             y el toggle de participación de ESTA cuenta. -->
                        <AccountSyncProfile :account-id="acct.id" />
                      </div>
                      <!-- /v-for acct -->
                    </div>
                    <!-- Add account button directly inside the service tab (C-09 / Q-01) -->
                    <div class="pt-2">
                      <button
                        @click="connectServiceFromCard(selectedService?.id)"
                        :disabled="authLoading !== null"
                        class="w-full px-4 py-2.5 bg-accent hover:bg-accent-hover text-on-accent rounded-lg text-sm font-medium transition-colors flex items-center justify-center gap-2 shadow-sm disabled:opacity-50"
                      >
                        <span v-if="authLoading === selectedService?.id" class="material-symbols-outlined text-[18px] animate-spin">sync</span>
                        <span v-else class="material-symbols-outlined text-[18px]">person_add</span>
                        Add another account to {{ selectedService?.name }}
                      </button>
                    </div>

                    <div class="flex flex-wrap items-center justify-between gap-2 pt-3 border-t border-line">
                      <button @click="reconnectService(selectedService?.id); showSettingsModal = false" class="btn btn--compact btn--secondary">
                        Re-authenticate
                      </button>
                      <button @click="disconnectService(selectedService?.id); showSettingsModal = false" class="btn btn--compact btn--danger">
                        Disconnect Service
                      </button>
                    </div>
                  </div>
                </div>
              </div>
              
              <!-- Import Tab: Granular Import Preferences (Single source of truth) -->
              <div v-else-if="activeSettingsTab === 'import'" class="space-y-6">
                <div v-if="loadingServicePreferences" class="flex items-center justify-center py-8 gap-2 text-ink-2">
                  <span class="material-symbols-outlined animate-spin text-[20px]">progress_activity</span>
                  <span class="text-sm">Loading preferences...</span>
                </div>
                <div
                  v-else-if="preferencesLoadError"
                  class="space-y-2"
                  role="alert"
                  data-testid="import-preferences-error"
                >
                  <p class="text-sm text-error select-text">Could not load the saved preferences: {{ preferencesLoadError }}</p>
                  <button
                    type="button"
                    class="btn btn--compact btn--secondary"
                    data-testid="import-preferences-retry"
                    @click="loadServicePreferences(selectedService?.id)"
                  >Retry</button>
                </div>
                <div v-else class="space-y-4">
                  <h4 class="text-sm font-semibold text-ink">What will be imported:</h4>
                  <p class="text-xs text-ink-2">An account's Sync profile can override favorites, playlists, albums and artists.</p>
                  <div class="space-y-2.5">
                    <label class="flex items-center justify-between p-3 bg-elevated/60 rounded-lg cursor-pointer hover:bg-elevated transition-colors">
                      <div class="flex items-center gap-2.5">
                        <span class="material-symbols-outlined text-[20px] text-accent">favorite</span>
                        <span class="text-sm font-medium text-ink-2">Favorite tracks</span>
                      </div>
                      <input type="checkbox" v-model="servicePreferencesData.favorite_tracks" class="w-4 h-4 rounded border-line accent-accent focus:ring-accent">
                    </label>

                    <label class="flex items-center justify-between p-3 bg-elevated/60 rounded-lg cursor-pointer hover:bg-elevated transition-colors">
                      <div class="flex items-center gap-2.5">
                        <span class="material-symbols-outlined text-[20px] text-accent">album</span>
                        <span class="text-sm font-medium text-ink-2">Favorite albums</span>
                      </div>
                      <input type="checkbox" v-model="servicePreferencesData.favorite_albums" class="w-4 h-4 rounded border-line accent-accent focus:ring-accent">
                    </label>

                    <label class="flex items-center justify-between p-3 bg-elevated/60 rounded-lg cursor-pointer hover:bg-elevated transition-colors">
                      <div class="flex items-center gap-2.5">
                        <span class="material-symbols-outlined text-[20px] text-accent">person</span>
                        <span class="text-sm font-medium text-ink-2">Favorite artists</span>
                      </div>
                      <input type="checkbox" v-model="servicePreferencesData.favorite_artists" class="w-4 h-4 rounded border-line accent-accent focus:ring-accent">
                    </label>

                    <label class="flex items-center justify-between p-3 bg-elevated/60 rounded-lg cursor-pointer hover:bg-elevated transition-colors">
                      <div class="flex items-center gap-2.5">
                        <span class="material-symbols-outlined text-[20px] text-accent">queue_music</span>
                        <span class="text-sm font-medium text-ink-2">Playlists</span>
                      </div>
                      <input type="checkbox" v-model="servicePreferencesData.playlists" class="w-4 h-4 rounded border-line accent-accent focus:ring-accent">
                    </label>

                    <label class="flex items-center justify-between p-3 bg-elevated/60 rounded-lg cursor-pointer hover:bg-elevated transition-colors">
                      <div class="flex items-center gap-2.5">
                        <span class="material-symbols-outlined text-[20px] text-accent">shopping_bag</span>
                        <span class="text-sm font-medium text-ink-2">Purchases</span>
                      </div>
                      <input type="checkbox" v-model="servicePreferencesData.purchases" class="w-4 h-4 rounded border-line accent-accent focus:ring-accent">
                    </label>

                    <label class="flex items-center justify-between p-3 bg-elevated/60 rounded-lg cursor-pointer hover:bg-elevated transition-colors">
                      <div class="flex items-center gap-2.5">
                        <span class="material-symbols-outlined text-[20px] text-accent">history</span>
                        <span class="text-sm font-medium text-ink-2">History / Library tracks</span>
                      </div>
                      <input type="checkbox" v-model="servicePreferencesData.library_history" class="w-4 h-4 rounded border-line accent-accent focus:ring-accent">
                    </label>

                    <label class="flex items-center justify-between p-3 bg-elevated/60 rounded-lg cursor-pointer hover:bg-elevated transition-colors">
                      <div class="flex items-center gap-2.5">
                        <span class="material-symbols-outlined text-[20px] text-accent">visibility</span>
                        <span class="text-sm font-medium text-ink-2">Appearances</span>
                      </div>
                      <input type="checkbox" v-model="servicePreferencesData.include_appearances" class="w-4 h-4 rounded border-line accent-accent focus:ring-accent">
                    </label>
                  </div>
                </div>
              </div>
              
              <!-- #197 (SB02): la pestaña «Advanced» del modal se retira con
                   el interruptor de sync incremental — ningún código lo leía
                   para decidir el recorrido del sync (siempre recorrido
                   completo). -->
            </div>
      </div>
      <template #footer>
              <button @click="showSettingsModal = false" class="btn btn--secondary">
                Cancel
              </button>
              <button 
                v-if="activeSettingsTab === 'import'"
                @click="saveServicePreferences" 
                :disabled="savingServicePreferences || loadingServicePreferences || preferencesLoadError !== null"
                data-testid="import-preferences-save"
                class="btn btn--primary"
              >
                <AppIcon v-if="savingServicePreferences" :name="ICONS.status.loading" size="sm" class="animate-spin" />
                {{ savingServicePreferences ? 'Saving...' : 'Save Changes' }}
              </button>
      </template>
    </BaseModal>

    <!-- Add Connection Wizard Modal -->
    <BaseModal
      :open="showServiceModal"
      title="Add New Service"
      subtitle="Select a streaming service to connect"
      :icon="ICONS.action.add"
      size="lg"
      @close="showServiceModal = false"
    >
      <div class="add-connection-wizard grid grid-cols-3 gap-3">
        <button
          v-for="service in services"
          :key="service.id"
          type="button"
          class="choice-card text-center group"
          :disabled="authLoading !== null"
          @click="connectService(service)"
        >
          <div :class="['h-12 w-12 mx-auto rounded-xl flex items-center justify-center mb-2 transition-transform group-hover:scale-105', service.bgClass]">
            <ServiceLogo :service="service.id" size="lg" :fallback-icon="service.icon" />
          </div>
          <p class="font-medium text-ink text-sm">{{ service.name }}</p>
          <p v-if="service.status !== 'disconnected'" class="text-xs text-accent mt-1 font-medium">Add another account</p>
          <p v-else class="text-xs text-ink-2 mt-1">Connect</p>
        </button>
      </div>
    </BaseModal>

    <!-- Add Library Path Modal -->
    <BaseModal
      :open="showScanDialog"
      title="Add Local Library Path"
      :icon="ICONS.system.storage"
      size="sm"
      @close="showScanDialog = false"
    >
      <div class="space-y-4">
        <div>
          <label class="form-label" for="accounts-library-path">Folder Path</label>
          <div class="flex gap-2">
            <input id="accounts-library-path" v-model="newLibraryPath" type="text" placeholder="C:/Music/Library" class="form-field font-mono">
            <button type="button" class="btn btn--secondary shrink-0" @click="browseFolder">
              Browse...
            </button>
          </div>
        </div>
        <div class="space-y-1">
          <label class="form-check cursor-pointer">
            <input type="checkbox" v-model="scanOptions.includeSubfolders">
            <span class="text-sm text-ink">Include subfolders</span>
          </label>
          <label class="form-check cursor-pointer">
            <input type="checkbox" v-model="scanOptions.watchForChanges">
            <span class="text-sm text-ink">Watch for changes (auto-rescan)</span>
          </label>
          <label class="form-check cursor-pointer">
            <input type="checkbox" v-model="scanOptions.skipSmallFiles">
            <span class="text-sm text-ink">Skip files under 1 MB</span>
          </label>
        </div>
      </div>
      <template #footer>
        <button type="button" class="btn btn--secondary" @click="showScanDialog = false">
          Cancel
        </button>
        <button type="button" class="btn btn--primary" :disabled="isScanning" @click="startScan">
          {{ isScanning ? 'Scanning…' : 'Start Scan' }}
        </button>
      </template>
    </BaseModal>

    <!-- Import local files without presenting the folder as a remote service. -->
    <LocalLibrarySyncModal
      v-model="showLocalSyncModal"
      @sync-completed="handleLocalSyncCompleted"
    />

    <!-- Diálogo de baja de cuenta (issue #85, ADR-0007 decisión 3): explica
         qué se borra y qué se conserva ANTES de ejecutarlo, y el audio solo se
         borra con la casilla aparte, nunca implícito. -->
    <BaseModal
      :open="!!deleteDialogAccount"
      :title="`Remove “${deleteDialogAccount?.label ?? ''}”?`"
      role="alertdialog"
      size="sm"
      :persistent="deletingAccount"
      data-testid="delete-account-dialog"
      @close="cancelDeleteDialog"
    >
      <div class="space-y-4 text-sm">
        <div class="space-y-2 text-ink-2">
          <p><span class="font-medium text-error">Deleted:</span> the account, its credentials, its imported library entries, favorites, playlists and sync history.</p>
          <p><span class="font-medium text-ok">Kept:</span> canonical tracks, track sources and your downloaded files, so nothing shared is lost.</p>
          <p>This action cannot be undone.</p>
        </div>
        <label class="notice-banner is-warn cursor-pointer">
          <input
            v-model="deleteAudioChecked"
            type="checkbox"
            class="mt-0.5"
            data-testid="delete-audio-checkbox"
          />
          <span class="text-ink-2">
            Also delete the audio files this account downloaded.
            <span class="block text-xs">Unchecked: the files stay on disk and in your library.</span>
          </span>
        </label>
      </div>
      <template #footer>
        <button type="button" class="btn btn--secondary" @click="cancelDeleteDialog">Cancel</button>
        <button
          type="button"
          class="btn btn--danger-solid"
          :disabled="deletingAccount"
          data-testid="confirm-delete-account"
          @click="confirmDeleteAccount"
        >{{ deletingAccount ? 'Deleting…' : 'Delete account' }}</button>
      </template>
    </BaseModal>

    <!-- Detalles de una cuenta (#801): cifras, fechas, avisos y acciones que la
         fila compacta no muestra. -->
    <BaseModal
      :open="!!detailsContext"
      :title="detailsContext ? formatAccountLabel(detailsContext.account) : ''"
      :subtitle="detailsContext ? `${detailsContext.service.name}${detailsContext.account.is_active ? ' · Active account' : ''}` : undefined"
      size="sm"
      close-label="Close details"
      close-testid="account-details-close"
      data-testid="account-details-dialog"
      @close="closeAccountDetails"
    >
      <template v-if="detailsContext" #title>
        <AccountEmail :text="formatAccountLabel(detailsContext.account)" :account="detailsContext.account" />
      </template>
      <div
        v-if="detailsContext"
        class="text-sm"
        :data-testid="`account-details-${detailsContext.account.id}-panel`"
        :data-active="detailsContext.account.is_active ? 'true' : 'false'"
        :data-state="accountState(detailsContext.account)"
      >
        <div class="space-y-2 text-xs">
          <div
            v-if="accountCount(detailsContext.service, detailsContext.account.id)"
            class="text-ink-2"
            :data-testid="`account-count-${detailsContext.account.id}`"
            :data-scanned-at="accountCount(detailsContext.service, detailsContext.account.id)?.scannedAt ?? ''"
            :data-completeness="accountCount(detailsContext.service, detailsContext.account.id)?.completeness"
          >
            Reported favorites: {{ accountCount(detailsContext.service, detailsContext.account.id)?.reported }} · Imported favorites: {{ accountCount(detailsContext.service, detailsContext.account.id)?.imported }}
            · {{ completenessLabel(accountCount(detailsContext.service, detailsContext.account.id)?.completeness) }}<span v-if="accountCount(detailsContext.service, detailsContext.account.id)?.stale"> · out of date</span>
            · {{ scannedLabel(accountCount(detailsContext.service, detailsContext.account.id)?.scannedAt ?? null) }}
          </div>
          <div v-if="formatPauseRetry(detailsContext.account.last_synced ?? null)" class="text-ink-2" :data-testid="`account-last-synced-${detailsContext.account.id}`">
            Last synced: {{ formatPauseRetry(detailsContext.account.last_synced ?? null) }}
          </div>
          <!-- Secondary email, only rendered when it differs from the label's email -->
          <div v-if="accountRowEmail(detailsContext.account)" class="text-ink-2 truncate">
            <AccountEmail :text="accountRowEmail(detailsContext.account) ?? ''" :account="detailsContext.account" />
          </div>
          <!-- Masked stored-credential state. Only booleans + a kind name from
               the backend: no password, cookie or token is ever rendered. -->
          <div
            v-if="storedCredentialState(detailsContext.account).has_credential"
            class="flex items-center gap-1 text-ink-2"
            :data-testid="`account-credential-state-${detailsContext.account.id}`"
          >
            <span class="material-symbols-outlined text-[12px]" aria-hidden="true">{{ credentialStateIcon(detailsContext.account) }}</span>
            <span class="truncate">{{ describeCredentialState(detailsContext.account) }}</span>
          </div>
          <!-- #585: racha de fragmentos en descargas reales; pesa más que el dato del plan. -->
          <div
            v-if="subscriptionFor(detailsContext.account.id)?.serves_previews"
            class="flex items-start gap-1 text-warn"
            role="alert"
            :data-testid="`account-previews-${detailsContext.account.id}`"
          >
            <span class="material-symbols-outlined text-[12px] shrink-0 mt-1" aria-hidden="true">warning</span>
            <span>The last downloads from this account were 30-second previews, not full songs. Its Qobuz plan may have ended. This notice goes away with the next full download.</span>
          </div>
          <!-- Qobuz servers give an account without streaming only a 30-second preview. -->
          <div
            v-else-if="detailsContext.account.streaming_entitled === false"
            class="flex items-center gap-1 text-warn"
            :data-testid="`account-no-streaming-${detailsContext.account.id}`"
          >
            <span class="material-symbols-outlined text-[12px]" aria-hidden="true">warning</span>
            <span>No streaming on this plan — downloads may be 30-second previews</span>
          </div>
          <!-- Vigencia de suscripción (90c, #445): sin fecha, lo dice en vez de inventar una. -->
          <template v-if="subscriptionDisplay(detailsContext.account.id)">
            <div
              class="flex items-center gap-1"
              :class="subscriptionDisplay(detailsContext.account.id)?.expired
                ? 'text-error'
                : subscriptionDisplay(detailsContext.account.id)?.status === 'active'
                  ? 'text-ok'
                  : 'text-ink-2'"
              :data-testid="`account-subscription-${detailsContext.account.id}`"
              :data-status="subscriptionDisplay(detailsContext.account.id)?.status"
              :data-valid-until="subscriptionFor(detailsContext.account.id)?.valid_until ?? ''"
              :data-checked-at="subscriptionFor(detailsContext.account.id)?.checked_at ?? ''"
              :data-plan="subscriptionFor(detailsContext.account.id)?.plan ?? ''"
              :data-routes-downloads="subscriptionFor(detailsContext.account.id)?.routes_downloads ? 'true' : 'false'"
            >
              <span class="material-symbols-outlined text-[12px]" aria-hidden="true">
                {{ subscriptionDisplay(detailsContext.account.id)?.expired ? 'error' : subscriptionDisplay(detailsContext.account.id)?.status === 'active' ? 'verified' : 'help' }}
              </span>
              <span>
                {{ subscriptionDisplay(detailsContext.account.id)?.label }}<template v-if="subscriptionDisplay(detailsContext.account.id)?.detail"> · {{ subscriptionDisplay(detailsContext.account.id)?.detail }}</template>
              </span>
            </div>
            <div
              v-if="subscriptionDisplay(detailsContext.account.id)?.warning"
              class="flex items-start gap-2 text-error"
              role="alert"
              :data-testid="`account-subscription-warning-${detailsContext.account.id}`"
            >
              <span class="material-symbols-outlined text-[12px] shrink-0 mt-1" aria-hidden="true">warning</span>
              <span class="flex-1">{{ subscriptionDisplay(detailsContext.account.id)?.warning }}</span>
              <button
                type="button"
                class="min-h-8 shrink-0 rounded bg-error/10 px-2 py-1 text-xs font-medium text-error hover:bg-error/20"
                :data-testid="`account-subscription-reauth-${detailsContext.account.id}`"
                @click="reauthenticateAccount(detailsContext.account); closeAccountDetails()"
              >Reconnect</button>
            </div>
          </template>
          <!-- Pausa/backoff de ESTA cuenta (87b, #449). El aviso distingue
               credencial rechazada (acción de reautenticar) de proveedor/red
               no disponibles (solo espera backoff). -->
          <div
            v-if="accountPauseNotice(detailsContext.account.id)"
            class="flex items-start gap-2 rounded px-2 py-1"
            :class="accountPauseNotice(detailsContext.account.id)?.tone === 'error'
              ? 'bg-error/10 text-error'
              : 'bg-warn/10 text-warn'"
            role="alert"
            :data-testid="`account-pause-${detailsContext.account.id}`"
            :data-pause-reason="accountPauseFor(detailsContext.account.id)?.reason ?? ''"
            :data-paused="accountPauseFor(detailsContext.account.id)?.paused ? 'true' : 'false'"
            :data-failure="accountPauseFor(detailsContext.account.id)?.failure ?? ''"
            :data-retry-at="accountPauseFor(detailsContext.account.id)?.retry_at ?? ''"
          >
            <span class="material-symbols-outlined text-[13px] shrink-0 mt-0.5" aria-hidden="true">{{ accountPauseNotice(detailsContext.account.id)?.icon }}</span>
            <div class="min-w-0 flex-1">
              <p class="font-medium">{{ accountPauseNotice(detailsContext.account.id)?.title }}</p>
              <p>
                {{ accountPauseNotice(detailsContext.account.id)?.detail }}<template v-if="accountPauseNotice(detailsContext.account.id)?.retryAt"> Retry {{ accountPauseNotice(detailsContext.account.id)?.retryAt }}.</template>
              </p>
            </div>
            <button
              v-if="accountPauseFor(detailsContext.account.id)?.reason === 'invalid_credentials' || accountPauseFor(detailsContext.account.id)?.paused"
              type="button"
              :data-testid="`account-pause-reauth-${detailsContext.account.id}`"
              :disabled="authLoading !== null"
              class="min-h-8 shrink-0 rounded bg-error/15 px-2 py-1 text-xs font-medium text-error hover:bg-error/25 disabled:opacity-50"
              @click="reauthenticateAccount(detailsContext.account); closeAccountDetails()"
            >Reconnect</button>
          </div>
        </div>

        <!-- Acciones de la cuenta -->
        <div
          class="mt-4 flex flex-wrap items-center gap-x-4 gap-y-2 border-t border-line pt-3"
          :class="{ 'opacity-50 pointer-events-none': isAccountBusy(detailsContext.account.id) }"
          :aria-busy="isAccountBusy(detailsContext.account.id)"
          data-testid="account-details-actions"
        >
          <span v-if="isAccountBusy(detailsContext.account.id)" class="text-xs text-ink-2 animate-pulse" role="status" :data-testid="`account-busy-${detailsContext.account.id}`">Working…</span>
          <button
            v-if="accountState(detailsContext.account) !== 'enabled'"
            type="button"
            class="min-h-8 text-xs text-accent hover:underline font-medium"
            data-testid="account-enable"
            @click="setAccountLifecycle(detailsContext.account.id, 'enabled')"
          >Enable</button>
          <button
            v-else-if="!detailsContext.account.is_active"
            type="button"
            class="min-h-8 text-xs text-accent hover:underline font-medium"
            @click="activateAccount(detailsContext.account.id)"
          >Use this account</button>
          <button
            type="button"
            class="min-h-8 text-xs text-ink-2 hover:text-accent"
            @click="reauthenticateAccount(detailsContext.account); closeAccountDetails()"
          >Reconnect</button>
          <button
            v-if="accountState(detailsContext.account) === 'enabled'"
            type="button"
            class="min-h-8 text-xs text-ink-2 hover:text-warn"
            data-testid="account-disable"
            @click="setAccountLifecycle(detailsContext.account.id, 'disabled')"
          >Disable</button>
          <button
            v-if="accountState(detailsContext.account) !== 'archived'"
            type="button"
            class="min-h-8 text-xs text-ink-2 hover:text-ink"
            data-testid="account-archive"
            @click="setAccountLifecycle(detailsContext.account.id, 'archived')"
          >Archive</button>
          <button
            type="button"
            class="min-h-8 text-xs text-ink-2 hover:text-error"
            data-testid="account-details-disconnect"
            @click="disconnectService(detailsContext.service.id, detailsContext.account.id)"
          >Disconnect</button>
          <button
            type="button"
            class="min-h-8 text-xs text-ink-2 hover:text-error disabled:opacity-50"
            :disabled="isAccountSyncing(detailsContext.account.id, detailsContext.service.id)"
            :title="isAccountSyncing(detailsContext.account.id, detailsContext.service.id) ? SYNCING_REASON : undefined"
            data-testid="account-details-remove"
            @click="openDeleteDialog(detailsContext.account); closeAccountDetails()"
          >Remove</button>
        </div>

      </div>
    </BaseModal>

    <!-- Spotify API Credentials Modal (C-01 / C-02: Hidden in modal unless deliberately opened) -->
    <BaseModal
      :open="showSpotifyApiModal"
      title="Spotify API Credentials"
      :icon="ICONS.system.key"
      @close="showSpotifyApiModal = false"
    >
      <div id="spotify-api-config" data-testid="spotify-api-section">
        <SpotifyApiConfigCard ref="spotifyApiCard" @saved="onSpotifyApiSaved" />
      </div>
    </BaseModal>
  </div>
</template>

<script lang="ts">
import { ref as sessionRef } from 'vue'

export interface ActivityItem {
  id: number | string
  at: number
  service: string
  serviceIcon: string
  action: string
  result: string
  success: boolean
}

/** S-45: el registro vive mientras la app, no mientras la vista. */
const sessionActivity = sessionRef<ActivityItem[]>([])
</script>

<script setup lang="ts">
import { parseSqliteUtc, formatRelativeTime } from '@/utils/statusTelemetry'
import AccountEmail from '@/components/AccountEmail.vue'
import SplitActionButton from '@/components/ui/SplitActionButton.vue'
import BaseModal from '@/components/ui/BaseModal.vue'
import AppBadge from '@/components/ui/AppBadge.vue'
import AppIcon from '@/components/ui/AppIcon.vue'
import ServiceLogo from '@/components/ui/ServiceLogo.vue'
import PageHeader from '@/components/ui/PageHeader.vue'
import { ICONS } from '@/design/icons'
import EmptyState from '@/components/ui/EmptyState.vue'
import ErrorMessage from '@/components/ui/ErrorMessage.vue'
import StretchedButton from '@/components/ui/StretchedButton.vue'
import { ref, reactive, computed, watch, nextTick, onMounted, onBeforeUnmount } from 'vue'
import { useRouter } from 'vue-router'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { open } from '@tauri-apps/plugin-dialog'
import { accountsApi, type SpotifyApiConfig } from '@/api/accounts'
import { enqueueDownloads } from '@/api/downloadEnqueue'
import { syncRunsApi } from '@/api/syncRuns'
import type {
    AccountSyncStatus,
    ManualSyncScope,
    SyncRunCollectionCoverage,
    SyncRunHistoryEntry,
    SyncRunRecord,
} from '@/api/syncRuns'
import { libraryApi } from '@/api/library'
import { getLibraryEnrichmentStatus } from '@/api/enrichment'
import type { EnrichmentJobSummary } from '@/api/types'
import { playlistsApi } from '@/api/playlists'
import type { ImportPlaylistFromFileResult } from '@/api/playlists'
import { useToast, confirm as askConfirm } from '@/composables/useToast'
import type { AccountLifecycleState, ImportResult, ServiceSyncResult } from '@/api/types'
import { useEventBus, TauriEvents } from '@/composables/useEventBus'
import { useGlobalTasks, formatServiceName } from '@/composables/useGlobalTasks'
import { useSyncSettings } from '@/composables/useSyncSettings'
import { useAccountsStatus, SERVICE_ICON_SYMBOLS, claimIdentityRefreshRun } from '@/composables/useAccountsStatus'
import { useDownloadSettings } from '@/composables/useDownloadSettings'
import LocalLibrarySyncModal from '@/components/LocalLibrarySyncModal.vue';
import SpotifyApiConfigCard from '@/components/SpotifyApiConfigCard.vue'
import AccountSyncProfile from '@/components/AccountSyncProfile.vue'
import TidalLoginPanel from '@/components/TidalLoginPanel.vue'
import { syncProfileApi } from '@/api/syncProfile'
import { libraryRootsApi, type LibraryRoot } from '@/api/libraryRoots'

const router = useRouter()
const toast = useToast()
const eventBus = useEventBus()

// ---- SyncRun: corridas con estado (issue #65/#68, ADR-0006) ----
// La ficha de cuenta muestra la corrida en vivo (cuenta, fase, progreso,
// importados y tiempo). Hay dos canales porque los backends exponen hoy cosas
// distintas, pero la tarjeta es la misma:
//  - `persisted`: SyncRun con fila propia, cancelación e historial (Qobuz,
//    issue #65). Llega por `sync-run-*` y se reconcilia con `get_sync_run`.
//  - `orchestrator`: el motor unificado que ya corre Apple Music con la cuenta
//    elegida y las colecciones activadas (issue #68/#400). Llega por
//    `sync-progress` (que trae `account_id`) y no inventa filas ni cancelación
//    que el backend no ofrece.
type SyncRunChannel = 'persisted' | 'orchestrator'

interface LiveSyncRun {
    channel: SyncRunChannel
    /** Id de la fila SyncRun; `null` en el canal del orquestador. */
    runId: number | null
    startedAt: number
    phase: string
    status: string
    seen: number
    imported: number
    reportedTotal: number | null
    elapsedMs: number
    lastEventAt: number
    terminal: boolean
}

const liveRuns = reactive<Record<number, LiveSyncRun | undefined>>({})
const runHistory = reactive<Record<number, SyncRunHistoryEntry[]>>({})
/** Estado en dos ejes por cuenta (issue #71): corrida + cobertura agregada. */
const runStatus = reactive<Record<number, AccountSyncStatus | undefined>>({})
/** Cobertura por corrida, cargada al expandir una entrada del historial. */
const runCoverage = reactive<Record<number, SyncRunCollectionCoverage[] | undefined>>({})
const expandedRuns = reactive<Record<number, boolean>>({})
const runNow = ref(Date.now())
let runTicker: ReturnType<typeof setInterval> | null = null

function ensureRunTicker(): void {
    if (runTicker === null) {
        runTicker = setInterval(() => {
            runNow.value = Date.now()
        }, 1000)
    }
}

function stopTickerIfIdle(): void {
    const anyLive = Object.values(liveRuns).some(live => live && !live.terminal)
    if (runTicker !== null && !anyLive) {
        clearInterval(runTicker)
        runTicker = null
    }
}

function formatRunElapsed(ms: number): string {
    const totalSeconds = Math.max(0, Math.floor(ms / 1000))
    const minutes = Math.floor(totalSeconds / 60)
    const seconds = totalSeconds % 60
    if (minutes >= 60) {
        const hours = Math.floor(minutes / 60)
        return `${hours}h ${minutes % 60}m`
    }
    return `${minutes}m ${String(seconds).padStart(2, '0')}s`
}

function syncRunElapsed(accountId: number): string {
    const live = liveRuns[accountId]
    if (!live) return ''
    const elapsed = live.terminal
        ? live.elapsedMs
        : live.elapsedMs + (runNow.value - live.lastEventAt)
    return formatRunElapsed(elapsed)
}

function syncRunPhaseLabel(phase: string): string {
    const labels: Record<string, string> = {
        started: 'Starting sync…',
        authenticating: 'Authenticating…',
        fetching_favorite_tracks: 'Fetching favorites…',
        importing_favorite_tracks: 'Importing favorites…',
        // Apple Music recorre sus propias colecciones (issue #68): las fases
        // del orquestador se nombran, nunca se pintan como claves crudas.
        fetching_favorite_albums: 'Fetching albums…',
        importing_favorite_albums: 'Importing albums…',
        fetching_playlists: 'Fetching playlists…',
        importing_playlists: 'Importing playlists…',
        persisting: 'Persisting…',
        completed: 'Completed',
    }
    return labels[phase] || phase
}

/**
 * Estado efectivo del eje de ejecución: el derivado por el backend manda sobre
 * el persistido (una corrida sin errores con huecos es parcial, ADR-0006).
 */
function runStateOf(run: { status: string; effective_state?: string }): string {
    return run.effective_state ?? run.status
}

function syncRunStatusLabel(status: string): string {
    const labels: Record<string, string> = {
        running: 'Running',
        completed: 'Completed',
        partial: 'Partial (gaps)',
        failed: 'Failed',
        cancelled: 'Cancelled',
        requires_auth: 'Reauthentication required',
    }
    return labels[status] || status
}

/** Las cuatro colecciones del contrato (ADR-0006, decisión 7). */
function syncCollectionLabel(collection: string): string {
    const labels: Record<string, string> = {
        favorites: 'Favorites',
        playlists: 'Playlists',
        albums: 'Albums',
        artists: 'Artists',
    }
    return labels[collection] || collection
}

/**
 * Cobertura legible: un total desconocido se muestra como «unknown», nunca
 * como 100 % (ADR-0006, decisión 5).
 */
function formatCoverage(entry: SyncRunCollectionCoverage): string {
    if (entry.coverage === 'unknown' || entry.percent === null || entry.reported === null) {
        return 'unknown'
    }
    return `${entry.imported} / ${entry.reported} (${entry.percent}%)`
}

function formatRunDate(startedAt: string): string {
    if (!startedAt) return ''
    const parsed = Date.parse(startedAt.replace(' ', 'T') + 'Z')
    if (Number.isNaN(parsed)) return startedAt
    return new Date(parsed).toLocaleString()
}

function formatRunDuration(run: SyncRunRecord): string {
    if (!run.started_at) return ''
    const started = Date.parse(run.started_at.replace(' ', 'T') + 'Z')
    const finished = run.finished_at
        ? Date.parse(run.finished_at.replace(' ', 'T') + 'Z')
        : Date.now()
    if (Number.isNaN(started)) return ''
    return formatRunElapsed(Math.max(0, finished - started))
}

const PERSISTED_SYNC_RUN_SERVICES = new Set(['qobuz'])
const ORCHESTRATED_SYNC_RUN_SERVICES = new Set(['apple_music'])

function normalizeRunServiceId(serviceId: string | undefined | null): string {
    return (serviceId ?? '').toLowerCase()
}

function canUseSyncRunsFor(serviceId: string | undefined | null): boolean {
    return syncRunChannelFor(serviceId) !== null
}

function syncRunChannelFor(serviceId: string | undefined | null): SyncRunChannel | null {
    const key = normalizeRunServiceId(serviceId)
    if (PERSISTED_SYNC_RUN_SERVICES.has(key)) return 'persisted'
    if (ORCHESTRATED_SYNC_RUN_SERVICES.has(key)) return 'orchestrator'
    return null
}

/** Solo el canal persistido tiene fila propia, cancelación e historial. */
function canPersistSyncRunFor(serviceId: string | undefined | null): boolean {
    return syncRunChannelFor(serviceId) === 'persisted'
}

function createLiveRun(channel: SyncRunChannel, startedAt: number): LiveSyncRun {
    return {
        channel,
        runId: null,
        startedAt,
        phase: 'started',
        status: 'running',
        seen: 0,
        imported: 0,
        reportedTotal: null,
        elapsedMs: 0,
        lastEventAt: startedAt,
        terminal: false,
    }
}

/** Cierra la corrida del orquestador con el resultado tipado del comando. */
function finishOrchestratedRun(accountId: number, result: ServiceSyncResult): void {
    const live = liveRuns[accountId]
    if (!live || live.channel !== 'orchestrator') return
    // `errors` agrupa los huecos de proveedor (Apple empuja ahí las warnings):
    // una corrida con huecos es parcial, nunca un verde limpio.
    const gaps = result.errors?.length ?? 0
    live.status = !result.success ? 'failed' : gaps > 0 ? 'partial' : 'completed'
    live.phase = 'completed'
    live.imported = result.imported_tracks_total ?? result.importedTracksTotal ?? live.imported
    live.terminal = true
    live.elapsedMs = Date.now() - live.startedAt
    live.lastEventAt = Date.now()
    stopTickerIfIdle()
}

/** Progreso del orquestador común (`sync-progress`) para la cuenta. */
function applyOrchestratedProgress(payload: any): void {
    const accountId = payload?.account_id
    const serviceId = typeof payload?.service === 'string' ? payload.service : ''
    if (typeof accountId !== 'number') return
    if (!ORCHESTRATED_SYNC_RUN_SERVICES.has(serviceId.toLowerCase())) return

    let live = liveRuns[accountId]
    if (!live || live.channel !== 'orchestrator') {
        // Un evento terminal aislado (corrida de otra ventana) no abre tarjeta.
        if (payload.terminal) return
        live = createLiveRun('orchestrator', Date.now())
        liveRuns[accountId] = live
        ensureRunTicker()
    }
    if (live.terminal) return

    if (typeof payload.phase === 'string' && payload.phase) live.phase = payload.phase
    if (typeof payload.status === 'string' && payload.status) live.status = payload.status
    if (typeof payload.current === 'number') live.seen = payload.current
    if (typeof payload.imported_tracks_total === 'number') live.imported = payload.imported_tracks_total
    // El total pertenece a la colección de ESTA fase; sin total, desconocido.
    live.reportedTotal = typeof payload.total === 'number' ? payload.total : null
    live.lastEventAt = Date.now()

    if (payload.terminal) {
        live.terminal = true
        live.status = payload.status || (payload.phase === 'failed' ? 'failed' : 'completed')
        live.elapsedMs = Date.now() - live.startedAt
        stopTickerIfIdle()
    }
}

function isSyncRunVisibleFor(acct: any): boolean {
    return (
        canUseSyncRunsFor(selectedService.value?.id) &&
        (Boolean(liveRuns[acct.id]) || Boolean(runHistory[acct.id]?.length))
    )
}

async function syncAccountNow(acct: any): Promise<void> {
    const serviceId: string | undefined = selectedService.value?.id
    const channel = syncRunChannelFor(serviceId)
    if (!channel) return
    if (syncingServices[normalizeRunServiceId(serviceId)]) {
        showToast('A sync is already running for this service', 'info')
        return
    }
    if (liveRuns[acct.id] && !liveRuns[acct.id]!.terminal) return

    liveRuns[acct.id] = createLiveRun(channel, Date.now())
    ensureRunTicker()

    if (channel === 'persisted') {
        try {
            const response = await syncRunsApi.startSyncRun(acct.id)
            const live = liveRuns[acct.id]
            if (live) {
                live.runId = response.run_id
                // Un fallo temprano puede emitir el terminal antes de que
                // llegue esta respuesta (sin orden garantizado entre ambos):
                // se aplica ahora para que la UI no quede en vivo (#653).
                const early = earlyRunTerminals.get(acct.id)
                earlyRunTerminals.delete(acct.id)
                if (early && early.run_id === response.run_id) applyRunTerminal(live, early)
            }
        } catch (e) {
            delete liveRuns[acct.id]
            stopTickerIfIdle()
            showToast(`${e instanceof Error ? e.message : String(e)}`, 'error')
        }
        return
    }

    // Apple Music: mismo motor y mismas preferencias que el Sync de la
    // tarjeta, pero con la cuenta elegida explícita (issue #68).
    const result = await importFromService(serviceId!, acct.id)
    const live = liveRuns[acct.id]
    if (!live || live.channel !== 'orchestrator') return
    if (result) {
        finishOrchestratedRun(acct.id, result)
    } else if (!live.terminal) {
        live.status = 'failed'
        live.phase = 'completed'
        live.terminal = true
        live.elapsedMs = Date.now() - live.startedAt
        live.lastEventAt = Date.now()
        stopTickerIfIdle()
    }
}

const earlyRunTerminals = new Map<number, any>()

function applyRunTerminal(live: any, payload: any): void {
    live.status = payload.status
    live.phase = payload.phase || 'finished'
    live.seen = payload.seen || live.seen
    live.imported = payload.imported || live.imported
    live.reportedTotal = payload.reported_total ?? live.reportedTotal
    live.elapsedMs = payload.elapsed_ms || live.elapsedMs || Date.now() - live.startedAt
    live.terminal = true
    stopTickerIfIdle()
}

async function cancelAccountRun(acct: any): Promise<void> {
    const live = liveRuns[acct.id]
    if (!live || live.terminal) return
    // El orquestador no expone bandera de cancelación: no se promete.
    if (live.channel !== 'persisted' || live.runId === null) return
    try {
        await syncRunsApi.cancelSyncRun(live.runId)
        showToast('Cancel requested; the run stops at the next page boundary', 'info')
    } catch (e) {
        showToast(`${e instanceof Error ? e.message : String(e)}`, 'error')
    }
}

async function refreshRunHistory(accountId: number): Promise<void> {
    try {
        // Estado en dos ejes + historial retenido (issue #71). El backend
        // agrega la cobertura por colección y devuelve las últimas 20 corridas.
        const status = await syncRunsApi.getAccountSyncStatus(accountId)
        if (!Array.isArray(status?.history)) {
            throw new Error('invalid account sync status payload')
        }
        runStatus[accountId] = status
        runHistory[accountId] = status.history
    } catch (e) {
        // Compatibilidad con backends sin el comando nuevo: el historial
        // simple sigue siendo suficiente para pintar la última corrida.
        try {
            runHistory[accountId] = await syncRunsApi.listSyncRuns(accountId, 20)
        } catch (fallbackError) {
            console.error('Failed to load sync run history:', fallbackError)
        }
        console.error('Failed to load account sync status:', e)
    }
}

/** Expande una corrida del historial y carga su cobertura por colección. */
async function toggleRunCoverage(run: SyncRunRecord): Promise<void> {
    if (expandedRuns[run.id] && runCoverage[run.id]) {
        expandedRuns[run.id] = false
        return
    }
    if (!runCoverage[run.id]) {
        try {
            runCoverage[run.id] = await syncRunsApi.getSyncRunCoverage(run.id)
        } catch (e) {
            showToast(`${e instanceof Error ? e.message : String(e)}`, 'error')
            return
        }
    }
    expandedRuns[run.id] = true
}

async function refreshRunHistoryForAccounts(accounts: any[]): Promise<void> {
    if (!canPersistSyncRunFor(selectedService.value?.id)) return
    await Promise.all(accounts.filter(acct => acct?.id).map(acct => refreshRunHistory(acct.id)))
}

// Reconciliación al abrir la ficha: si una corrida quedó a medio camino (o se
// perdió un evento), get_sync_run trae el estado real de la fila.
async function reconcileLiveRunsWithBackend(accounts: any[]): Promise<void> {
    for (const acct of accounts.filter(item => item?.id)) {
        const live = liveRuns[acct.id]
        if (!live || live.terminal || live.channel !== 'persisted' || live.runId === null) continue
        try {
            const record = await syncRunsApi.getSyncRun(live.runId)
            if (record.status !== 'running') {
                live.status = record.status
                live.imported = record.imported_total
                live.reportedTotal = record.reported_total
                live.terminal = true
                live.elapsedMs = Date.now() - live.startedAt
                stopTickerIfIdle()
            }
        } catch {
            // La corrida ya no existe: limpiar el estado vivo.
            delete liveRuns[acct.id]
            stopTickerIfIdle()
        }
    }
}

const globalTasks = useGlobalTasks()
const syncSettings = useSyncSettings()
const downloadSettings = useDownloadSettings()
const {
  services,
  rawServices,
  rawAccounts,
  serviceStatuses,
  isLoading,
  error: accountsError,
  fetchData,
  findAccountForService,
  // Identity helpers are owned by useAccountsStatus (single source of truth) so
  // AccountsView and SettingsServices always label an account the same way.
  resolveAccountIdentity,
  formatAccountLabel,
  pickPrimaryAccount,
  isOpaqueIdentityString,
  isValidEmail,
  NO_IDENTITY_LABEL,
  orderedAccounts,
  accountRowEmail,
  // Masked stored-credential state: what the account has on file, NEVER the
  // password/cookie/token itself.
  describeCredentialState,
  credentialStateIcon,
  storedCredentialState,
  // Vigencia de suscripción por cuenta (90c, #445): la fila muestra el estado
  // y la fecha REALES que leyó el backend; si faltan, lo dice sin inventarlas.
  subscriptionValidityFor,
  describeSubscription,
  // Pausa/backoff por cuenta (87b, #449): la fila distingue credencial
  // rechazada de proveedor/red no disponibles.
  accountPauseFor,
} = useAccountsStatus()
const highlightedAccountId = ref<number | null>(null)

const showServiceModal = ref(false)
const showSpotifyApiModal = ref(false)
const authLoading = ref<string | null>(null)
const syncingServices = reactive<Record<string, boolean>>({})
const importUrl = ref('')
const importUrlLoading = ref(false)
const spotifyApiCard = ref<InstanceType<typeof SpotifyApiConfigCard> | null>(null)

// ── Login en app por cuenta (issue #84) ────────────────────────────────────
// `start_account_login` devuelve en cuanto la ventana de webview está abierta;
// el desenlace del intento llega por `account-login-*`. La cuenta guardada se
// anuncia además por `auth-state-updated`, que esta vista ya escucha.
/**
 * Desenlace del intento. `gone`: terminó antes de que la vista tuviera sus
 * oyentes puestos, así que no se sabe si guardó la cuenta o falló; solo se
 * puede refrescar el estado real, sin toast inventado (#565).
 */
type AccountLoginOutcome = 'completed' | 'failed' | 'cancelled' | 'gone'
interface AccountLoginPayload {
  profile_key?: string
  account_id?: number
  /** `reconnected`: the login matched an existing account and refreshed it;
   *  `added`: a different user of the service, saved as a new account. */
  account_outcome?: 'reconnected' | 'added'
  /** Identity that matched an existing account (ADR-0007, decision 13). */
  matched_by?: 'external_user_id' | 'email' | 'no_identity' | 'selected_account' | null
  /** `false` when the provider did not say which user signed in. */
  identified?: boolean
  display_name?: string
  error?: string | null
}

// Reconnect vs new account (issue #94): the completed login says which case
// happened and the view explains it, with a shortcut to the account's card.
interface LoginResolution {
  outcome: 'reconnected' | 'added'
  serviceId: string
  accountId: number | null
  message: string
}
const loginResolution = ref<LoginResolution | null>(null)

function describeLoginResolution(serviceId: string, payload: AccountLoginPayload): LoginResolution {
  const accountId = typeof payload.account_id === 'number' ? payload.account_id : null
  const serviceName = services.value.find(s => s.id === serviceId)?.name ?? serviceId
  const account = accountId == null ? undefined : rawAccounts.value.find(a => a.id === accountId)
  const label = account ? formatAccountLabel(account) : payload.display_name || 'This account'
  if (payload.account_outcome === 'reconnected') {
    const how = payload.matched_by === 'email'
      ? 'the same email'
      : payload.matched_by === 'no_identity'
        ? `the existing ${serviceName} account (the provider reports no user id)`
        : payload.matched_by === 'selected_account'
          ? 'the account you chose to reconnect'
          : `the same ${serviceName} user`
    return {
      outcome: 'reconnected',
      serviceId,
      accountId,
      message: `${label} was already connected: Syncify recognised ${how} and refreshed its session. No duplicate was created and its library is kept.`,
    }
  }
  const siblings = rawAccounts.value.filter(a => a.id !== accountId && findServiceIdForAccount(a) === serviceId).length
  return {
    outcome: 'added',
    serviceId,
    accountId,
    message: payload.identified === false && siblings > 0
      ? `${serviceName} did not say which user signed in, so it was added as a new account instead of replacing one. To update an existing account, use Reauthenticate on it.`
      : siblings > 0
      ? `${label} is a different ${serviceName} user, so it was added as a new account. Your other ${serviceName} accounts are unchanged.`
      : `${label} was added as a new ${serviceName} account.`,
  }
}

function openLoginResolutionAccount() {
  const resolution = loginResolution.value
  if (!resolution) return
  const service = services.value.find(s => s.id === resolution.serviceId)
  if (service) void openServiceSettings(service)
  loginResolution.value = null
}

let loginOutcomeUnlisteners: UnlistenFn[] = []
/** Intento de login en curso: habilita «Cancel» mientras su ventana sigue abierta (#486). */
const activeLoginProfileKey = ref<string | null>(null)
/** Una sola petición de cancelación a la vez: un doble clic no pide dos veces. */
let loginCancelInFlight = false
/** Resuelve la espera del desenlace si la vista se desmonta: sin oyentes la
 *  promesa no volvería a asentarse nunca (#661). */
let pendingLoginWaitCancel: (() => void) | null = null
/** La vista ya se desmontó: una respuesta tardía de `start_*_login` no debe
 *  registrar oyentes en una vista muerta ni dejar el intento vivo (#661). */
let viewDisposed = false

function settlePendingLoginWait() {
  pendingLoginWaitCancel?.()
  pendingLoginWaitCancel = null
}

/**
 * Cancela el intento devuelto por `start_*_login` si la vista se desmontó
 * mientras el backend abría la ventana. `true` = no hay que esperar el
 * desenlace (no se registran oyentes).
 */
async function cancelLoginStartedAfterUnmount(profileKey: string): Promise<boolean> {
  if (!viewDisposed) return false
  await accountsApi.cancelAccountLogin(profileKey).catch(() => {})
  return true
}

async function cancelActiveLogin() {
  const profileKey = activeLoginProfileKey.value
  if (!profileKey || loginCancelInFlight) return
  loginCancelInFlight = true
  try {
    await accountsApi.cancelAccountLogin(profileKey)
    // Cancelar un intento que ya terminó responde `cancelled: false` y no es un
    // error (#565). En ambos casos la vista vuelve al estado inicial sin
    // esperar un `account-login-cancelled` que puede haberse perdido.
    settlePendingLoginWait()
  } catch (e) {
    showToast(`Could not cancel the login: ${safeAuthError(e)}`, 'error')
  } finally {
    loginCancelInFlight = false
  }
}

function unlistenLoginOutcome() {
  loginOutcomeUnlisteners.forEach(unlisten => unlisten())
  loginOutcomeUnlisteners = []
}

function awaitLoginOutcome(profileKey: string): Promise<{ outcome: AccountLoginOutcome; payload: AccountLoginPayload }> {
  activeLoginProfileKey.value = profileKey
  return new Promise(resolve => {
    let settled = false
    const finish = (outcome: AccountLoginOutcome, payload: AccountLoginPayload) => {
      if (settled) return
      settled = true
      pendingLoginWaitCancel = null
      if (activeLoginProfileKey.value === profileKey) activeLoginProfileKey.value = null
      unlistenLoginOutcome()
      resolve({ outcome, payload })
    }
    pendingLoginWaitCancel = () => finish('cancelled', { profile_key: profileKey })
    const settle = (outcome: AccountLoginOutcome) => (event: { payload?: AccountLoginPayload }) => {
      const payload = event?.payload ?? {}
      // Un intento vivo a la vez por diseño (backend): el profile_key filtra
      // cuando el payload lo trae.
      if (payload.profile_key && payload.profile_key !== profileKey) return
      finish(outcome, payload)
    }
    const register = (outcome: AccountLoginOutcome, event: string) =>
      listen<AccountLoginPayload>(event, settle(outcome)).then(unlisten => {
        // El intento pudo terminar mientras `listen` se resolvía: `finish` ya
        // limpió la lista y este oyente no debe quedar vivo.
        if (settled) unlisten()
        else loginOutcomeUnlisteners.push(unlisten)
      })
    // #565: el intento puede TERMINAR y emitir su evento antes de que estos
    // oyentes estén puestos, y ese evento no se repite: la vista se quedaba con
    // «Cancel» sobre un intento que ya no existía. Con los oyentes ya puestos,
    // preguntar al backend cierra la ventana; si sigue vivo, cualquier final
    // posterior llega por evento.
    void Promise.all([
      register('completed', TauriEvents.ACCOUNT_LOGIN_COMPLETED),
      register('failed', TauriEvents.ACCOUNT_LOGIN_FAILED),
      register('cancelled', TauriEvents.ACCOUNT_LOGIN_CANCELLED),
    ]).then(async () => {
      if (settled) return
      const alive = await accountsApi.isAccountLoginActive(profileKey).catch(() => true)
      if (settled || alive) return
      // Ya no está vivo y su evento se perdió. #576: el backend guarda el
      // desenlace (p. ej. un fallo al crear la ventana) para mostrarlo con su
      // motivo. Si no lo conoce, ni éxito ni error inventados: `gone` refresca
      // el estado real.
      const recorded = await accountsApi.getAccountLoginOutcome(profileKey).catch(() => null)
      const known = recorded && ['completed', 'failed', 'cancelled'].includes(recorded.outcome)
      if (known) finish(recorded.outcome, recorded.payload as AccountLoginPayload)
      else finish('gone', { profile_key: profileKey })
    })
  })
}

onBeforeUnmount(() => {
  clearInterval(activityTicker)
  viewDisposed = true
  window.removeEventListener('keydown', onDetailsKeydown)
  const profileKey = activeLoginProfileKey.value
  if (profileKey) {
    // Salir de Cuentas no deja el intento vivo: sin la vista no hay panel para
    // verlo ni «Cancel», y el siguiente Connect chocaría con él hasta el
    // timeout del backend (#661).
    void accountsApi.cancelAccountLogin(profileKey).catch(() => {})
  }
  settlePendingLoginWait()
  unlistenLoginOutcome()
})

/**
 * Identity line shown on a service card. Uses the shared resolver so it can
 * never diverge from SettingsServices, and never renders an opaque id.
 */
function accountCount(service: { accountCounts: { accountId: number; reported: string; imported: string; completeness: string; stale: boolean; scannedAt: string | null }[] }, accountId: number) {
  return service.accountCounts.find(item => item.accountId === accountId)
}

function completenessLabel(value: string | undefined): string {
  if (value === 'complete') return 'Complete'
  if (value === 'partial') return 'Partial scan'
  return 'Completeness unknown'
}

function scannedLabel(value: string | null): string {
  const date = value ? parseSqliteUtc(value) : null
  return date ? `Last scanned ${formatRelativeTime(date)}` : 'Never scanned'
}

function accountLabelCollision(accounts: { id: number; display_name?: string | null; email?: string | null }[], account: { id: number; display_name?: string | null; email?: string | null }) {
  return accounts.filter(item => formatAccountLabel(item) === formatAccountLabel(account)).length > 1
}

// ── Detalles de cuenta (#801) ────────────────────────────────────────────
/** Cuenta cuyo modal de detalles está abierto, con el servicio al que pertenece. */
const detailsTarget = ref<{ serviceId: string; accountId: number } | null>(null)

/** Siempre sale del estado vivo: si la cuenta desaparece, el modal se cierra solo. */
const detailsContext = computed(() => {
  const target = detailsTarget.value
  if (!target) return null
  const service = services.value.find(item => item.id === target.serviceId)
  const account = service?.accounts.find(item => item.id === target.accountId)
  return service && account ? { service, account } : null
})

function openAccountDetails(serviceId: string, accountId: number) {
  detailsTarget.value = { serviceId, accountId }
}

function closeAccountDetails() {
  detailsTarget.value = null
}

function onDetailsKeydown(event: KeyboardEvent) {
  // El diálogo de baja se abre encima: Escape lo cierra a él primero.
  if (event.key === 'Escape' && detailsTarget.value && !deleteDialogAccount.value) closeAccountDetails()
}

watch(() => detailsContext.value === null, closed => {
  if (closed) window.removeEventListener('keydown', onDetailsKeydown)
  else window.addEventListener('keydown', onDetailsKeydown)
})

/**
 * Icono de estado de la fila compacta. Prioridad: ciclo de vida, credencial
 * rechazada, suscripción caducada, pausa/backoff, aviso de plan; el resto, sano.
 * El texto completo vive en el modal de detalles.
 */
function accountStatusIndicator(account: {
  id: number
  state?: AccountLifecycleState
  credentials_invalid?: boolean | null
  streaming_entitled?: boolean | null
}): { icon: string; tone: 'ok' | 'warning' | 'error' | 'muted'; label: string } {
  const state = accountState(account)
  if (state === 'archived') return { icon: 'inventory_2', tone: 'muted', label: 'Archived' }
  if (state === 'disabled') return { icon: 'pause_circle', tone: 'muted', label: 'Disabled' }
  if (account.credentials_invalid) return { icon: 'error', tone: 'error', label: 'Reconnect required' }
  const subscription = subscriptionDisplay(account.id)
  if (subscription?.expired) return { icon: 'warning', tone: 'error', label: 'Subscription expired' }
  const pause = accountPauseNotice(account.id)
  if (pause) return { icon: pause.icon, tone: pause.tone, label: pause.title }
  if (subscriptionFor(account.id)?.serves_previews) {
    return { icon: 'warning', tone: 'warning', label: 'Only getting 30-second previews' }
  }
  if (account.streaming_entitled === false) {
    return { icon: 'warning', tone: 'warning', label: 'No streaming on this plan' }
  }
  if (subscription?.status === 'active') {
    return { icon: 'verified', tone: 'ok', label: `Subscription: ${subscription.label}` }
  }
  if (subscription) return { icon: 'help', tone: 'muted', label: `Subscription: ${subscription.label}` }
  return { icon: 'check_circle', tone: 'ok', label: 'Connected' }
}

/** Validity row of one account, or null when the backend did not report it. */
function subscriptionFor(accountId: number) {
  return subscriptionValidityFor(accountId)
}

/** What the card may render for that account's subscription (or null). */
function subscriptionDisplay(accountId: number) {
  const account = rawAccounts.value.find(item => item?.id === accountId)
  return describeSubscription(
    subscriptionValidityFor(accountId),
    account ? findServiceIdForAccount(account) : null,
  )
}

/**
 * Aviso de pausa/backoff de una cuenta (87b, #449).
 *
 * `invalid_credentials` detiene la cuenta hasta reautenticar y ofrece la
 * acción; `provider_unavailable`/`network` solo esperan backoff y NO ofrecen
 * reautenticar, porque la credencial sigue siendo válida (ADR-0007, 12).
 */
function accountPauseNotice(accountId: number): {
  tone: 'error' | 'warning'
  icon: string
  title: string
  detail: string
  retryAt: string
} | null {
  const pause = accountPauseFor(accountId)
  if (!pause) return null
  if (pause.reason === 'invalid_credentials' || (pause.paused && pause.failure === 'auth_expired')) {
    return {
      tone: 'error',
      icon: 'key_off',
      title: 'Reconnect required',
      detail: 'The provider rejected this account\'s credential. Sync and downloads are paused for this account only.',
      retryAt: '',
    }
  }
  if (pause.reason === 'provider_unavailable') {
    return {
      tone: 'warning',
      icon: 'cloud_off',
      title: 'Provider unavailable',
      detail: 'The provider is not responding. This account stays connected and sync retries automatically.',
      retryAt: formatPauseRetry(pause.retry_at),
    }
  }
  if (pause.reason === 'network') {
    return {
      tone: 'warning',
      icon: 'wifi_off',
      title: 'Network unavailable',
      detail: 'No connection to the provider. Sync retries automatically when the network returns.',
      retryAt: formatPauseRetry(pause.retry_at),
    }
  }
  return null
}

/** Instante de reintento legible; vacío si el backend no lo dio. */
function formatPauseRetry(value: string | null): string {
  if (!value) return ''
  const date = parseSqliteUtc(value)
  if (!date) return ''
  return `${date.toISOString().slice(0, 16).replace('T', ' ')} UTC`
}

function formatAccountUser(service?: any): string {
  if (!service) return NO_IDENTITY_LABEL
  const acct = pickPrimaryAccount(service.accounts)
  if (acct) return formatAccountLabel(acct)
  // No account row: the backend may still expose a status-level email. It is
  // only used when it is a real, validated email.
  if (isValidEmail(service.email)) return String(service.email)
  return NO_IDENTITY_LABEL
}

/**
 * `orderedAccounts`, `accountRowEmail` and the credential-state helpers live in
 * useAccountsStatus (the single owner of the account data model) so AccountsView,
 * SettingsServices and MigrationView cannot diverge. They are destructured here
 * for the template.
 */

/** Canonical icon (Material Symbols) for a service by its display name. */
function getServiceIconForName(serviceName: string): string {
  return SERVICE_ICON_SYMBOLS[String(serviceName || '').toLowerCase()] || 'cloud'
}

/**
 * Reautentica UNA cuenta (87b, #449; S-29): todo «Reconnect» de una cuenta.
 *
 * Usa el comando aditivo que resuelve el servicio en el backend desde la fila
 * de la cuenta, espera el resultado del webview y recarga. Al completar, el
 * guardado limpia `credentials_invalid` solo en la fila que casa por identidad:
 * las demás cuentas conservan su estado y su biblioteca.
 */
async function reauthenticateAccount(account: any) {
  const accountId = typeof account?.id === 'number' ? account.id : null
  if (accountId == null) return
  const serviceId = findServiceIdForAccount(account)
  // #662: un login a la vez.
  if (authLoading.value !== null) return
  authLoading.value = serviceId ?? 'reauth'
  try {
    if (serviceId === 'spotify') {
      const spotifyConfig = await ensureSpotifyApiConfigLoaded()
      if (spotifyConfig !== null && !spotifyConfig.configured) {
        handleSpotifyCredentialsError()
        return
      }
    }
    if (serviceId) void revealLoginPanel(serviceId)
    const started = await accountsApi.reauthenticateAccount(accountId)
    if (await cancelLoginStartedAfterUnmount(started.profile_key)) return
    const { outcome, payload } = await awaitLoginOutcome(started.profile_key)
    if (outcome === 'completed') {
      await fetchData()
      highlightedAccountId.value = typeof payload.account_id === 'number' ? payload.account_id : accountId
      if (serviceId && payload.account_outcome) {
        loginResolution.value = describeLoginResolution(serviceId, payload)
      }
      if (payload.account_outcome === 'added') {
        showToast(`That sign-in added a new account; ${formatAccountLabel(account)} still needs to reconnect`, 'error')
      } else {
        showToast(
          `Reconnected ${formatAccountLabel(account)}: sync and downloads resumed for this account`,
          'success',
        )
      }
    } else if (outcome === 'failed') {
      showToast(`Failed to reconnect: ${safeAuthError(payload.error ?? 'Authentication failed')}`, 'error')
    } else if (outcome === 'gone') {
      // #565: terminó antes de que hubiera oyentes; pudo reconectar la cuenta,
      // así que se refresca el estado real sin toast inventado.
      await fetchData()
    }
    // `cancelled`: no account, no half profile; the pause stays as it was.
  } catch (e) {
    showToast(`Connection error: ${safeAuthError(e)}`, 'error')
  } finally {
    authLoading.value = null
  }
}

/** Resolve the service id (string) for an account row coming from either view. */
function findServiceIdForAccount(account: any): string | null {
  if (!account) return null
  if (typeof account.service_name === 'string' && account.service_name) return account.service_name
  if (typeof account.service_id === 'number') {
    const svc = rawServices.value.find(s => s.id === account.service_id)
    if (svc) return svc.name
  }
  return null
}

/**
 * S196: the Spotify connect flow resolves its API credentials from DB settings
 * first. Loading the status here rehydrates that backend cache before any
 * connect attempt, and lets us guide the user to the config panel on failure.
 */
async function ensureSpotifyApiConfigLoaded(): Promise<SpotifyApiConfig | null> {
  try {
    return await accountsApi.getSpotifyApiConfig()
  } catch (e) {
    console.warn('Failed to preload Spotify settings:', e)
    return null
  }
}

function handleSpotifyCredentialsError() {
  showToast('Missing Spotify credentials (Client ID / Secret). Configure them in the popup — instructions are included.', 'error')
  showSpotifyApiModal.value = true
  spotifyApiCard.value?.openInstructions()
}

/**
 * Reduce a raw backend error string to a safe, non-secret classification.
 *
 * Backend messages for auth/sync failures are provider-authored and can embed
 * cookies, tokens or credential material. They are classified here instead of
 * being echoed into the DOM (cards or the activity log).
 */
function classifyAuthFailure(raw: string): string {
  const msg = String(raw || '')
  if (msg.includes('Decryption error')) {
    return 'Stored credentials could not be read — reconnect this account'
  }
  if (msg.includes('RequiresAuth')) {
    return 'Authentication required — reconnect this account'
  }
  return 'Authentication failed — reconnect this account'
}

function isSpotifyCredentialsError(errorMsg: string): boolean {
  return errorMsg.includes('SPOTIFY_CLIENT_ID') || errorMsg.includes('SPOTIFY_CLIENT_SECRET')
}

async function onSpotifyApiSaved(configuredFlag: boolean) {
  if (configuredFlag) {
    showToast('Spotify credentials saved. Now press "Connect" on the Spotify card.', 'success')
    showSpotifyApiModal.value = false
  } else {
    showToast('Spotify credentials deleted.', 'info')
  }
}

// ---- Granularidad del sync manual (issue #78, ADR-0006 decisión 25) ----
// Cuenta entera o una sola colección, por el orquestador común. La UI no
// bloquea si el servicio ya sincroniza: el backend encola la petición y lo
// avisa con la fase `queued` de `sync-progress`.
const SYNC_SCOPE_OPTIONS: { value: ManualSyncScope; label: string }[] = [
    { value: 'account', label: 'Whole account' },
    { value: 'favorites', label: 'Favorites only' },
    { value: 'playlists', label: 'Playlists only' },
    { value: 'albums', label: 'Albums only' },
    { value: 'artists', label: 'Artists only' },
]

/** Colecciones que el proveedor no expone: la UI no las ofrece. */
const UNSUPPORTED_SYNC_SCOPES: Record<string, ManualSyncScope[]> = {
    soundcloud: ['albums', 'artists'],
    apple_music: ['artists'],
}

interface ScopedSync {
    scope: ManualSyncScope
    queued: boolean
}

const scopedSyncs = reactive<Record<number, ScopedSync | undefined>>({})

function syncScopeOptionsFor(serviceId: string | undefined | null) {
    const unsupported = UNSUPPORTED_SYNC_SCOPES[normalizeRunServiceId(serviceId)] ?? []
    return SYNC_SCOPE_OPTIONS.filter(option => !unsupported.includes(option.value))
}

function syncScopeLabel(scope: ManualSyncScope): string {
    return SYNC_SCOPE_OPTIONS.find(option => option.value === scope)?.label ?? scope
}

function scopedSyncLabel(accountId: number): string {
    const pending = scopedSyncs[accountId]
    if (!pending) return ''
    const what = syncScopeLabel(pending.scope).toLowerCase()
    return pending.queued ? `Queued: ${what}` : `Syncing: ${what}`
}

/** `queued` mientras el servicio está ocupado; cualquier otra fase es su turno. */
function applyScopedSyncProgress(payload: any): void {
    const accountId = payload?.account_id
    if (typeof accountId !== 'number') return
    const pending = scopedSyncs[accountId]
    if (!pending || typeof payload.phase !== 'string') return
    pending.queued = payload.phase === 'queued'
}

function onSyncScopeSelected(acct: any, event: Event): void {
    const select = event.target as HTMLSelectElement | null
    const scope = select?.value as ManualSyncScope | undefined
    if (select) select.value = ''
    if (scope) void syncAccountInScope(acct, scope)
}

async function syncAccountInScope(acct: any, scope: ManualSyncScope): Promise<void> {
    if (scopedSyncs[acct.id]) return
    scopedSyncs[acct.id] = { scope, queued: false }
    const label = syncScopeLabel(scope).toLowerCase()
    try {
        const result = await syncRunsApi.syncAccountScope(acct.id, scope)
        const gaps = result.errors?.length ?? 0
        if (!result.success) {
            showToast(`Sync (${label}) failed — check the service connection`, 'error')
        } else if (gaps > 0) {
            showToast(`Sync (${label}) finished with ${gaps} gap(s)`, 'info')
        } else {
            showToast(`Sync (${label}) completed`, 'success')
        }
        await fetchData()
        await eventBus.emit('library-updated')
    } catch (e) {
        const msg = e instanceof Error ? e.message : String(e)
        showToast(msg.includes('RequiresAuth') ? 'Authentication required for this account' : msg, 'error')
    } finally {
        delete scopedSyncs[acct.id]
    }
}

/** Tapa tokens largos (sesión, cookies) antes de mostrar un error del proveedor. */
function redactSecrets(message: string): string {
  return message.replace(/[A-Za-z0-9_\-.~+/=]{32,}/g, '…')
}

function showToast(message: string, type: 'success' | 'error' | 'info' = 'success') {
  if (type === 'success') {
    toast.success(message)
  } else if (type === 'error') {
    toast.error(message)
  } else {
    toast.info(message)
  }
}



// Preserve the actual IPC error message, but never render tokens, URLs with query
// parameters, or credential-bearing provider responses in a toast.
function safeAuthError(error: unknown): string {
  const message = error instanceof Error ? error.message : typeof error === 'string' ? error : 'Unknown authentication error'
  return message
    .replace(/https?:\/\/\S+/gi, '[URL hidden]')
    .replace(/\b(?:Bearer\s+|sp_dc\s*[=:]\s*|sp_key\s*[=:]\s*|access_token\s*[=:]\s*|refresh_token\s*[=:]\s*|client_secret\s*[=:]\s*)\S+/gi, '[credential hidden]')
    .slice(0, 300)
}

/**
 * S-37: el panel de Tidal y «Cancel» viven en la tarjeta del servicio; un login
 * pedido desde el modal de ajustes lo cierra y deja la tarjeta a la vista.
 */
async function revealLoginPanel(serviceId: string): Promise<void> {
  if (!showSettingsModal.value) return
  showSettingsModal.value = false
  activeSection.value = 'services'
  selectedServiceId.value = serviceId
  await nextTick()
  document
    .querySelector(`[data-testid="service-card-${serviceId}"]`)
    ?.scrollIntoView?.({ block: 'center' })
}

// Connect service from the "Add New Service" modal.
async function connectService(service: { id: string; name: string }) {
  showServiceModal.value = false
  await connectServiceFromCard(service.id)
}

// Connect (or link another account) through the in-app webview login (issue
// #84). The empty state uses this exact path: six cards, one click, no wizard.
async function connectServiceFromCard(serviceId: string) {
  // #662: un login a la vez. Un segundo Connect (desde «Add Connection» o el
  // modal de la cuenta) pisaba `authLoading` y ocultaba «Working…»/«Cancel»
  // del intento en curso.
  if (authLoading.value !== null) return
  authLoading.value = serviceId

  try {
    // S196/#597: Spotify needs its own API credentials. Without them the
    // backend rejects the attempt before opening a window and reports it as a
    // cancellation, so the button used to look mute. Check first and send the
    // user to the credentials panel with instructions instead.
    if (serviceId === 'spotify') {
      const spotifyConfig = await ensureSpotifyApiConfigLoaded()
      // #609: null significa que la LECTURA falló, no que falten credenciales:
      // tratarlo como «sin configurar» mostraba «Missing Spotify credentials»
      // y abría el panel con credenciales guardadas. Antes de #597 el clic
      // seguía al backend, que sabe la respuesta real (y si de verdad faltan,
      // su error cae en el catch de conexión); solo una lectura correcta con
      // configured:false abre el panel de credenciales.
      if (spotifyConfig !== null && !spotifyConfig.configured) {
        handleSpotifyCredentialsError()
        return
      }
    }
    void revealLoginPanel(serviceId)
    const started = await accountsApi.startAccountLogin(serviceId)
    if (await cancelLoginStartedAfterUnmount(started.profile_key)) return
    const { outcome, payload } = await awaitLoginOutcome(started.profile_key)

    if (outcome === 'completed') {
      // Refresh in place: the empty state becomes the normal account list
      // without reloading the view (ADR-0007 decision 15).
      await fetchData()
      highlightedAccountId.value = typeof payload.account_id === 'number' ? payload.account_id : null
      if (payload.account_outcome) {
        loginResolution.value = describeLoginResolution(serviceId, payload)
        showToast(
          payload.account_outcome === 'reconnected'
            ? `Reconnected existing ${serviceId} account`
            : `Added a new ${serviceId} account`,
          'success',
        )
      } else {
        showToast(`Connected to ${formatServiceName(serviceId)}`, 'success')
      }
    } else if (outcome === 'failed') {
      const error = payload.error ?? 'Authentication failed'
      showToast(`Failed to connect: ${safeAuthError(error)}`, 'error')
      if (serviceId === 'spotify' && isSpotifyCredentialsError(String(error))) {
        handleSpotifyCredentialsError()
      }
    } else if (outcome === 'gone') {
      // #565: terminó antes de que hubiera oyentes; pudo guardar la cuenta y no
      // se sabe cuál es el desenlace. Refrescar el estado real, sin toast.
      await fetchData()
    }
    // `cancelled`: the window was closed; no account and no half profile exist.
  } catch (e) {
    const errorMsg = String(e)
    if (isSpotifyCredentialsError(errorMsg)) {
      handleSpotifyCredentialsError()
    } else {
      showToast(`Connection error: ${safeAuthError(e)}`, 'error')
    }
  } finally {
    authLoading.value = null
  }
}

// Disconnect service
/**
 * Cuentas con una acción en curso (desconectar, borrar, activar, cambiar de
 * estado). Mientras dure, sus botones se apagan y un segundo clic no lanza
 * otra petición: el video del 2026-12-01 mostró ocho borrados de una cuenta.
 */
const busyAccountIds = ref<number[]>([])
const SYNCING_REASON = 'Syncing now. Wait for it to finish before removing or re-syncing.'
/** S-38: quitar o resetear mientras la sync escribe deja filas huérfanas. */
function isAccountSyncing(accountId: number, serviceId: string | null | undefined): boolean {
  const live = liveRuns[accountId]
  return Boolean((serviceId && syncingServices[serviceId.toLowerCase()]) || (live && !live.terminal))
}
function isAccountBusy(accountId: number | null | undefined): boolean {
  return accountId != null && busyAccountIds.value.includes(accountId)
}
async function withAccountBusy(accountId: number, action: () => Promise<void>): Promise<void> {
  if (isAccountBusy(accountId)) return
  busyAccountIds.value = [...busyAccountIds.value, accountId]
  try {
    await action()
  } finally {
    busyAccountIds.value = busyAccountIds.value.filter(id => id !== accountId)
  }
}

async function disconnectService(serviceId: string, accountId?: number) {
  const id = accountId ?? findAccountForService(serviceId)?.id
  if (id == null || isAccountBusy(id)) return

  // SP-04: Confirmation dialog for destructive disconnect action
  const isTest = typeof process !== 'undefined' && process.env?.VITEST === 'true'
  if (!isTest) {
    const ok = await askConfirm(`Disconnect the ${serviceId} account? You will need to sign in again to sync.`, {
      title: 'Disconnect account',
      confirmLabel: 'Disconnect',
    })
    if (!ok) return
  }

  authLoading.value = serviceId
  await withAccountBusy(id, async () => {
    try {
      // Cerrar sesión (issue #91, ADR-0007 decisión 9): borra credencial y
      // perfil cifrado de ESA cuenta, conserva la cuenta y su biblioteca y la
      // deja «sin sesión» hasta reautenticar. Nunca borra la fila ni sus datos.
      const summary = await accountsApi.logoutAccount(id)
      applyLoggedOutAccount(summary.account_id)
      await fetchData()
      showToast(`Disconnected from ${serviceId}: account and library kept, reconnect to sync again`, 'success')
    } catch (e) {
      showToast(`Failed to disconnect: ${e}`, 'error')
    } finally {
      authLoading.value = null
    }
  })
}

/**
 * Refleja el cierre de sesión en la lista ya cargada antes de que el backend
 * vuelva a contestar: la tarjeta muestra «Reauth» y deja de aparecer activa
 * sin esperar a una recarga (criterio del issue #91).
 */
function applyLoggedOutAccount(accountId: number) {
  const account = rawAccounts.value.find(a => a.id === accountId)
  if (!account) return
  account.is_active = false
  account.credentials_invalid = true
  account.invalid_reason = 'logged_out'
  account.last_auth_error = 'Session closed by the user'
  account.credential_state = {
    kind: 'none',
    has_password: false,
    has_cookie: false,
    has_token: false,
    has_credential: false,
    auto_refreshable: false,
  }
}

async function activateAccount(accountId: number) {
  await withAccountBusy(accountId, async () => {
    try {
      await accountsApi.setActiveAccount(accountId)
      highlightedAccountId.value = accountId
      await fetchData()
    } catch (e) {
      showToast(`Failed to activate account: ${e}`, 'error')
    }
  })
}

// ---- Ciclo de vida de cuenta (issue #85, ADR-0007 decisión 3) ----

/** Estado efectivo de la tarjeta: los payloads legacy (sin migración 0107) son habilitados. */
function accountState(account: { state?: AccountLifecycleState } | null | undefined): AccountLifecycleState {
  return account?.state ?? 'enabled'
}

/**
 * Transition of the lifecycle state. Disabling or archiving stops sync and
 * downloads of this account on the backend; archiving additionally hides the
 * row from the main list (it stays reachable under "Manage accounts").
 */
async function setAccountLifecycle(accountId: number, newState: AccountLifecycleState) {
  await withAccountBusy(accountId, async () => {
    try {
      const change = await accountsApi.setAccountState(accountId, newState)
      if (change.changed) {
        showToast(
          change.new_state === 'enabled'
            ? 'Account enabled: sync and downloads resume'
            : change.new_state === 'archived'
              ? 'Account archived: hidden and stopped; everything kept'
              : 'Account disabled: sync and downloads stopped; everything kept',
          'success',
        )
      }
      await fetchData()
    } catch (e) {
      showToast(`Failed to change account state: ${e}`, 'error')
    }
  })
}

// El diálogo de borrado explica consecuencias ANTES de ejecutarlas: pistas
// canónicas, fuentes y archivos se conservan; el audio se borra solo con la
// casilla aparte, nunca implícito (ADR-0007 decisión 3).
const deleteDialogAccount = ref<{ id: number; label: string } | null>(null)
const deleteAudioChecked = ref(false)
/** Borrado en curso: un segundo clic no lanza otro `delete_account`. */
const deletingAccount = ref(false)

function openDeleteDialog(account: { id: number; display_name?: string | null; email?: string | null }) {
  deleteDialogAccount.value = { id: account.id, label: formatAccountLabel(account) }
  deleteAudioChecked.value = false
}

function cancelDeleteDialog() {
  deleteDialogAccount.value = null
  deleteAudioChecked.value = false
}

async function confirmDeleteAccount() {
  if (!deleteDialogAccount.value || deletingAccount.value) return
  const accountId = deleteDialogAccount.value.id
  if (isAccountBusy(accountId)) {
    showToast('This account is still busy with another action; try again when it finishes', 'info')
    return
  }
  const target = rawAccounts.value.find(a => a.id === accountId)
  if (isAccountSyncing(accountId, findServiceIdForAccount(target))) {
    showToast(SYNCING_REASON, 'info')
    return
  }
  await withAccountBusy(accountId, async () => {
    deletingAccount.value = true
    try {
      const summary = await accountsApi.deleteAccount(accountId, deleteAudioChecked.value)
      showToast(
        summary.delete_audio
          ? `Account deleted; ${summary.audio_files_deleted} audio file(s) removed`
          : 'Account deleted. Canonical tracks, sources and downloaded files were kept',
        'success',
      )
      cancelDeleteDialog()
      if (highlightedAccountId.value === accountId) highlightedAccountId.value = null
      await fetchData()
    } catch (e) {
      showToast(`Failed to delete account: ${e}`, 'error')
    } finally {
      deletingAccount.value = false
    }
  })
}

/**
 * Per-account re-sync: delete only what THIS account imported (library
 * entries, favorites, playlists, import counters) and run its full sync again.
 * The account row, its credentials, downloads and every other account stay.
 */
async function resyncAccount(serviceId: string, accountId: number) {
  const serviceKey = serviceId.toLowerCase()
  const serviceName = services.value.find(item => item.id === serviceKey)?.name || serviceId
  if (syncingServices[serviceKey]) {
    showToast(`${serviceName} sync already in progress`, 'info')
    return
  }
  const confirmed = await askConfirm(
    `Re-sync this ${serviceName} account from scratch? Its imported tracks, favorites, playlists and counters will be deleted. The account, its credentials and your downloads are kept.`,
    { title: 'Re-sync from scratch', variant: 'danger', confirmLabel: 'Re-sync' },
  )
  if (!confirmed) return
  try {
    const reset = await accountsApi.resetAccountSyncData(accountId)
    showToast(
      `${serviceName}: cleared ${reset.library_entries} library entries, ${reset.favorites} favorites and ${reset.playlists} playlists — re-syncing...`,
      'info',
    )
    showSettingsModal.value = false
    await fetchData()
    await importFromService(serviceId, accountId)
  } catch (e) {
    const msg = e instanceof Error ? e.message : String(e)
    showToast(`Failed to reset ${serviceName} sync data: ${msg}`, 'error')
  }
}

// Inline rename of one account, used from the settings modal: the name is the
// user's decision, and the backend marks it custom so no login or automatic
// identity refresh can overwrite it.
const renamingAccountId = ref<number | null>(null)
const renameAccountValue = ref('')

function startAccountRename(account: { id: number; display_name?: string | null }) {
  renamingAccountId.value = account.id
  renameAccountValue.value = (account.display_name || '').trim()
}

function cancelAccountRename() {
  renamingAccountId.value = null
  renameAccountValue.value = ''
}

async function saveAccountRename(accountId: number) {
  const name = renameAccountValue.value.trim()
  if (!name) {
    showToast('Account name cannot be empty', 'error')
    return
  }
  try {
    await accountsApi.setAccountDisplayName(accountId, name)
    renamingAccountId.value = null
    renameAccountValue.value = ''
    await fetchData()
    showToast('Account name updated', 'success')
  } catch (e) {
    const msg = e instanceof Error ? e.message : String(e)
    showToast(`Failed to rename account: ${msg}`, 'error')
  }
}

/**
 * Best-effort identity refresh, once per app session: fills in the
 * email/username of accounts still carrying the generic service name so twins
 * can be told apart. Runs as an automatic task (`origin: 'auto'`): the header
 * bar only follows user-started processes (BP-05), while the bottom panel
 * still shows the work. Failures stay silent and are retried next session.
 */
async function refreshAccountIdentitiesOnce() {
  if (!claimIdentityRefreshRun()) return
  const taskId = globalTasks.addTask({
    id: globalTasks.generateTaskId('identity', 'accounts'),
    type: 'metadata',
    name: 'Account identity refresh',
    description: 'Looking up account names from services',
    status: 'running',
    progress: 0,
    origin: 'auto',
  })
  try {
    const summary = await accountsApi.refreshAccountIdentities()
    globalTasks.completeTask(taskId, true)
    if (summary && summary.updated > 0) {
      await fetchData()
    }
  } catch {
    // Cosmetic work: keep it out of the panel and retry on the next open.
    globalTasks.removeTask(taskId)
  }
}

// Service-level Reconnect: re-authenticate the account the card reports. Only a
// service without any account starts a generic login.
async function reconnectService(serviceId: string) {
  const account = findAccountForService(serviceId)
  if (account) await reauthenticateAccount(account)
  else await connectServiceFromCard(serviceId)
}

// Import from URL - parse and enqueue streaming service URL (C-03)
async function handleImportUrl() {
  if (!importUrl.value.trim()) {
    showToast('Please enter a URL to import', 'error')
    return
  }

  importUrlLoading.value = true
  const rawUrl = importUrl.value.trim()

  try {
    const result = await enqueueDownloads({ target: 'url', url: rawUrl })

    // Format service name nicely
    const serviceName = formatServiceName(result.service)
    const contentType = result.content_type.charAt(0).toUpperCase() + result.content_type.slice(1)

    showToast(`Added to download queue: ${serviceName} ${contentType} (${result.id})`, 'success')

    activityLog.value.unshift({
      id: Date.now(),
      at: Date.now(),
      service: serviceName,
      serviceIcon: getServiceIconForName(serviceName),
      action: 'Imported from URL',
      result: `Added ${contentType} (${result.id}) to download queue`,
      success: true,
    })

    // Clear the input after successful parse & enqueue
    importUrl.value = ''
  } catch (e: any) {
    const msg = String(e?.message || e)
    if (msg.includes('individual tracks')) {
      showToast('Only individual tracks can be imported by URL (not full playlists)', 'error')
    } else {
      showToast(`Failed to parse/import URL: ${msg}`, 'error')
    }
  } finally {
    importUrlLoading.value = false
  }
}

// Sync favorites only for a service
async function syncFavoritesOnly(serviceName: string) {
  const serviceKey = serviceName.toLowerCase()
  if (syncingServices[serviceKey]) {
    showToast(`${serviceName} sync already in progress`, 'info')
    return
  }
  
  syncingServices[serviceKey] = true
  showToast(`Syncing ${serviceName} favorites...`, 'info')
  try {
    const res = await libraryApi.syncFavorites(serviceKey, 'all', findAccountForService(serviceKey)?.id)
    const count = (res as any)?.imported ?? (res as any)?.imported_count ?? 'all'
    showToast(`Favorites synced from ${serviceName} (${count} items)`, 'success')
    await fetchData()
  } catch (e: any) {
    console.error('Failed to sync favorites:', e)
    showToast(`Failed to sync favorites: ${e?.message || e}`, 'error')
  } finally {
    syncingServices[serviceKey] = false
  }
}

// TASK-108: import Qobuz purchases into the library with is_purchased = 1 (IN-5)
async function importQobuzPurchases() {
  if (syncingServices['qobuz']) {
    showToast('Qobuz sync already in progress', 'info')
    return
  }
  syncingServices['qobuz'] = true
  showToast('Importing Qobuz purchases...', 'info')
  try {
    const res = await accountsApi.importQobuzPurchases()
    showToast(`Qobuz purchases: ${res.imported} imported, ${res.skipped} processed${res.errors.length ? `, ${res.errors.length} errors` : ''}`, res.errors.length ? 'info' : 'success')
  } catch (e) {
    const msg = e instanceof Error ? e.message : String(e)
    showToast(msg.includes('RequiresAuth') ? 'Qobuz authentication required' : msg, 'error')
  } finally {
    syncingServices['qobuz'] = false
  }
}

// Import from service using unified sync_service with real auth & preferences
// R3: Apple Music and SoundCloud use the same full sync as the rest;
// the old `partialCatalogServices` veto no longer exists.
async function importFromService(serviceName: string, accountId?: number): Promise<ServiceSyncResult | null> {
  const serviceKey = serviceName.toLowerCase()

  // Prevent duplicate sync calls if already syncing this service
  if (syncingServices[serviceKey]) {
    showToast(`${serviceName} sync already in progress`, 'info')
    return null
  }
  
  syncingServices[serviceKey] = true
  
  // Start task in global task system (frontend-owned)
  const requestedAccountId = accountId ?? findAccountForService(serviceKey)?.id
  const taskId = globalTasks.startSyncTask(serviceName, undefined, requestedAccountId)
  showToast(`Syncing ${serviceName}...`, 'info')
  
  try {
    const syncRes = await accountsApi.syncService(serviceKey, requestedAccountId)

    // Genuine auth failures reject the invoke with a `RequiresAuth:` error and
    // are handled in the catch below. A resolved sync result with per-item
    // errors is never an auth failure: classifying those strings by substring
    // turned provider IDs containing "401" into a false reconnect prompt.
    if (!syncRes.success) {
      // S-35: el motivo real va en el aviso (con «Copy full message»), con los
      // tokens largos tapados porque un texto del proveedor puede llevar
      // material de sesión. Un fallo sin errores listados también es un fallo
      // (antes salía «Synced 0 items»).
      const firstError = redactSecrets(String(syncRes.errors?.[0] ?? ''))
      const safeErr = 'Sync failed — check the service connection'
      // La tarea guarda el texto seguro: clasifica por subcadenas («401») y un
      // ID de proveedor no puede pasar por error de autenticación.
      globalTasks.completeTask(taskId, false, safeErr)
      toast.error(`${serviceName} sync failed`, firstError || 'The service did not report a reason.')
      activityLog.value.unshift({
        id: Date.now(),
        at: Date.now(),
        service: serviceName,
        serviceIcon: services.value.find(item => item.id === serviceKey)?.icon || 'library_music',
        action: 'Sync failed',
        result: safeErr,
        success: false,
      })
      await fetchData()
      return syncRes
    }

    const changedTracks = syncRes.tracksChangedUnique ?? syncRes.tracks_changed_unique ?? syncRes.importedTracksTotal ?? syncRes.imported_tracks_total ?? 0
    const alreadyPresent = syncRes.tracksAlreadyPresent ?? syncRes.tracks_already_present ?? syncRes.skippedTracksTotal ?? syncRes.skipped_tracks_total ?? 0
    const playlistsTotal = syncRes.playlistsTotal ?? syncRes.playlists_total ?? 0
    const favAlbumsTotal = syncRes.favoriteAlbumsTotal ?? syncRes.favorite_albums_total ?? 0
    const favArtistsTotal = syncRes.favoriteArtistsTotal ?? syncRes.favorite_artists_total ?? 0
    const purchasesTotal = syncRes.purchasesTotal ?? syncRes.purchases_total ?? 0

    // Successfully completed
    globalTasks.completeTask(taskId, true, undefined, {
      imported: changedTracks,
      favorites: syncRes.favoritesSeen ?? syncRes.favorites_seen ?? syncRes.favoriteTracksTotal ?? syncRes.favorite_tracks_total,
      message: syncRes.message,
    })

    await fetchData()
    await eventBus.emit('library-updated')

    const summaryParts: string[] = []
    if (changedTracks > 0) {
      summaryParts.push(`${changedTracks} new/changed tracks`)
    }
    if (alreadyPresent > 0) {
      summaryParts.push(`${alreadyPresent} already in library`)
    }
    if (playlistsTotal > 0) {
      summaryParts.push(`${playlistsTotal} playlists`)
    }
    if (favAlbumsTotal > 0) {
      summaryParts.push(`${favAlbumsTotal} albums`)
    }
    if (favArtistsTotal > 0) {
      summaryParts.push(`${favArtistsTotal} artists`)
    }
    if (purchasesTotal > 0) {
      summaryParts.push(`${purchasesTotal} purchases`)
    }

    const skippedCount = syncRes.errors?.length ?? 0
    if (skippedCount > 0) {
      summaryParts.push(`${skippedCount} item${skippedCount === 1 ? '' : 's'} skipped`)
    }

    if (changedTracks === 0 && alreadyPresent > 0) {
      showToast(
        `Sync complete: all ${alreadyPresent} tracks already in library (0 changed)${skippedCount > 0 ? `, ${skippedCount} skipped` : ''}`,
        'info',
      )
      activityLog.value.unshift({
        id: Date.now(),
        at: Date.now(),
        service: serviceName,
        serviceIcon: services.value.find(item => item.id === serviceKey)?.icon || 'library_music',
        action: 'Synced service',
        result: `${alreadyPresent} tracks already in library`,
        success: true,
      })
    } else {
      const details = summaryParts.length > 0 ? summaryParts.join(', ') : '0 items'
      // Partial results (skipped items) are still a completed sync: they must
      // not surface the connection-failure message reserved for real failures.
      showToast(skippedCount > 0 ? `Synced ${details}` : `Synced ${details}`, skippedCount > 0 ? 'info' : 'success')
      activityLog.value.unshift({
        id: Date.now(),
        at: Date.now(),
        service: serviceName,
        serviceIcon: services.value.find(item => item.id === serviceKey)?.icon || 'library_music',
        action: 'Synced service',
        result: details,
        success: true,
      })
    }
    return syncRes
  } catch (e: any) {
    const errorMsg = e?.message || e?.toString() || String(e) || 'Unknown error'
    const formattedServiceName = formatServiceName(serviceName)
    // Only the backend's structured auth prefix (and unreadable credentials)
    // means the session is unusable. Raw "401" or "expired" substrings can
    // appear in provider item IDs and caused false reauthentication prompts.
    const isAuthError =
      errorMsg.includes('RequiresAuth') || errorMsg.includes('Decryption error')

    // Classify before any UI/telemetry consumer sees it: the raw string is
    // provider-authored and may embed session/cookie material.
    const reportedMsg = isAuthError ? classifyAuthFailure(errorMsg) : errorMsg
    activityLog.value.unshift({
      id: Date.now(),
      at: Date.now(),
      service: formattedServiceName,
      serviceIcon: services.value.find(item => item.id === serviceKey)?.icon || 'library_music',
      action: 'Sync failed',
      result: isAuthError ? reportedMsg : errorMsg.substring(0, 100),
      success: false,
    })
    globalTasks.completeTask(taskId, false, reportedMsg, { requiresAuth: isAuthError })

    if (isAuthError) {
      const s = services.value.find(item => item.id === serviceKey)
      if (s) {
        s.status = 'invalid'
        s.lastAuthError = reportedMsg
      }
      showToast(`${formattedServiceName} needs reauthentication`, 'error')
    } else if (errorMsg.includes('403') || errorMsg.includes('Forbidden')) {
      showToast(`Access denied for ${formattedServiceName} - check your subscription`, 'error')
    } else if (errorMsg.includes('network') || errorMsg.includes('fetch')) {
      showToast(`Network error - check your internet connection`, 'error')
    } else if (errorMsg.includes('timeout')) {
      showToast(`Request timed out - try again later`, 'error')
    } else if (errorMsg.includes('Token refresh') || errorMsg.includes('refresh_token') || errorMsg.includes('Missing refresh token')) {
      showToast(`${formattedServiceName} session expired - please reconnect your account`, 'error')
    } else if (errorMsg.includes('SPOTIFY_CLIENT_ID') || errorMsg.includes('SPOTIFY_CLIENT_SECRET')) {
      showToast(`Missing Spotify API credentials — configure them in the popup`, 'error')
      showSpotifyApiModal.value = true
    } else if (serviceKey.replace(/[\s_-]/g, '') === 'applemusic' && (errorMsg.includes('CloudLibrary') || errorMsg.includes('Insufficient') || /\b400\b/.test(errorMsg))) {
      // S-35: la pista de Apple Music solo para Apple Music.
      toast.error('Apple Music sync failed', `Enable "Sync Library" in your Apple Music or iTunes app to allow syncing.\n${redactSecrets(errorMsg)}`)
    } else {
      toast.error(`${formattedServiceName} sync failed`, redactSecrets(errorMsg) || 'The service did not report a reason.')
    }

    await fetchData()
    return null
  } finally {
    delete syncingServices[serviceKey]
  }
}

// File import state & handlers
const isDragging = ref(false)
const fileInput = ref<HTMLInputElement | null>(null)

function triggerFileInput() {
  fileInput.value?.click()
}

async function processImportedFile(file: File) {
  const allowedExtensions = ['.csv', '.m3u', '.m3u8', '.txt']
  const ext = file.name.substring(file.name.lastIndexOf('.')).toLowerCase()
  if (!allowedExtensions.includes(ext)) {
    showToast(`Unsupported file type: ${ext || 'unknown'}. Allowed: CSV, M3U, M3U8, TXT`, 'error')
    return
  }

  try {
    // FE-6: the file is read in the frontend (File API) and sent as name+content;
    // the backend parses it (.m3u/.m3u8/.csv/.txt), links each entry against the
    // local library, and creates the playlist.
    const content = await file.text()
    const result: ImportPlaylistFromFileResult = await playlistsApi.importPlaylistFromFile({
      fileName: file.name,
      content,
    })

    const unmatchedCount = result.unmatched.length
    if (unmatchedCount > 0) {
      const firstMissing = result.unmatched
        .slice(0, 3)
        .map(u => (u.artist ? `${u.artist} - ${u.title}` : u.title))
        .join(', ')
      showToast(
        `Playlist "${result.playlistName}" created with ${result.matchedCount} of ${result.totalEntries} tracks matched. ${unmatchedCount} not in your library: ${firstMissing}${unmatchedCount > 3 ? '…' : ''}`,
        'info',
      )
    } else {
      showToast(
        `Playlist "${result.playlistName}" created with ${result.matchedCount} tracks matched.`,
        'success',
      )
    }

    activityLog.value.unshift({
      id: Date.now(),
      at: Date.now(),
      service: 'File',
      serviceIcon: 'description',
      action: 'Imported playlist from file',
      result: `${result.matchedCount}/${result.totalEntries} tracks matched (${file.name})`,
      success: true,
    })
  } catch (e: any) {
    const errorMsg = e?.message || e?.toString() || String(e) || 'Unknown error'
    showToast(`Playlist import failed: ${errorMsg.substring(0, 150)}`, 'error')
    activityLog.value.unshift({
      id: Date.now(),
      at: Date.now(),
      service: 'File',
      serviceIcon: 'description',
      action: 'Playlist file import failed',
      result: errorMsg.substring(0, 100),
      success: false,
    })
  }
}

async function handleFileDrop(e: DragEvent) {
  isDragging.value = false
  const files = e.dataTransfer?.files
  if (files && files.length > 0 && files[0]) {
    await processImportedFile(files[0])
  }
}

async function handleFileSelect(e: Event) {
  const target = e.target as HTMLInputElement
  const files = target.files
  if (files && files.length > 0 && files[0]) {
    await processImportedFile(files[0])
    target.value = ''
  }
}

// Library paths & Activity Log types
interface LibraryPathEntry {
  id: string
  path: string
  tracks: string
  status: 'scanned' | 'pending'
  lastScan: string
}

// S-33: las carpetas y su recuento los guarda el backend.
const libraryPaths = ref<LibraryPathEntry[]>([])

function toLibraryPath(root: LibraryRoot): LibraryPathEntry {
  const scanned = root.last_scan ? new Date(root.last_scan) : null
  return {
    id: root.path,
    path: root.path,
    tracks: root.tracks.toLocaleString(),
    status: scanned ? 'scanned' : 'pending',
    lastScan: scanned ? formatRelativeTime(scanned) : 'Never',
  }
}

async function loadLibraryPaths() {
  try {
    await downloadSettings.loadSettings().catch(() => {})
    const configured = downloadSettings.downloadPath.value || downloadSettings.libraryRoot.value
    const configuredPath = typeof configured === 'string' ? configured.trim() : ''
    const roots = await libraryRootsApi.listLibraryRoots(configuredPath || null)
    libraryPaths.value = Array.isArray(roots) ? roots.map(toLibraryPath) : []
  } catch (e) {
    toast.error('Could not load the library folders', redactSecrets(e instanceof Error ? e.message : String(e)))
  }
}

async function rememberLibraryPath(path: string) {
  try {
    await libraryRootsApi.addLibraryRoot(path)
    await loadLibraryPaths()
  } catch (e) {
    toast.error('Could not save the library folder', redactSecrets(e instanceof Error ? e.message : String(e)))
  }
}

// Activity Log
const showActivityLog = ref(true)
const activityLog = sessionActivity
const activityNow = ref(Date.now())
const activityTicker = setInterval(() => { activityNow.value = Date.now() }, 30_000)

// Service Settings Modal
const showSettingsModal = ref(false)
const selectedService = ref<any>(null)
const activeSettingsTab = ref('import')
const loadingServicePreferences = ref(false)
const savingServicePreferences = ref(false)
const preferencesLoadError = ref<string | null>(null)

const servicePreferencesData = reactive<any>({
  service_name: '',
  favorite_tracks: true,
  favorite_albums: true,
  favorite_artists: true,
  playlists: true,
  purchases: false,
  library_history: false,
  include_appearances: false,
})

const settingsTabs = [
  { id: 'import', label: 'Import Preferences' },
  { id: 'general', label: 'Account' },
]

async function openServiceSettings(service: any) {
  selectedService.value = service
  activeSettingsTab.value = 'import'
  showSettingsModal.value = true

  // SyncRun: reconciliar corridas vivas y traer el historial reciente de las
  // cuentas de este servicio (issue #65).
  void reconcileLiveRunsWithBackend(service.accounts || [])
  void refreshRunHistoryForAccounts(service.accounts || [])

  await loadServicePreferences(service.id)
}

async function loadServicePreferences(serviceId: string) {
  loadingServicePreferences.value = true
  preferencesLoadError.value = null
  try {
    const prefs = await accountsApi.getServiceImportPreferences(serviceId)
    servicePreferencesData.service_name = prefs.service_name || serviceId
    servicePreferencesData.favorite_tracks = prefs.favorite_tracks
    servicePreferencesData.favorite_albums = prefs.favorite_albums
    servicePreferencesData.favorite_artists = prefs.favorite_artists
    servicePreferencesData.playlists = prefs.playlists
    servicePreferencesData.purchases = prefs.purchases
    servicePreferencesData.library_history = prefs.library_history
    servicePreferencesData.include_appearances = prefs.include_appearances
  } catch (e) {
    preferencesLoadError.value = redactSecrets(e instanceof Error ? e.message : String(e))
  } finally {
    loadingServicePreferences.value = false
  }
}

async function saveServicePreferences() {
  if (!selectedService.value || preferencesLoadError.value !== null) return
  savingServicePreferences.value = true
  try {
    const updated = await accountsApi.updateServiceImportPreferences({
      service_name: selectedService.value.id,
      favorite_tracks: servicePreferencesData.favorite_tracks,
      favorite_albums: servicePreferencesData.favorite_albums,
      favorite_artists: servicePreferencesData.favorite_artists,
      playlists: servicePreferencesData.playlists,
      purchases: servicePreferencesData.purchases,
      library_history: servicePreferencesData.library_history,
      include_appearances: servicePreferencesData.include_appearances,
    })
    
    // Also notify global event bus
    eventBus.emit('sync-settings-updated', { service: selectedService.value.id, preferences: updated })
    showToast(`${selectedService.value.name} preferences saved`, 'success')
    showSettingsModal.value = false
  } catch (e: any) {
    showToast(`Failed to save preferences: ${e?.message || e}`, 'error')
  } finally {
    savingServicePreferences.value = false
  }
}

// Scan Dialog
const showScanDialog = ref(false)
// F-01/F-02: when the local scan finishes, the library is reloaded so newly
// added tracks appear without restarting the app.
async function handleLocalSyncCompleted(report: { directory?: string; imported: number; errors: string[] }) {
  if (report.directory) await rememberLibraryPath(report.directory)
  if (report.errors.length > 0) {
    toast.error(report.errors[0])
    return
  }
  if (report.imported === 0) toast.info('Local library is up to date', 'No new tracks were found in your folders.')
  else toast.success(`Local library updated: ${report.imported} tracks imported`)
}

const showLocalSyncModal = ref(false)
const newLibraryPath = ref('')
const isScanning = ref(false)
const scanOptions = reactive({
  includeSubfolders: true,
  watchForChanges: false,
  skipSmallFiles: false,
})

// Browse for folder using native dialog
async function browseFolder() {
  try {
    const selected = await open({
      directory: true,
      multiple: false,
      title: 'Select Music Library Folder',
    })
    
    if (selected && typeof selected === 'string') {
      newLibraryPath.value = selected
    }
  } catch (e) {
    showToast('Failed to open folder dialog', 'error')
  }
}

// Start local library scan
async function startScan() {
  if (!newLibraryPath.value.trim()) {
    showToast('Please select a folder to scan', 'error')
    return
  }
  
  isScanning.value = true
  const path = newLibraryPath.value.trim()
  
  // Start task in global task system
  const taskId = globalTasks.startScanTask(path)
  showScanDialog.value = false
  
  try {
    // Call backend scan with progress events. FE-6: watchForChanges starts the
    // auto-rescan watcher; skipSmallFiles skips files < 1 MB in the scanner.
    const result = await libraryApi.scanLocalLibraryWithProgress(path, {
      recursive: scanOptions.includeSubfolders,
      watchForChanges: scanOptions.watchForChanges,
      skipSmallFiles: scanOptions.skipSmallFiles,
    })
    
    if (result.success && result.data) {
      const count = result.data.total_files
      const errorCount = result.data.errors?.length ?? 0
      
      await rememberLibraryPath(path)
      
      // Complete task and show toast
      globalTasks.completeTask(taskId, true)
      
      if (errorCount > 0) {
        showToast(`Scanned ${count} files (${errorCount} errors)`, 'info')
      } else {
        showToast(`Found ${count} audio files`, 'success')
      }
      
      // Add activity log entry
      activityLog.value.unshift({
        id: Date.now(),
        at: Date.now(),
        service: 'Local',
        serviceIcon: 'folder',
        action: 'Scanned folder',
        result: `${count} files found`,
        success: true,
      })
    } else {
      globalTasks.completeTask(taskId, false, result.error || 'Scan failed')
      showToast(`Scan failed: ${result.error || 'Unknown error'}`, 'error')
    }
  } catch (e: any) {
    globalTasks.completeTask(taskId, false, e?.toString() || 'Scan failed')
    showToast(`Scan error: ${e}`, 'error')
  } finally {
    isScanning.value = false
    newLibraryPath.value = ''
  }
}

// Rescan an existing library path
async function rescanPath(pathEntry: LibraryPathEntry) {
  const taskId = globalTasks.startScanTask(pathEntry.path)
  
  try {
    const result = await libraryApi.scanLocalLibraryWithProgress(pathEntry.path, {
      recursive: true,
    })
    
    if (result.success && result.data) {
      await rememberLibraryPath(pathEntry.path)
      globalTasks.completeTask(taskId, true)
      showToast(`Rescanned: ${result.data.total_files} files`, 'success')
      activityLog.value.unshift({
        id: Date.now(),
        at: Date.now(),
        service: 'Local',
        serviceIcon: 'folder',
        action: 'Rescanned folder',
        result: `${result.data.total_files} files found`,
        success: true,
      })
    } else {
      globalTasks.completeTask(taskId, false, result.error)
      showToast(`Rescan failed: ${result.error}`, 'error')
      activityLog.value.unshift({
        id: Date.now(),
        at: Date.now(),
        service: 'Local',
        serviceIcon: 'folder',
        action: 'Rescan failed',
        result: result.error || 'Scan failed',
        success: false,
      })
    }
  } catch (e: any) {
    globalTasks.completeTask(taskId, false, e?.toString())
    showToast(`Rescan error: ${e}`, 'error')
  }
}

// Remove a library path
async function removePath(pathEntry: LibraryPathEntry) {
  const ok = await askConfirm(
    `Remove ${pathEntry.path} from the local library folders? Your files and tracks are kept.`,
    { title: 'Remove folder', confirmLabel: 'Remove' },
  )
  if (!ok) return
  try {
    await libraryRootsApi.removeLibraryRoot(pathEntry.path)
    // FE-6: if the path had an auto-rescan watcher, stop it.
    libraryApi.stopLibraryWatcher(pathEntry.path).catch(() => {})
    await loadLibraryPaths()
    showToast('Library path removed', 'info')
  } catch (e) {
    toast.error('Could not remove the library folder', redactSecrets(e instanceof Error ? e.message : String(e)))
  }
}

// Initialize
type AccountsSection = 'services' | 'import' | 'local' | 'activity'
const activeSection = ref<AccountsSection>('services')
const connectedServiceCount = computed(() => services.value.filter(s => s.status === 'connected').length)
/** La lectura falló sin haber cargado nunca: «0 / 0» sería un dato inventado. */
const accountsNeverLoaded = computed(() => accountsError.value !== null && serviceStatuses.value.length === 0)
const accountTabs = computed(() => [
  {
    id: 'services' as const,
    label: 'Services',
    count: accountsNeverLoaded.value ? null : `${connectedServiceCount.value}/${services.value.length}`,
  },
  { id: 'import' as const, label: 'Import', count: null },
  { id: 'local' as const, label: 'Local Library', count: String(libraryPaths.value.length) },
  { id: 'activity' as const, label: 'Activity', count: String(activityLog.value.length) },
])

const selectedServiceId = ref<string | null>(null)
const selectedServiceCard = computed(() => services.value.find(s => s.id === selectedServiceId.value) ?? null)
const selectedAccountLabel = computed(() => {
  const accounts = selectedServiceCard.value?.accounts ?? []
  const account = accounts.find((a: any) => a.is_active) ?? accounts[0]
  return account ? formatAccountLabel(account) : ''
})

const syncingAllServices = ref(false)
/** S-28: mismo recorrido que «Sync All» de la bandeja: respeta la pausa de cada cuenta. */
async function syncAllServices(): Promise<void> {
  if (syncingAllServices.value) return
  syncingAllServices.value = true
  try {
    const { synced, failures } = await syncProfileApi.syncAllParticipatingAccounts()
    if (synced === 0 && failures.length > 0) {
      toast.error('Sync all failed', redactSecrets(failures.join('; ')))
    } else if (synced === 0) {
      toast.info('No accounts were synced', 'Paused accounts and accounts that need to reconnect are skipped.')
    } else {
      await eventBus.emit('library-updated')
    }
    await fetchData()
  } catch (e) {
    toast.error('Sync all failed', redactSecrets(e instanceof Error ? e.message : String(e)))
  } finally {
    syncingAllServices.value = false
  }
}

// MusicBrainz: último trabajo de enriquecimiento (best-effort: un fallo deja la tarjeta en «Idle»).
const enrichmentJob = ref<EnrichmentJobSummary | null>(null)
const enrichmentRunning = computed(() => enrichmentJob.value?.status === 'running' || enrichmentJob.value?.status === 'queued')
const enrichmentPercent = computed(() => {
  const job = enrichmentJob.value
  return job && job.totalTracks > 0 ? Math.round((job.processedTracks / job.totalTracks) * 100) : 0
})
async function loadEnrichmentStatus(): Promise<void> {
  try {
    enrichmentJob.value = await getLibraryEnrichmentStatus()
  } catch {
    enrichmentJob.value = null
  }
}

onMounted(async () => {
  void loadEnrichmentStatus()
  await fetchData()
  await loadLibraryPaths()

  // D-27: «Reconnect» de Descargas llega con el servicio que hay que arreglar.
  const wanted = router?.currentRoute?.value?.query?.service
  const linked = services.value.find(service => service.id === wanted)
  if (linked) void openServiceSettings(linked)

  // S196: rehydrate the backend Spotify credential cache on every view mount
  // so a packaged app (no .env) can connect right after configuring the UI.
  await ensureSpotifyApiConfigLoaded()

  // Best-effort identity refresh, once per session: accounts still showing the
  // generic service name get their email/username filled from the provider.
  // Fired after the first paint so a slow provider never blocks the view.
  void refreshAccountIdentitiesOnce()

  // Listen for import/sync completion to refresh stats
  await eventBus.on(TauriEvents.IMPORT_COMPLETE, async (payload: any) => {
    if (payload?.service) {
      delete syncingServices[payload.service.toLowerCase()]
      activityLog.value.unshift({
        id: Date.now(),
        at: Date.now(),
        service: payload.service,
        serviceIcon: 'library_music',
        action: 'Import complete',
        result: payload.message || 'Import completed',
        success: true,
      })
    }
    if (payload?.message) {
      showToast(payload.message, 'success')
    }
    await fetchData()
  })

  await eventBus.on(TauriEvents.SYNC_COMPLETE, async (payload: any) => {
    if (payload?.service) {
      delete syncingServices[payload.service.toLowerCase()]
      activityLog.value.unshift({
        id: Date.now(),
        at: Date.now(),
        service: payload.service,
        serviceIcon: 'library_music',
        action: 'Sync complete',
        result: payload.message || 'Sync completed',
        success: true,
      })
    }
    if (payload?.message) {
      showToast(payload.message, 'success')
    }
    await fetchData()
  })

  // Listen for import/sync progress
  await eventBus.on(TauriEvents.IMPORT_PROGRESS, (payload: any) => {
    if (payload?.service) {
      syncingServices[payload.service.toLowerCase()] = true
    }
  })

  await eventBus.on(TauriEvents.SYNC_PROGRESS, (payload: any) => {
    if (payload?.service) {
      syncingServices[payload.service.toLowerCase()] = true
    }
    // Apple Music (issue #68) comparte tarjeta: el orquestador emite las
    // mismas fases con su `account_id`.
    applyOrchestratedProgress(payload)
    applyScopedSyncProgress(payload)
  })

  // Listen for failures
  await eventBus.on(TauriEvents.IMPORT_FAILED, async (payload: any) => {
    if (payload?.service) {
      delete syncingServices[payload.service.toLowerCase()]
      activityLog.value.unshift({
        id: Date.now(),
        at: Date.now(),
        service: payload.service,
        serviceIcon: 'library_music',
        action: 'Import failed',
        result: payload?.error || 'Import failed',
        success: false,
      })
      if (payload?.requires_auth) {
        const s = services.value.find(item => item.id === payload.service.toLowerCase())
        if (s) {
          s.status = 'invalid'
          s.lastAuthError = payload?.error || 'Authentication required'
        }
      }
    }
    await fetchData()
  })

  await eventBus.on(TauriEvents.SYNC_FAILED, async (payload: any) => {
    if (payload?.service) {
      delete syncingServices[payload.service.toLowerCase()]
    }
    await fetchData()
  })

  // Listen for session expiry / auth errors
  await eventBus.on(TauriEvents.AUTH_SESSION_EXPIRED, async (payload: any) => {
    if (payload?.service) {
      delete syncingServices[payload.service.toLowerCase()]
      const s = services.value.find(item => item.id === payload.service.toLowerCase())
      if (s) {
        s.status = 'invalid'
        s.lastAuthError = payload?.error || 'Token expired (401)'
      }
      const sName = formatServiceName(payload.service)
      // S186: surface the real backend reason instead of always claiming the token expired
      const detail = payload?.message || payload?.error || 'Re-authentication required.'
      showToast(`${sName}: ${detail}`, 'error')
    }
    await fetchData()
  })

  // Listen for sync/settings updates from Settings view
  await eventBus.on(TauriEvents.SYNC_SETTINGS_UPDATED, async () => {
    await Promise.all([
      syncSettings.loadSettings(),
      fetchData()
    ])
  })

  // Listen for successful auth / re-auth
  await eventBus.on(TauriEvents.AUTH_STATE_UPDATED, async () => {
    await fetchData()
  })

  // Ciclo de vida (issue #85): refrescar la tarjeta cuando el estado cambia,
  // también desde otros puntos de la app.
  await eventBus.on(TauriEvents.ACCOUNT_STATE_CHANGED, async () => {
    await fetchData()
  })

  // ---- SyncRun: corrida en vivo por cuenta (issue #65, ADR-0006) ----
  await eventBus.on(TauriEvents.SYNC_RUN_STARTED, (payload: any) => {
    if (typeof payload?.account_id !== 'number') return
    liveRuns[payload.account_id] = {
      channel: 'persisted',
      runId: payload.run_id,
      startedAt: Date.now(),
      phase: payload.phase || 'started',
      status: payload.status || 'running',
      seen: payload.seen || 0,
      imported: payload.imported || 0,
      reportedTotal: payload.reported_total ?? null,
      elapsedMs: payload.elapsed_ms || 0,
      lastEventAt: Date.now(),
      terminal: false,
    }
    ensureRunTicker()
  })

  await eventBus.on(TauriEvents.SYNC_RUN_PROGRESS, (payload: any) => {
    if (typeof payload?.account_id !== 'number') return
    const live = liveRuns[payload.account_id]
    if (!live || live.runId !== payload.run_id || live.terminal) return
    live.phase = payload.phase
    live.seen = payload.seen || live.seen
    live.imported = payload.imported || live.imported
    live.reportedTotal = payload.reported_total ?? live.reportedTotal
    live.elapsedMs = payload.elapsed_ms || live.elapsedMs
    live.lastEventAt = Date.now()
  })

  const onSyncRunTerminal = async (payload: any) => {
    if (typeof payload?.account_id !== 'number') return
    const live = liveRuns[payload.account_id]
    if (live && live.runId === payload.run_id) {
      applyRunTerminal(live, payload)
    } else if (live && live.runId === null && !live.terminal) {
      // El terminal llegó antes que la respuesta de start_sync_run: se guarda
      // y se aplica cuando la respuesta asigne el runId.
      earlyRunTerminals.set(payload.account_id, payload)
    }
    await refreshRunHistory(payload.account_id)
    await fetchData()
  }

  await eventBus.on(TauriEvents.SYNC_RUN_FINISHED, onSyncRunTerminal)
  await eventBus.on(TauriEvents.SYNC_RUN_ERROR, onSyncRunTerminal)
})
</script>

<style scoped>
/* X-42: grid columns follow #page-content width, not window width. */
.service-cards {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
}

.accounts-two-col {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
}

@container page-content (max-width: 959px) {
  .service-cards {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }
}

@container page-content (max-width: 619px) {
  .service-cards,
  .accounts-two-col {
    grid-template-columns: minmax(0, 1fr);
  }
}

/* Service card hover effect */
.service-card:hover {
  transform: translateY(-2px);
}

/* Drag and drop styling */
.drag-drop-area {
  min-height: 120px;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
}

/* Library path hover */
.library-path:hover .material-symbols-outlined {
  opacity: 1;
}

/* Fade transition */
.fade-enter-active,
.fade-leave-active {
  transition: opacity 0.2s ease;
}
.fade-enter-from,
.fade-leave-to {
  opacity: 0;
}

/* Expand transition */
.expand-enter-active,
.expand-leave-active {
  transition: all 0.3s ease;
  overflow: hidden;
}
.expand-enter-from,
.expand-leave-to {
  opacity: 0;
  max-height: 0;
}
.expand-enter-to,
.expand-leave-from {
  opacity: 1;
  max-height: 600px;
}
</style>
