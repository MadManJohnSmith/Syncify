<template>
  <div class="accounts-page h-full flex flex-col bg-background-light dark:bg-background-dark overflow-hidden">
    
    <!-- Page Header -->
    <div class="px-8 pt-8 pb-6 flex items-center justify-between shrink-0">
      <div class="flex items-center gap-4">
        <div class="h-12 w-12 rounded-full bg-gradient-to-br from-violet-500 to-purple-400 text-white flex items-center justify-center">
          <span class="material-symbols-outlined text-[28px]">account_circle</span>
        </div>
        <div>
          <h1 class="text-3xl font-bold tracking-tight text-gray-900 dark:text-white mb-1">Import & Connections</h1>
          <p class="text-text-secondary">Manage your linked services and local library paths</p>
        </div>
      </div>
      
      <div class="flex items-center gap-3">
        <button
          @click="showSpotifyApiModal = true"
          class="flex items-center gap-2 px-3.5 py-2 bg-gray-100 hover:bg-gray-200 dark:bg-surface-highlight dark:hover:bg-white/10 text-gray-700 dark:text-gray-200 rounded-lg text-sm font-medium transition-colors border border-gray-200 dark:border-border-dark"
          title="Configure Spotify API credentials"
        >
          <span class="material-symbols-outlined text-[18px]">key</span>
          Spotify Credentials
        </button>
        <button
          @click="showServiceModal = true"
          class="flex items-center gap-2 px-5 py-2.5 bg-primary hover:bg-primary-hover text-on-accent rounded-lg text-sm font-semibold transition-colors shadow-lg shadow-primary/20"
        >
          <span class="material-symbols-outlined text-[20px]">add</span>
          Add Connection
        </button>
      </div>
    </div>

    <!-- Scrollable Content -->
    <div class="flex-1 overflow-y-auto custom-scrollbar px-8 pb-8">

      <!-- Connected Services Section (C-01: visible directly on enter) -->
      <section class="mb-10">
        <!-- Cero cuentas es un estado vacío, no un wizard (ADR-0007, decisión 15).
             Las seis tarjetas se renderizan debajo desde el catálogo de servicios
             del backend; cada una ofrece su botón Connect. El titular de la
             sección solo tiene sentido cuando hay algo conectado. -->
        <h2 v-if="rawAccounts.length > 0" class="text-xl font-semibold text-gray-900 dark:text-white mb-4">Connected Services</h2>
        <div
          v-if="!isLoading && rawAccounts.length === 0"
          data-testid="accounts-empty-state"
          class="mb-4 rounded-xl border border-dashed border-primary/30 bg-primary/5 px-4 py-3"
        >
          <p class="text-sm font-medium text-gray-900 dark:text-white">No services connected yet</p>
          <p class="text-xs text-text-secondary mt-1">
            Choose one of the six services below to sign in. The login opens inside Syncify; no separate setup is needed.
          </p>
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
            loginResolution.outcome === 'reconnected' ? 'border-primary/30 bg-primary/5' : 'border-emerald-500/30 bg-emerald-500/5',
          ]"
        >
          <span class="material-symbols-outlined text-[20px] text-primary">
            {{ loginResolution.outcome === 'reconnected' ? 'sync_saved_locally' : 'person_add' }}
          </span>
          <div class="flex-1 min-w-0">
            <p class="text-sm font-medium text-gray-900 dark:text-white">
              {{ loginResolution.outcome === 'reconnected' ? 'Existing account reconnected' : 'New account added' }}
            </p>
            <p class="text-xs text-text-secondary mt-1" data-testid="login-resolution-message">{{ loginResolution.message }}</p>
          </div>
          <div class="flex items-center gap-2 shrink-0">
            <button
              type="button"
              data-testid="login-resolution-open"
              class="px-3 py-1.5 rounded-lg text-xs font-medium bg-primary text-on-accent hover:bg-primary-hover transition-colors"
              @click="openLoginResolutionAccount"
            >
              Open account
            </button>
            <button
              type="button"
              data-testid="login-resolution-dismiss"
              aria-label="Dismiss"
              class="p-1 text-gray-400 hover:text-gray-600 dark:hover:text-gray-300"
              @click="loginResolution = null"
            >
              <span class="material-symbols-outlined text-[18px]">close</span>
            </button>
          </div>
        </div>

        <div class="service-cards grid grid-cols-1 md:grid-cols-2 lg:grid-cols-3 gap-4">
          
          <!-- Service Card Component -->
          <div 
            v-for="service in services" 
            :key="service.id"
            :class="[
              'service-card group relative rounded-xl border bg-white dark:bg-surface-dark p-6 transition-all hover:shadow-lg',
              service.status === 'connected' ? 'border-gray-200 dark:border-border-dark hover:border-primary/50' :
              service.status === 'expiring' ? 'border-amber-500/50' :
              'border-gray-200 dark:border-border-dark opacity-70 hover:opacity-100'
            ]"
          >
            <!-- Spotify API Key button (C-02) -->
            <button
              v-if="service.id === 'spotify'"
              @click="showSpotifyApiModal = true"
              class="absolute top-4 right-12 p-1.5 text-gray-400 hover:text-primary dark:hover:text-primary transition-colors opacity-0 group-hover:opacity-100"
              title="Spotify API credentials"
            >
              <span class="material-symbols-outlined text-[18px]">key</span>
            </button>

            <!-- Settings gear icon -->
            <button v-if="service.status !== 'disconnected'" @click="openServiceSettings(service)" title="Service settings" aria-label="Service settings" class="absolute top-4 right-4 p-1.5 text-gray-400 hover:text-gray-600 dark:hover:text-gray-300 transition-colors opacity-0 group-hover:opacity-100">
              <span class="material-symbols-outlined text-[18px]">settings</span>
            </button>

            <!-- Service Header -->
            <div class="flex items-center gap-4 mb-5">
              <div :class="['h-14 w-14 flex items-center justify-center rounded-2xl text-2xl shrink-0', service.bgClass]">
                <span class="material-symbols-outlined text-[28px]" aria-hidden="true">{{ service.icon }}</span>
              </div>
              <div>
                <h3 class="font-semibold text-gray-900 dark:text-white text-lg">{{ service.name }}</h3>
                <div class="flex items-center gap-1.5 mt-1">
                  <span :class="[
                    'px-2 py-0.5 rounded-full text-xs font-medium flex items-center gap-1',
                    service.status === 'connected' ? 'bg-success/10 text-success' :
                    service.status === 'expiring' ? 'bg-amber-500/10 text-amber-500' :
                    service.status === 'invalid' ? 'bg-error/10 text-error' :
                    'bg-gray-200 dark:bg-gray-700 text-gray-500 dark:text-gray-400'
                  ]">
                    <span v-if="service.status === 'connected'" class="material-symbols-outlined text-[14px]">check_circle</span>
                    <span v-else-if="service.status === 'expiring'" class="material-symbols-outlined text-[14px]">warning</span>
                    <span v-else-if="service.status === 'invalid'" class="material-symbols-outlined text-[14px]">error</span>
                    {{ service.status === 'connected' ? 'Connected' : service.status === 'expiring' ? 'Session Expiring' : service.status === 'invalid' ? 'Reconnect Required' : 'Not Connected' }}
                  </span>
                </div>
              </div>
            </div>
            
            <!-- Stats (if connected) -->
            <div v-if="service.status === 'connected'" class="mb-5">
              <!-- Active-account totals: full real number for that account. Tracks repeated in
                   other accounts/services are not subtracted. Details: useAccountsStatus.ts → services. -->
              <div class="grid grid-cols-3 gap-3 mb-3">
                <div class="text-center p-2 bg-gray-50 dark:bg-surface-highlight/50 rounded-lg">
                  <div class="flex items-center justify-center gap-1 mb-1">
                    <span class="material-symbols-outlined text-[16px] text-gray-400">music_note</span>
                  </div>
                  <p class="text-sm font-semibold text-gray-900 dark:text-white">{{ service.importedTracks }}</p>
                  <p class="text-[10px] text-text-secondary uppercase">Total Imported</p>
                  <!-- "Reported favorites" is the provider-declared total (snapshot), not what was imported. -->
                  <p class="text-[10px] text-text-secondary">Reported favorites: {{ service.reportedTracks }}</p>
                </div>
                <div class="text-center p-2 bg-gray-50 dark:bg-surface-highlight/50 rounded-lg">
                  <div class="flex items-center justify-center gap-1 mb-1">
                    <span class="material-symbols-outlined text-[16px] text-gray-400">queue_music</span>
                  </div>
                  <p class="text-sm font-semibold text-gray-900 dark:text-white">{{ service.playlists }}</p>
                  <p class="text-[10px] text-text-secondary uppercase">Playlists</p>
                </div>
                <div class="text-center p-2 bg-gray-50 dark:bg-surface-highlight/50 rounded-lg">
                  <div class="flex items-center justify-center gap-1 mb-1">
                    <span class="material-symbols-outlined text-[16px] text-gray-400">favorite</span>
                  </div>
                  <p class="text-sm font-semibold text-gray-900 dark:text-white">{{ service.favoriteTracks }}</p>
                  <p class="text-[10px] text-text-secondary uppercase">Favorites</p>
                </div>
              </div>
              <p class="text-xs text-text-secondary text-center">Last synced: {{ service.lastSync }}</p>
              <!-- Apple Music: iCloud Music Library actionable hint (C-10) -->
              <div v-if="service.id === 'apple_music' && service.importedTracks === '0' && service.lastSync !== 'Never'" class="mt-3 p-2.5 bg-amber-500/10 border border-amber-500/20 rounded-lg text-left">
                <div class="flex items-start gap-1.5 text-[11px] text-amber-600 dark:text-amber-400 leading-tight">
                  <span class="material-symbols-outlined text-[15px] shrink-0 mt-0.5">info</span>
                  <div>
                    <span>Apple Music sync requires enabling "Sync Library" in your Music or iTunes app.</span>
                    <a
                      href="https://support.apple.com/HT204926"
                      target="_blank"
                      rel="noopener noreferrer"
                      class="inline-flex items-center gap-0.5 text-primary hover:underline font-medium ml-1"
                    >
                      Official Apple guide <span class="material-symbols-outlined text-[11px]">open_in_new</span>
                    </a>
                  </div>
                </div>
              </div>
            </div>

            <!-- Session expiring message -->
            <div v-else-if="service.status === 'expiring'" class="mb-5">
              <div class="p-3 bg-amber-500/5 border border-amber-500/20 rounded-lg">
                <p class="text-xs text-amber-500">Your session will expire soon. Please re-authenticate to continue syncing.</p>
              </div>
            </div>

            <!-- Session invalid message -->
            <div v-else-if="service.status === 'invalid'" class="mb-5">
              <div class="p-3 bg-error/5 border border-error/20 rounded-lg" role="alert">
                <div class="flex items-start gap-2">
                  <span class="material-symbols-outlined text-[16px] text-error shrink-0 mt-0.5">error</span>
                  <div class="min-w-0">
                    <p class="text-xs text-error font-medium">{{ service.name }} needs reauthentication</p>
                    <!-- LAST_AUTH_ERROR is intentionally NOT rendered in full: the backend
                         stores raw provider strings that may embed credentials or cookies.
                         Only a safe classification plus the reconnect CTA is shown here. -->
                    <p class="text-[11px] text-error/80 mt-1">The linked account can no longer access {{ service.name }}. Reconnect to keep syncing.</p>
                    <div class="mt-2">
                      <button
                        type="button"
                        @click="reconnectService(service.id)"
                        :disabled="authLoading !== null"
                        class="px-2.5 py-1 rounded-md bg-error/10 text-error text-xs font-medium hover:bg-error/20 transition-colors"
                      >
                        Reconnect {{ service.name }}
                      </button>
                    </div>
                  </div>
                </div>
              </div>
            </div>

            <!-- Linked accounts. The primary row is visible at a glance (no
                 disclosure needed) and clearly marked; secondary accounts stay
                 behind the "manage" disclosure to keep the card compact. -->
            <div v-if="service.accounts.length" class="mb-4">
              <div
                v-for="account in orderedAccounts(service.accounts).filter(a => accountState(a) !== 'archived')"
                :key="account.id"
                :class="[
                  'rounded-lg border p-2.5 text-sm transition-colors',
                  account.is_active
                    ? 'border-primary/40 bg-primary/5'
                    : 'border-transparent bg-gray-50 dark:bg-surface-highlight/40',
                  account.credentials_invalid ? 'ring-1 ring-error/40' : ''
                ]"
                :data-testid="`account-row-${account.id}`"
                :data-active="account.is_active ? 'true' : 'false'"
                :data-state="accountState(account)"
                :data-invalid="account.credentials_invalid ? 'true' : 'false'"
                :data-no-streaming="account.streaming_entitled === false ? 'true' : 'false'"
              >
                <div class="flex items-start justify-between gap-2">
                  <div class="min-w-0">
                    <div class="font-medium truncate text-gray-900 dark:text-white"><AccountEmail :text="formatAccountLabel(account)" :account="account" /> <span v-if="accountLabelCollision(service.accounts, account)" class="text-xs text-text-secondary">(account {{ account.id }})</span></div>
                    <div v-if="accountCount(service, account.id)" class="text-xs text-text-secondary" :data-testid="`account-count-${account.id}`">
                      Reported favorites: {{ accountCount(service, account.id)?.reported }} · Imported favorites: {{ accountCount(service, account.id)?.imported }}
                      · {{ accountCount(service, account.id)?.completeness }}<span v-if="accountCount(service, account.id)?.stale"> · stale</span>
                      · {{ accountCount(service, account.id)?.scannedAt || 'no time' }}
                    </div>
                    <!-- Secondary email, only rendered when it differs from the label's email -->
                    <div v-if="accountRowEmail(account)" class="text-xs text-text-secondary truncate">
                      <AccountEmail :text="accountRowEmail(account) ?? ''" :account="account" />
                    </div>
                    <!-- Masked stored-credential state. Only booleans + a kind
                         name from the backend: no password, cookie or token is
                         ever rendered, so the row states honestly what is on
                         file (and never implies a password is recoverable). -->
                    <div
                      v-if="storedCredentialState(account).has_credential"
                      class="mt-0.5 flex items-center gap-1 text-[11px] text-text-secondary"
                      :data-testid="`account-credential-state-${account.id}`"
                    >
                      <span class="material-symbols-outlined text-[12px]" aria-hidden="true">{{ credentialStateIcon(account) }}</span>
                      <span class="truncate">{{ describeCredentialState(account) }}</span>
                    </div>
                    <!-- Qobuz servers give an account without streaming only a
                         30-second preview, so the row says it plainly. -->
                    <div
                      v-if="account.streaming_entitled === false"
                      class="mt-0.5 flex items-center gap-1 text-[11px] text-amber-500"
                      :data-testid="`account-no-streaming-${account.id}`"
                    >
                      <span class="material-symbols-outlined text-[12px]" aria-hidden="true">warning</span>
                      <span class="truncate">No streaming on this plan — downloads may be 30-second previews</span>
                    </div>
                    <!-- Vigencia de suscripción (90c, #445). Solo se pinta
                         cuando el backend devolvió la fila de esa cuenta; sin
                         fecha, lo dice en vez de inventar una. -->
                    <template v-if="subscriptionDisplay(account.id)">
                      <div
                        class="mt-0.5 flex items-center gap-1 text-[11px]"
                        :class="subscriptionDisplay(account.id)?.expired
                          ? 'text-error'
                          : subscriptionDisplay(account.id)?.status === 'active'
                            ? 'text-success'
                            : 'text-text-secondary'"
                        :data-testid="`account-subscription-${account.id}`"
                        :data-status="subscriptionDisplay(account.id)?.status"
                        :data-valid-until="subscriptionFor(account.id)?.valid_until ?? ''"
                        :data-checked-at="subscriptionFor(account.id)?.checked_at ?? ''"
                        :data-plan="subscriptionFor(account.id)?.plan ?? ''"
                        :data-routes-downloads="subscriptionFor(account.id)?.routes_downloads ? 'true' : 'false'"
                      >
                        <span class="material-symbols-outlined text-[12px]" aria-hidden="true">
                          {{ subscriptionDisplay(account.id)?.expired ? 'error' : subscriptionDisplay(account.id)?.status === 'active' ? 'verified' : 'help' }}
                        </span>
                        <span class="truncate">
                          {{ subscriptionDisplay(account.id)?.label }}<template v-if="subscriptionDisplay(account.id)?.detail"> · {{ subscriptionDisplay(account.id)?.detail }}</template>
                        </span>
                      </div>
                      <div
                        v-if="subscriptionDisplay(account.id)?.warning"
                        class="mt-1 flex items-start gap-1 text-[11px] text-error"
                        role="alert"
                        :data-testid="`account-subscription-warning-${account.id}`"
                      >
                        <span class="material-symbols-outlined text-[12px] shrink-0" aria-hidden="true">warning</span>
                        <span class="flex-1">{{ subscriptionDisplay(account.id)?.warning }}</span>
                        <button
                          type="button"
                          class="shrink-0 rounded bg-error/10 px-1.5 py-0.5 font-medium text-error hover:bg-error/20"
                          :data-testid="`account-subscription-reauth-${account.id}`"
                          @click="reconnectAccount(account)"
                        >Reconnect</button>
                      </div>
                    </template>
                    <!-- Pausa/backoff de ESTA cuenta (87b, #449). El aviso
                         distingue credencial rechazada (acción de reautenticar)
                         de proveedor/red no disponibles (solo espera backoff):
                         reautenticar no arregla una caída del proveedor. -->
                    <div
                      v-if="accountPauseNotice(account.id)"
                      class="mt-1 flex items-start gap-1 rounded px-1.5 py-1 text-[11px]"
                      :class="accountPauseNotice(account.id)?.tone === 'error'
                        ? 'bg-error/10 text-error'
                        : 'bg-amber-500/10 text-amber-600 dark:text-amber-400'"
                      role="alert"
                      :data-testid="`account-pause-${account.id}`"
                      :data-pause-reason="accountPauseFor(account.id)?.reason ?? ''"
                      :data-paused="accountPauseFor(account.id)?.paused ? 'true' : 'false'"
                      :data-failure="accountPauseFor(account.id)?.failure ?? ''"
                      :data-retry-at="accountPauseFor(account.id)?.retry_at ?? ''"
                    >
                      <span class="material-symbols-outlined text-[13px] shrink-0 mt-0.5" aria-hidden="true">{{ accountPauseNotice(account.id)?.icon }}</span>
                      <div class="min-w-0 flex-1">
                        <p class="font-medium">{{ accountPauseNotice(account.id)?.title }}</p>
                        <p class="opacity-90">
                          {{ accountPauseNotice(account.id)?.detail }}<template v-if="accountPauseNotice(account.id)?.retryAt"> Retry {{ accountPauseNotice(account.id)?.retryAt }}.</template>
                        </p>
                      </div>
                      <button
                        v-if="accountPauseFor(account.id)?.reason === 'invalid_credentials' || accountPauseFor(account.id)?.paused"
                        type="button"
                        :data-testid="`account-pause-reauth-${account.id}`"
                        :disabled="authLoading !== null"
                        class="shrink-0 rounded bg-error/15 px-1.5 py-0.5 font-medium text-error hover:bg-error/25 disabled:opacity-50"
                        @click="reauthenticateAccount(account)"
                      >Reconnect</button>
                    </div>
                  </div>
                  <div class="flex items-center gap-1.5 shrink-0">
                    <span
                      v-if="accountState(account) === 'archived'"
                      class="px-1.5 py-0.5 rounded-full bg-gray-400/10 text-gray-400 text-[10px] font-semibold uppercase tracking-wide"
                      data-testid="account-state-badge"
                    >Archived</span>
                    <span
                      v-else-if="accountState(account) === 'disabled'"
                      class="px-1.5 py-0.5 rounded-full bg-warning/10 text-warning text-[10px] font-semibold uppercase tracking-wide"
                      data-testid="account-state-badge"
                    >Disabled</span>
                    <span
                      v-else-if="account.is_active"
                      class="px-1.5 py-0.5 rounded-full bg-success/10 text-success text-[10px] font-semibold uppercase tracking-wide"
                    >Active</span>
                    <span
                      v-if="account.credentials_invalid"
                      class="px-1.5 py-0.5 rounded-full bg-error/10 text-error text-[10px] font-semibold uppercase tracking-wide"
                    >Reauth</span>
                  </div>
                </div>
                <div v-if="!account.is_active" class="flex flex-wrap items-center gap-3 mt-2" :class="{ 'opacity-50 pointer-events-none': isAccountBusy(account.id) }" :aria-busy="isAccountBusy(account.id)">
<span v-if="isAccountBusy(account.id)" class="text-xs text-text-secondary animate-pulse" role="status" :data-testid="`account-busy-${account.id}`">Working…</span>
                  <button
                    v-if="accountState(account) !== 'enabled'"
                    type="button"
                    @click="setAccountLifecycle(account.id, 'enabled')"
                    class="text-xs text-primary hover:underline font-medium"
                    data-testid="account-enable"
                  >Enable</button>
                  <button
                    v-else
                    type="button"
                    @click="activateAccount(account.id)"
                    class="text-xs text-primary hover:underline font-medium"
                  >Use this account</button>
                  <button
                    type="button"
                    @click="reconnectAccount(account)"
                    class="text-xs text-text-secondary hover:text-primary"
                  >Reconnect</button>
                  <button
                    type="button"
                    @click="disconnectService(service.id, account.id)"
                    class="text-xs text-text-secondary hover:text-error"
                  >Disconnect</button>
                  <button
                    type="button"
                    @click="openDeleteDialog(account)"
                    class="text-xs text-text-secondary hover:text-error"
                  >Remove</button>
                </div>
                <div v-else class="flex flex-wrap items-center gap-3 mt-1.5" :class="{ 'opacity-50 pointer-events-none': isAccountBusy(account.id) }" :aria-busy="isAccountBusy(account.id)">
<span v-if="isAccountBusy(account.id)" class="text-xs text-text-secondary animate-pulse" role="status" :data-testid="`account-busy-${account.id}`">Working…</span>
                  <button
                    type="button"
                    @click="reconnectAccount(account)"
                    class="text-xs text-text-secondary hover:text-primary"
                  >Reconnect</button>
                  <button
                    type="button"
                    @click="setAccountLifecycle(account.id, 'disabled')"
                    class="text-xs text-text-secondary hover:text-warning"
                    data-testid="account-disable"
                  >Disable</button>
                  <button
                    type="button"
                    @click="setAccountLifecycle(account.id, 'archived')"
                    class="text-xs text-text-secondary hover:text-text-secondary"
                    data-testid="account-archive"
                  >Archive</button>
                </div>
              </div>

              <!-- Multiple accounts: manage them without leaving the card. -->
              <details v-if="service.accounts.length > 1" class="mt-2 text-sm">
                <summary class="cursor-pointer text-text-secondary">Manage accounts ({{ service.accounts.length }})</summary>
                <div class="mt-2 max-h-52 overflow-y-auto custom-scrollbar pr-1 space-y-2">
                  <div
                    v-for="account in orderedAccounts(service.accounts)"
                    :key="`mgr-${account.id}`"
                    class="rounded-lg border p-2 text-xs"
                    :class="account.is_active
                      ? 'border-primary/40 bg-primary/5'
                      : 'border-gray-200 dark:border-border-dark'"
                    :data-testid="`manage-account-row-${account.id}`"
                    :data-active="account.is_active ? 'true' : 'false'"
                  >
                    <div class="font-medium truncate"><AccountEmail :text="formatAccountLabel(account)" :account="account" /></div>
                    <div v-if="accountRowEmail(account)" class="text-text-secondary truncate"><AccountEmail :text="accountRowEmail(account) ?? ''" :account="account" /></div>
                    <div v-if="storedCredentialState(account).has_credential" class="flex items-center gap-1 text-text-secondary truncate">
                      <span class="material-symbols-outlined text-[12px]" aria-hidden="true">{{ credentialStateIcon(account) }}</span>
                      <span class="truncate">{{ describeCredentialState(account) }}</span>
                    </div>
                    <!-- Qobuz hands a 30-second preview to an account whose plan
                         has no streaming. Saying so here is what lets a short
                         download be recognised instead of guessed at. -->
                    <div v-if="account.streaming_entitled === false" class="flex items-center gap-1 text-amber-500 truncate" data-testid="account-no-streaming">
                      <span class="material-symbols-outlined text-[12px]" aria-hidden="true">warning</span>
                      <span class="truncate">No streaming on this plan — downloads may be 30-second previews</span>
                    </div>
                    <!-- Misma vigencia que la fila principal, para que una
                         cuenta secundaria caducada también avise y se pueda
                         reautenticar desde aquí. -->
                    <template v-if="subscriptionDisplay(account.id)">
                      <div
                        class="flex items-center gap-1 truncate"
                        :class="subscriptionDisplay(account.id)?.expired
                          ? 'text-error'
                          : subscriptionDisplay(account.id)?.status === 'active'
                            ? 'text-success'
                            : 'text-text-secondary'"
                        :data-testid="`manage-account-subscription-${account.id}`"
                        :data-status="subscriptionDisplay(account.id)?.status"
                        :data-valid-until="subscriptionFor(account.id)?.valid_until ?? ''"
                        :data-plan="subscriptionFor(account.id)?.plan ?? ''"
                        :data-routes-downloads="subscriptionFor(account.id)?.routes_downloads ? 'true' : 'false'"
                      >
                        <span class="material-symbols-outlined text-[12px]" aria-hidden="true">
                          {{ subscriptionDisplay(account.id)?.expired ? 'error' : subscriptionDisplay(account.id)?.status === 'active' ? 'verified' : 'help' }}
                        </span>
                        <span class="truncate">
                          {{ subscriptionDisplay(account.id)?.label }}<template v-if="subscriptionDisplay(account.id)?.detail"> · {{ subscriptionDisplay(account.id)?.detail }}</template>
                        </span>
                      </div>
                      <div
                        v-if="subscriptionDisplay(account.id)?.warning"
                        class="flex items-start gap-1 text-error"
                        role="alert"
                        :data-testid="`manage-account-subscription-warning-${account.id}`"
                      >
                        <span class="material-symbols-outlined text-[12px] shrink-0" aria-hidden="true">warning</span>
                        <span class="flex-1">{{ subscriptionDisplay(account.id)?.warning }}</span>
                        <button
                          type="button"
                          class="shrink-0 rounded bg-error/10 px-1.5 py-0.5 font-medium text-error hover:bg-error/20"
                          :data-testid="`manage-account-subscription-reauth-${account.id}`"
                          @click="reconnectAccount(account)"
                        >Reconnect</button>
                      </div>
                    </template>
                    <div class="flex flex-wrap gap-3 mt-1" :class="{ 'opacity-50 pointer-events-none': isAccountBusy(account.id) }" :aria-busy="isAccountBusy(account.id)">
<span v-if="isAccountBusy(account.id)" class="text-xs text-text-secondary animate-pulse" role="status" :data-testid="`account-busy-${account.id}`">Working…</span>
                      <span v-if="accountState(account) === 'archived'" class="text-gray-400 font-medium">Archived</span>
                      <span v-else-if="accountState(account) === 'disabled'" class="text-warning font-medium">Disabled</span>
                      <span v-else-if="account.is_active" class="text-success font-medium">Active</span>
                      <span v-else-if="account.credentials_invalid" class="text-error">Reauth needed</span>
                      <button v-if="accountState(account) !== 'enabled'" type="button" class="text-primary hover:underline" @click="setAccountLifecycle(account.id, 'enabled')">Enable</button>
                      <button v-else-if="!account.is_active" type="button" class="text-primary hover:underline" @click="activateAccount(account.id)">Use this</button>
                      <button v-else type="button" class="text-text-secondary hover:text-warning" @click="setAccountLifecycle(account.id, 'disabled')">Disable</button>
                      <button v-if="accountState(account) === 'enabled'" type="button" class="text-text-secondary hover:text-text-secondary" @click="setAccountLifecycle(account.id, 'archived')">Archive</button>
                      <button type="button" class="text-text-secondary hover:text-error" @click="disconnectService(service.id, account.id)">Disconnect</button>
                      <button type="button" class="text-text-secondary hover:text-error" @click="openDeleteDialog(account)">Remove</button>
                    </div>
                  </div>
                </div>
              </details>
            </div>

            <!-- No account linked yet: the only action is connecting. -->
            <p v-else class="mb-4 text-xs text-text-secondary">No account connected yet.</p>

            <!-- Actions -->
            <div class="flex items-center gap-2">
              <template v-if="service.status === 'connected'">
                <button
                  @click="importFromService(service.id)"
                  :disabled="syncingServices[service.id]"
                  title="Sync full catalog"
                  :class="[
                    'flex-1 px-4 py-2.5 rounded-lg text-sm font-medium transition-colors flex items-center justify-center gap-2',
                    syncingServices[service.id]
                      ? 'bg-primary/50 text-on-accent/70 cursor-wait'
                      : 'bg-primary text-on-accent hover:bg-primary-hover shadow-sm'
                  ]"
                >
                  <span v-if="syncingServices[service.id]" class="material-symbols-outlined text-[18px] animate-spin">sync</span>
                  <span v-else class="material-symbols-outlined text-[18px]">sync_disabled</span>
                  {{ syncingServices[service.id] ? 'Syncing...' : 'Sync' }}
                </button>
                <button
                  v-if="service.id === 'qobuz'"
                  @click="importQobuzPurchases"
                  :disabled="syncingServices[service.id]"
                  class="px-3 py-2.5 bg-amber-500/10 hover:bg-amber-500/20 text-amber-600 dark:text-amber-400 rounded-lg text-sm font-medium transition-colors disabled:opacity-50"
                  title="TASK-108: import Qobuz account purchases into the library"
                >
                  Purchases
                </button>
                <button
                  @click="disconnectService(service.id)"
                  :disabled="authLoading !== null"
                  class="px-3 py-2.5 bg-gray-100 dark:bg-surface-highlight hover:bg-gray-200 dark:hover:bg-gray-700 text-gray-700 dark:text-gray-300 rounded-lg text-sm font-medium transition-colors"
                  title="Disconnect account"
                >
                  {{ authLoading === service.id ? 'Disconnecting...' : 'Disconnect' }}
                </button>
                <!-- Multi-account: link another account for the same service. -->
                <button
                  @click="connectServiceFromCard(service.id)"
                  :disabled="authLoading !== null"
                  class="px-3 py-2.5 bg-gray-100 dark:bg-surface-highlight hover:bg-gray-200 dark:hover:bg-gray-700 text-gray-700 dark:text-gray-300 rounded-lg text-sm font-medium transition-colors flex items-center gap-1.5"
                  title="Link another account for this service"
                >
                  <span class="material-symbols-outlined text-[18px]">add</span>
                  Add account
                </button>
              </template>
              <template v-else-if="service.status === 'expiring' || service.status === 'invalid'">
                <button 
                  @click="reconnectService(service.id)"
                  :disabled="authLoading !== null"
                  :class="[
                    'flex-1 px-4 py-2.5 text-white rounded-lg text-sm font-medium transition-colors flex items-center justify-center gap-2',
                    service.status === 'invalid' ? 'bg-error hover:bg-error-hover' : 'bg-amber-500 hover:bg-amber-600'
                  ]"
                >
                  <span v-if="authLoading === service.id" class="material-symbols-outlined text-[18px] animate-spin">sync</span>
                  <span v-else class="material-symbols-outlined text-[18px]">refresh</span>
                  {{ authLoading === service.id ? 'Connecting...' : 'Reconnect' }}
                </button>
              </template>
              <template v-else>
                <button 
                  @click="connectServiceFromCard(service.id)"
                  :disabled="authLoading !== null"
                  :data-testid="`connect-service-${service.id}`"
                  class="flex-1 px-4 py-2.5 bg-primary hover:bg-primary-hover text-on-accent rounded-lg text-sm font-medium transition-colors flex items-center justify-center gap-2"
                >
                  <span v-if="authLoading === service.id" class="material-symbols-outlined text-[18px] animate-spin">sync</span>
                  <span v-else class="material-symbols-outlined text-[18px]">link</span>
                  {{ authLoading === service.id ? 'Connecting...' : 'Connect' }}
                </button>
              </template>
              <!-- #486: salida explícita mientras la ventana de login está abierta. -->
              <button
                v-if="authLoading === service.id && activeLoginProfileKey"
                type="button"
                @click="cancelActiveLogin"
                :data-testid="`cancel-login-${service.id}`"
                class="px-4 py-2.5 rounded-lg text-sm font-medium text-gray-600 dark:text-gray-300 hover:bg-gray-100 dark:hover:bg-surface-highlight transition-colors"
              >
                Cancel
              </button>
            </div>
            <!-- #765: Tidal termina solo en su ventana; el navegador es el respaldo. -->
            <p
              v-if="authLoading === service.id && service.id === 'tidal' && !tidalFallbackOffered"
              :data-testid="`login-browser-hint-${service.id}`"
              class="mt-2 text-xs text-gray-500 dark:text-gray-400"
            >
              Finish signing in on the TIDAL page that just opened. Syncify completes the connection by itself.
            </p>
            <!-- #546/#765: pasados 60 s sin avanzar, el login PKCE se termina en cualquier navegador -->
            <div
              v-if="service.id === 'tidal' && authLoading === 'tidal' && tidalFallbackOffered && tidalLoginLink && tidalLoginLinkOwner === activeLoginProfileKey"
              class="mt-3 space-y-2 text-xs text-text-secondary"
              data-testid="tidal-login-browser"
            >
              <p>
                The TIDAL window is taking too long. You can keep using it, or finish in your browser:
                open the sign-in there. After signing in you land on a page that says
                “Page not found”: that is expected. Copy its address (it starts with
                <code>https://tidal.com/android/login/auth</code>) and paste it below.
                Adding a second Tidal account? Open the link in a private window, or the browser may
                sign you in as the account it already has.
              </p>
              <button
                type="button"
                @click="openTidalLoginInBrowser"
                class="px-3 py-1.5 rounded bg-primary text-on-accent"
                data-testid="tidal-login-open-browser"
              >
                Open in my browser
              </button>
              <div class="flex gap-2">
                <input
                  :value="tidalLoginLink"
                  readonly
                  aria-label="Tidal sign-in link"
                  class="flex-1 min-w-0 px-2 py-1.5 rounded bg-gray-100 dark:bg-surface-highlight text-ink"
                  data-testid="tidal-login-link"
                >
                <button type="button" @click="copyTidalLoginLink" class="px-3 py-1.5 rounded border border-gray-300 dark:border-border-dark">
                  Copy
                </button>
              </div>
              <div class="flex gap-2">
                <input
                  v-model="tidalRedirectInput"
                  aria-label="Address after signing in"
                  placeholder="https://tidal.com/android/login/auth?code=…"
                  class="flex-1 min-w-0 px-2 py-1.5 rounded bg-gray-100 dark:bg-surface-highlight text-ink"
                  data-testid="tidal-login-redirect"
                >
                <button
                  type="button"
                  @click="submitTidalRedirect"
                  :disabled="!tidalRedirectInput.trim()"
                  class="px-3 py-1.5 rounded bg-primary text-on-accent disabled:opacity-50"
                  data-testid="tidal-login-submit"
                >
                  Finish
                </button>
              </div>
              <p v-if="tidalRedirectError" class="text-error" role="alert">{{ tidalRedirectError }}</p>
            </div>
          </div>
          
        </div>
      </section>

      <!-- Import Tools Section -->
      <section class="import-tools mb-10">
        <h2 class="text-xl font-semibold text-gray-900 dark:text-white mb-4">Import Tools</h2>
        
        <div class="grid grid-cols-1 md:grid-cols-2 gap-4">
          
          <!-- Import from URL (C-03 & C-04) -->
          <div class="import-card url-import p-6 rounded-xl border border-gray-200 dark:border-border-dark bg-white dark:bg-surface-dark">
            <div class="flex items-center gap-4 mb-4">
              <div class="h-12 w-12 rounded-xl bg-primary/10 text-primary flex items-center justify-center">
                <span class="material-symbols-outlined text-[28px]">link</span>
              </div>
              <div>
                <h3 class="font-semibold text-gray-900 dark:text-white">Import from URL</h3>
                <p class="text-sm text-text-secondary">Import individual tracks into the download queue from streaming URLs</p>
              </div>
            </div>

            <div class="space-y-3">
              <div class="relative">
                <input
                  v-model="importUrl"
                  type="text"
                  placeholder="Paste Spotify, Qobuz, Tidal, or Deezer track URL..."
                  class="w-full px-4 py-3 bg-gray-50 dark:bg-surface-highlight border border-gray-200 dark:border-border-dark rounded-lg text-gray-900 dark:text-white placeholder-gray-400 focus:outline-none focus:ring-2 focus:ring-primary/50 text-sm"
                  :disabled="importUrlLoading"
                  @keyup.enter="handleImportUrl"
                >
              </div>
              <p class="text-xs text-text-secondary">e.g., https://open.spotify.com/track/4cOdK2wGLETKBW3PvgPWqT</p>

              <div class="flex items-center justify-between flex-wrap gap-2">
                <div class="flex items-center gap-2">
                  <span class="text-xs text-text-secondary font-medium">Supported:</span>
                  <div class="flex flex-wrap gap-1.5">
                    <span class="inline-flex items-center gap-1 px-2 py-0.5 rounded text-xs bg-gray-100 dark:bg-surface-highlight text-gray-700 dark:text-gray-300 border border-gray-200 dark:border-border-dark font-medium">
                      <span class="text-emerald-500 text-[11px]">●</span> Spotify
                    </span>
                    <span class="inline-flex items-center gap-1 px-2 py-0.5 rounded text-xs bg-gray-100 dark:bg-surface-highlight text-gray-700 dark:text-gray-300 border border-gray-200 dark:border-border-dark font-medium">
                      <span class="text-blue-500 text-[11px]">●</span> Qobuz
                    </span>
                    <span class="inline-flex items-center gap-1 px-2 py-0.5 rounded text-xs bg-gray-100 dark:bg-surface-highlight text-gray-700 dark:text-gray-300 border border-gray-200 dark:border-border-dark font-medium">
                      <span class="text-cyan-400 text-[11px]">●</span> Tidal
                    </span>
                    <span class="inline-flex items-center gap-1 px-2 py-0.5 rounded text-xs bg-gray-100 dark:bg-surface-highlight text-gray-700 dark:text-gray-300 border border-gray-200 dark:border-border-dark font-medium">
                      <span class="text-purple-500 text-[11px]">●</span> Deezer
                    </span>
                  </div>
                </div>
                <button
                  @click="handleImportUrl"
                  :disabled="!importUrl || importUrlLoading"
                  :class="[
                    'px-5 py-2 rounded-lg text-sm font-medium transition-colors flex items-center gap-2',
                    importUrl && !importUrlLoading
                      ? 'bg-primary hover:bg-primary-hover text-on-accent'
                      : 'bg-gray-200 dark:bg-gray-700 text-gray-500 cursor-not-allowed'
                  ]"
                >
                  <span v-if="importUrlLoading" class="material-symbols-outlined text-[16px] animate-spin">sync</span>
                  {{ importUrlLoading ? 'Importing...' : 'Import' }}
                </button>
              </div>
            </div>
          </div>

          <!-- Import from File (C-05: Documented formats and standard) -->
          <div class="import-card file-import p-6 rounded-xl border border-gray-200 dark:border-border-dark bg-white dark:bg-surface-dark">
            <div class="flex items-center gap-4 mb-4">
              <div class="h-12 w-12 rounded-xl bg-purple-500/10 text-purple-500 flex items-center justify-center">
                <span class="material-symbols-outlined text-[28px]">description</span>
              </div>
              <div>
                <h3 class="font-semibold text-gray-900 dark:text-white">Import from File</h3>
                <p class="text-sm text-text-secondary">Import playlists from standard M3U, CSV, or text files</p>
              </div>
            </div>

            <div
              @dragover.prevent="isDragging = true"
              @dragleave="isDragging = false"
              @drop.prevent="handleFileDrop"
              :class="[
                'drag-drop-area p-6 border-2 border-dashed rounded-xl text-center cursor-pointer transition-all',
                isDragging ? 'border-primary bg-primary/5' : 'border-gray-300 dark:border-gray-600 hover:border-primary/50'
              ]"
              @click="triggerFileInput"
            >
              <input ref="fileInput" type="file" accept=".csv,.m3u,.m3u8,.txt" class="hidden" @change="handleFileSelect">
              <span class="material-symbols-outlined text-[32px] text-gray-400 mb-2">cloud_upload</span>
              <p class="text-sm text-gray-700 dark:text-gray-300 mb-1">Drag file here or click to browse</p>
              <p class="text-xs text-text-secondary">M3U, M3U8, CSV, TXT (up to 10MB)</p>
            </div>

            <!-- Explicit format documentation and standard (C-05) -->
            <div class="mt-4 p-3 bg-gray-50 dark:bg-surface-highlight/40 rounded-lg border border-gray-200 dark:border-border-dark text-xs space-y-2 text-left">
              <div class="font-semibold text-gray-900 dark:text-white flex items-center gap-1.5">
                <span class="material-symbols-outlined text-[16px] text-primary">info</span>
                Supported formats and standards
              </div>
              <ul class="space-y-1 text-text-secondary text-[11px] leading-relaxed">
                <li><strong class="text-gray-800 dark:text-gray-200">M3U / M3U8</strong>: Extended M3U standard (<code class="text-primary font-mono text-[10px]">#EXTINF:duration,Artist - Title</code>) or a list of local audio file paths.</li>
                <li><strong class="text-gray-800 dark:text-gray-200">CSV</strong> (RFC 4180): With header (<code class="text-primary font-mono text-[10px]">title, artist, isrc, path</code>) or without header (<code class="text-primary font-mono text-[10px]">Title, Artist</code>).</li>
                <li><strong class="text-gray-800 dark:text-gray-200">TXT</strong>: One track per line as <code class="text-primary font-mono text-[10px]">Artist - Title</code> or a local file path.</li>
              </ul>
              <p class="text-[10px] text-gray-500 dark:text-gray-400">
                Tracks are matched automatically against your local library by exact ISRC, download path, or exact title-and-artist match.
              </p>
            </div>

            <div class="mt-3 flex justify-end">
              <button @click="triggerFileInput" class="px-4 py-2 bg-gray-100 dark:bg-surface-highlight hover:bg-gray-200 dark:hover:bg-gray-700 text-gray-700 dark:text-gray-300 rounded-lg text-sm font-medium transition-colors">
                Browse Files
              </button>
            </div>
          </div>
          
        </div>
      </section>

      <!-- Local Library Section -->
      <section class="local-library">
        <div class="flex items-center justify-between mb-4">
          <h2 class="text-xl font-semibold text-gray-900 dark:text-white">Local Library</h2>
          <span class="text-sm text-text-secondary">{{ libraryPaths.length }} folder{{ libraryPaths.length !== 1 ? 's' : '' }}</span>
        </div>
        
        <div class="rounded-xl border border-gray-200 dark:border-border-dark bg-white dark:bg-surface-dark overflow-hidden">
          <!-- Empty State -->
          <div v-if="libraryPaths.length === 0" class="p-8 text-center" data-testid="library-paths-empty">
            <span class="material-symbols-outlined text-4xl text-gray-400 dark:text-gray-500 mb-2">folder_off</span>
            <p class="text-sm font-medium text-gray-700 dark:text-gray-300 mb-1">No library folders configured</p>
            <p class="text-xs text-text-secondary">Add a local music folder to scan and index your audio files</p>
          </div>

          <!-- Path Items -->
          <div 
            v-for="path in libraryPaths" 
            :key="path.id"
            class="library-path flex items-center justify-between p-5 border-b border-gray-100 dark:border-border-dark/50 last:border-0 hover:bg-gray-50 dark:hover:bg-surface-highlight/30 transition-colors"
          >
            <div class="flex items-center gap-4">
              <div class="h-11 w-11 flex items-center justify-center rounded-xl bg-gradient-to-br from-blue-500/10 to-cyan-500/10 text-blue-500">
                <span class="material-symbols-outlined text-[24px]">folder</span>
              </div>
              <div class="flex flex-col">
                <span class="text-sm font-medium text-gray-900 dark:text-white font-mono">{{ path.path }}</span>
                <div class="flex items-center gap-3 mt-1">
                  <span class="text-xs text-text-secondary">{{ path.tracks }} Tracks</span>
                  <span class="text-[10px] text-gray-600 dark:text-gray-500">•</span>
                  <span :class="['flex items-center gap-1 text-xs', path.status === 'healthy' ? 'text-success' : 'text-amber-500']">
                    <span class="w-1.5 h-1.5 rounded-full" :class="path.status === 'healthy' ? 'bg-success' : 'bg-amber-500'"></span>
                    {{ path.status === 'healthy' ? 'Healthy' : 'Needs Scan' }}
                  </span>
                  <span class="text-[10px] text-gray-600 dark:text-gray-500">•</span>
                  <span class="text-xs text-text-secondary">Last scan: {{ path.lastScan }}</span>
                </div>
              </div>
            </div>
            
            <div class="flex items-center gap-1">
              <button @click="rescanPath(path)" class="p-2.5 text-gray-400 hover:text-primary hover:bg-primary/10 rounded-lg transition-colors" title="Rescan">
                <span class="material-symbols-outlined text-[20px]">sync</span>
              </button>
              <button @click="removePath(path)" class="p-2.5 text-gray-400 hover:text-error hover:bg-error/10 rounded-lg transition-colors" title="Remove">
                <span class="material-symbols-outlined text-[20px]">delete</span>
              </button>
            </div>
          </div>
          
          <!-- Add Path Button -->
          <div class="p-4 bg-gray-50 dark:bg-shell/50 space-y-3">
            <button @click="showScanDialog = true" class="w-full py-4 border-2 border-dashed border-gray-300 dark:border-border-dark rounded-xl text-gray-500 dark:text-gray-400 hover:border-primary hover:text-primary hover:bg-primary/5 transition-all flex items-center justify-center gap-2 text-sm font-medium">
              <span class="material-symbols-outlined text-[20px]">add</span>
              Add Library Path
            </button>

            <!-- F-01/F-02: file-based import. It is NOT another service:
                 it scans a folder and adds it as a local source, with its own scoring. -->
            <button
              @click="showLocalSyncModal = true"
              data-testid="accounts-import-local-folder"
              class="w-full px-4 py-3 bg-primary hover:bg-primary-hover text-on-accent rounded-xl flex items-center justify-center gap-2 text-sm font-semibold transition-colors shadow-sm"
            >
              <span class="material-symbols-outlined text-[20px]">folder_open</span>
              Import local library from a folder
            </button>
            <p class="text-xs text-text-secondary text-center">
              Reads your audio files (FLAC, MP3, M4A), avoids duplicates, and computes their metadata.
            </p>
          </div>
        </div>
      </section>
      
      <!-- Recent Activity Section (Collapsible) -->
      <section class="activity-log">
        <button @click="showActivityLog = !showActivityLog" class="w-full flex items-center justify-between py-4">
          <div class="flex items-center gap-3">
            <h2 class="text-xl font-semibold text-gray-900 dark:text-white">Recent Activity</h2>
            <span class="px-2 py-0.5 bg-primary/10 text-primary text-xs font-medium rounded-full">{{ activityLog.length }} recent</span>
          </div>
          <span :class="['material-symbols-outlined text-gray-400 transition-transform', showActivityLog ? 'rotate-180' : '']">expand_more</span>
        </button>
        
        <Transition name="expand">
          <div v-if="showActivityLog" class="rounded-xl border border-gray-200 dark:border-border-dark bg-white dark:bg-surface-dark overflow-hidden">
            <!-- Empty State -->
            <div v-if="activityLog.length === 0" class="p-8 text-center" data-testid="activity-log-empty">
              <span class="material-symbols-outlined text-4xl text-gray-400 dark:text-gray-500 mb-2">history</span>
              <p class="text-sm font-medium text-gray-700 dark:text-gray-300 mb-1">No recent activity</p>
              <p class="text-xs text-text-secondary">Sync events, imports and folder scans will appear here</p>
            </div>

            <table v-else class="w-full">
              <thead>
                <tr class="border-b border-gray-200 dark:border-border-dark bg-gray-50 dark:bg-surface-highlight/30">
                  <th class="px-4 py-3 text-left text-xs font-semibold text-text-secondary uppercase tracking-wide w-24">Time</th>
                  <th class="px-4 py-3 text-left text-xs font-semibold text-text-secondary uppercase tracking-wide w-32">Service</th>
                  <th class="px-4 py-3 text-left text-xs font-semibold text-text-secondary uppercase tracking-wide">Action</th>
                  <th class="px-4 py-3 text-left text-xs font-semibold text-text-secondary uppercase tracking-wide">Result</th>
                  <th class="px-4 py-3 text-center text-xs font-semibold text-text-secondary uppercase tracking-wide w-16">Status</th>
                </tr>
              </thead>
              <tbody>
                <tr 
                  v-for="entry in activityLog" 
                  :key="entry.id"
                  class="activity-entry border-b border-gray-100 dark:border-border-dark/50 last:border-0 hover:bg-gray-50 dark:hover:bg-surface-highlight/30 transition-colors"
                >
                  <td class="px-4 py-3 text-sm text-text-secondary">{{ entry.time }}</td>
                  <td class="px-4 py-3">
                    <div class="flex items-center gap-2">
                      <span class="material-symbols-outlined text-[18px]" aria-hidden="true">{{ entry.serviceIcon }}</span>
                      <span class="text-sm text-gray-700 dark:text-gray-300">{{ entry.service }}</span>
                    </div>
                  </td>
                  <td class="px-4 py-3 text-sm text-gray-900 dark:text-white">{{ entry.action }}</td>
                  <td class="px-4 py-3 text-sm" :class="entry.success ? 'text-success' : 'text-error'">{{ entry.result }}</td>
                  <td class="px-4 py-3 text-center">
                    <span :class="['material-symbols-outlined text-[18px]', entry.success ? 'text-success' : 'text-error']">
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
    <Teleport to="body">
      <Transition name="fade">
        <div v-if="showSettingsModal" class="service-settings-overlay fixed inset-0 bg-black/50 flex items-center justify-center z-50 p-8" @click.self="showSettingsModal = false">
          <div class="service-settings-modal bg-white dark:bg-surface-dark rounded-2xl w-full max-w-xl max-h-[90vh] overflow-hidden shadow-2xl">
            <!-- Modal Header -->
            <div class="px-6 py-4 border-b border-gray-200 dark:border-border-dark flex items-center justify-between">
              <div class="flex items-center gap-3">
                <div :class="['h-10 w-10 rounded-xl flex items-center justify-center shrink-0', selectedService?.bgClass]">
                  <span class="material-symbols-outlined text-[22px]">{{ selectedService?.icon }}</span>
                </div>
                <h3 class="font-semibold text-gray-900 dark:text-white text-lg">{{ selectedService?.name }} Settings</h3>
              </div>
              <button @click="showSettingsModal = false" class="p-2 hover:bg-gray-100 dark:hover:bg-surface-highlight rounded-lg transition-colors">
                <span class="material-symbols-outlined text-gray-400">close</span>
              </button>
            </div>
            
            <!-- Tab Navigation -->
            <div class="modal-tabs flex border-b border-gray-200 dark:border-border-dark px-6">
              <button 
                v-for="tab in settingsTabs" 
                :key="tab.id"
                @click="activeSettingsTab = tab.id"
                :class="[
                  'px-4 py-3 text-sm font-medium border-b-2 -mb-px transition-colors',
                  activeSettingsTab === tab.id 
                    ? 'text-primary border-primary' 
                    : 'text-text-secondary border-transparent hover:text-gray-700 dark:hover:text-gray-300'
                ]"
              >
                {{ tab.label }}
              </button>
            </div>
            
            <!-- Tab Content -->
            <div class="p-6 overflow-y-auto max-h-[50vh]">
              <!-- General Tab (C-09 / Q-01: Manage accounts & add accounts directly from service tab) -->
              <div v-if="activeSettingsTab === 'general'" class="space-y-6">
                <div>
                  <h4 class="text-sm font-semibold text-gray-900 dark:text-white mb-3">Account</h4>
                  <div class="p-4 bg-gray-50 dark:bg-surface-highlight/50 rounded-lg space-y-3">
                    <div class="flex items-center justify-between">
                      <span class="text-sm text-gray-700 dark:text-gray-300">Connected as:</span>
                      <span class="text-sm font-medium text-gray-900 dark:text-white"><AccountEmail :text="formatAccountUser(selectedService)" :account="pickPrimaryAccount(selectedService?.accounts)" /></span>
                    </div>

                    <!-- Accounts list for this service (C-09 / Q-01) -->
                    <div v-if="selectedService?.accounts && selectedService.accounts.length > 0" class="space-y-2 pt-2 border-t border-gray-200 dark:border-border-dark">
                      <p class="text-xs font-medium text-text-secondary">Linked accounts ({{ selectedService.accounts.length }}):</p>
                      <div
                        v-for="acct in orderedAccounts(selectedService.accounts)"
                        :key="acct.id"
                        class="flex flex-wrap items-center justify-between p-2 rounded bg-white dark:bg-surface-dark border text-xs"
                        :class="acct.is_active ? 'border-primary/40' : 'border-gray-200 dark:border-border-dark'"
                        :data-testid="`settings-account-row-${acct.id}`"
                        :data-active="acct.is_active ? 'true' : 'false'"
                      >
                        <!-- Inline rename: the account name is the user's, so it
                             survives logins and the automatic identity refresh. -->
                        <div v-if="renamingAccountId === acct.id" class="flex items-center gap-1.5 w-full">
                          <input
                            v-model="renameAccountValue"
                            type="text"
                            maxlength="128"
                            class="flex-1 min-w-0 px-2 py-1 rounded border border-gray-300 dark:border-border-dark bg-white dark:bg-surface-dark text-gray-900 dark:text-white text-xs focus:outline-none focus:border-primary"
                            placeholder="Account name"
                            :data-testid="`account-rename-input-${acct.id}`"
                            @keyup.enter="saveAccountRename(acct.id)"
                            @keyup.escape="cancelAccountRename()"
                          />
                          <button
                            @click="saveAccountRename(acct.id)"
                            class="px-2 py-1 text-primary hover:bg-primary/10 rounded font-medium"
                            :data-testid="`account-rename-save-${acct.id}`"
                          >
                            Save
                          </button>
                          <button
                            @click="cancelAccountRename()"
                            class="px-2 py-1 text-text-secondary hover:text-primary rounded"
                          >
                            Cancel
                          </button>
                        </div>
                        <template v-else>
                          <div class="flex flex-col truncate mr-2">
                            <span class="font-medium text-gray-900 dark:text-white truncate">
                              <AccountEmail :text="formatAccountLabel(acct)" :account="acct" />
                              <span v-if="acct.is_active" class="ml-1 px-1.5 py-0.5 rounded-full bg-success/10 text-success text-[10px] font-semibold uppercase tracking-wide align-middle">Active</span>
                              <span v-else-if="acct.credentials_invalid" class="ml-1 px-1.5 py-0.5 rounded-full bg-error/10 text-error text-[10px] font-semibold uppercase tracking-wide align-middle">Reauth</span>
                            </span>
                            <span v-if="accountRowEmail(acct)" class="text-text-secondary truncate"><AccountEmail :text="accountRowEmail(acct) ?? ''" :account="acct" /></span>
                            <!-- Masked stored-credential state: what is on file, never its value. -->
                            <span
                              v-if="storedCredentialState(acct).has_credential"
                              class="flex items-center gap-1 text-text-secondary truncate"
                            >
                              <span class="material-symbols-outlined text-[12px]" aria-hidden="true">{{ credentialStateIcon(acct) }}</span>
                              <span class="truncate">{{ describeCredentialState(acct) }}</span>
                            </span>
                            <span v-if="acct.credentials_invalid" class="text-error text-[10px]">Reconnect required to use this account</span>
                          </div>
                          <div class="flex items-center gap-1.5 shrink-0" :class="{ 'opacity-50 pointer-events-none': isAccountBusy(acct.id) }" :aria-busy="isAccountBusy(acct.id)">
<span v-if="isAccountBusy(acct.id)" class="text-xs text-text-secondary animate-pulse" role="status" :data-testid="`account-busy-${acct.id}`">Working…</span>
                            <button
                              v-if="!acct.is_active"
                              @click="activateAccount(acct.id)"
                              class="px-2 py-1 text-primary hover:bg-primary/10 rounded font-medium"
                            >
                              Use this
                            </button>
                            <button
                              v-if="canUseSyncRunsFor(selectedService?.id)"
                              @click="syncAccountNow(acct)"
                              :disabled="Boolean(liveRuns[acct.id] && !liveRuns[acct.id]!.terminal)"
                              class="px-2 py-1 text-primary hover:bg-primary/10 rounded font-medium disabled:opacity-50"
                              :title="syncRunChannelFor(selectedService?.id) === 'persisted'
                                ? 'Sync this account\'s favorites now (progress, cancellation and history)'
                                : 'Sync this account now (same phases and progress as the service sync)'"
                              :data-testid="`sync-run-start-${acct.id}`"
                            >
                              Sync now
                            </button>
                            <!-- #78 (ADR-0006, decisión 25): sync manual por
                                 cuenta o por colección. Si el servicio ya
                                 sincroniza, la petición espera en cola. -->
                            <select
                              v-if="!scopedSyncs[acct.id]"
                              :value="''"
                              class="px-1 py-1 rounded border border-gray-200 dark:border-border-dark bg-transparent text-primary font-medium"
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
                              class="px-2 py-1 text-text-secondary flex items-center gap-1"
                              :data-testid="`sync-scope-status-${acct.id}`"
                            >
                              <span class="material-symbols-outlined text-[14px]" :class="{ 'animate-spin': !scopedSyncs[acct.id]!.queued }" aria-hidden="true">{{ scopedSyncs[acct.id]!.queued ? 'schedule' : 'sync' }}</span>
                              {{ scopedSyncLabel(acct.id) }}
                            </span>
                            <button
                              @click="resyncAccount(selectedService?.id, acct.id)"
                              :disabled="syncingServices[selectedService?.id]"
                              class="px-2 py-1 text-primary hover:bg-primary/10 rounded font-medium disabled:opacity-50"
                              title="Delete this account's imported data and sync it again from scratch"
                            >
                              Re-sync
                            </button>
                            <button
                              @click="startAccountRename(acct)"
                              class="px-2 py-1 text-text-secondary hover:text-primary rounded"
                              :data-testid="`account-rename-${acct.id}`"
                            >
                              Rename
                            </button>
                            <button
                              @click="reconnectAccount(acct)"
                              class="px-2 py-1 text-text-secondary hover:text-primary rounded"
                            >
                              Reconnect
                            </button>
                            <button
                              @click="disconnectService(selectedService?.id, acct.id)"
                              class="px-2 py-1 text-text-secondary hover:text-error hover:bg-error/10 rounded"
                            >
                              Disconnect
                            </button>
                            <button
                              @click="openDeleteDialog(acct)"
                              class="px-2 py-1 text-error hover:bg-error/10 rounded"
                            >
                              Remove
                            </button>
                          </div>
                        </template>

                        <!-- SyncRun: corrida en vivo (cuenta, fase, progreso,
                             importados, tiempo) e historial reciente
                             (issues #65/#68, ADR-0006). Misma tarjeta para el
                             canal persistido y para el orquestador común. -->
                        <div
                          v-if="isSyncRunVisibleFor(acct)"
                          class="w-full mt-1 p-2 rounded bg-gray-50 dark:bg-surface-highlight/40 border border-gray-200 dark:border-border-dark text-xs space-y-1"
                          :data-testid="`sync-run-panel-${acct.id}`"
                        >
                          <div
                            v-if="liveRuns[acct.id] && !liveRuns[acct.id]!.terminal"
                            class="flex items-center justify-between gap-2"
                          >
                            <div class="flex items-center gap-2 min-w-0">
                              <span class="material-symbols-outlined text-[16px] animate-spin text-primary" aria-hidden="true">sync</span>
                              <span class="font-medium text-gray-900 dark:text-white truncate">
                                {{ syncRunPhaseLabel(liveRuns[acct.id]!.phase) }}
                              </span>
                              <span class="text-text-secondary shrink-0" :data-testid="`sync-run-counters-${acct.id}`">
                                {{ liveRuns[acct.id]!.seen }} seen<span v-if="liveRuns[acct.id]!.reportedTotal != null"> of {{ liveRuns[acct.id]!.reportedTotal }}</span> · {{ liveRuns[acct.id]!.imported }} imported
                              </span>
                            </div>
                            <div class="flex items-center gap-2 shrink-0">
                              <span class="text-text-secondary tabular-nums">{{ syncRunElapsed(acct.id) }}</span>
                              <!-- Solo el canal persistido expone cancelación;
                                   el orquestador no promete una bandera que no tiene. -->
                              <button
                                v-if="liveRuns[acct.id]!.channel === 'persisted'"
                                @click="cancelAccountRun(acct)"
                                class="px-2 py-0.5 text-error hover:bg-error/10 rounded font-medium"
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
                              <span class="text-text-secondary truncate">
                                Last run:
                                {{ syncRunStatusLabel(runStateOf(runHistory[acct.id]![0])) }} ·
                                {{ runHistory[acct.id]![0].imported_total }} imported
                                <span v-if="runHistory[acct.id]![0].error_count > 0"> · {{ runHistory[acct.id]![0].error_count }} gap(s)</span>
                              </span>
                              <span class="text-text-secondary shrink-0 tabular-nums">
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
                                class="px-1.5 py-0.5 rounded bg-gray-100 dark:bg-surface-highlight text-text-secondary"
                                :data-testid="`sync-run-coverage-${acct.id}-${entry.collection}`"
                              >
                                {{ syncCollectionLabel(entry.collection) }}: {{ formatCoverage(entry) }}
                              </span>
                            </div>

                            <!-- Historial retenido (hasta 20 corridas, decisión 22).
                                 Cada entrada expande su propia cobertura. -->
                            <details v-if="runHistory[acct.id]!.length > 1" class="text-text-secondary">
                              <summary class="cursor-pointer select-none" :data-testid="`sync-run-history-${acct.id}`">
                                History ({{ runHistory[acct.id]!.length }})
                              </summary>
                              <ul class="mt-1 space-y-0.5">
                                <li v-for="run in runHistory[acct.id]" :key="run.id">
                                  <button
                                    type="button"
                                    class="w-full flex items-center justify-between gap-2 text-left hover:text-primary"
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
                                      class="px-1.5 py-0.5 rounded bg-gray-100 dark:bg-surface-highlight"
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
                            <span class="text-text-secondary truncate">
                              Last run: {{ syncRunStatusLabel(liveRuns[acct.id]!.status) }} ·
                              {{ liveRuns[acct.id]!.imported }} imported
                            </span>
                            <span class="text-text-secondary shrink-0 tabular-nums">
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
                        class="w-full px-4 py-2.5 bg-primary hover:bg-primary-hover text-on-accent rounded-lg text-sm font-medium transition-colors flex items-center justify-center gap-2 shadow-sm disabled:opacity-50"
                      >
                        <span v-if="authLoading === selectedService?.id" class="material-symbols-outlined text-[18px] animate-spin">sync</span>
                        <span v-else class="material-symbols-outlined text-[18px]">person_add</span>
                        Add another account to {{ selectedService?.name }}
                      </button>
                    </div>

                    <div class="flex gap-2 pt-2">
                      <button @click="reconnectService(selectedService?.id); showSettingsModal = false" class="flex-1 px-3 py-2 bg-white dark:bg-surface-dark border border-gray-200 dark:border-border-dark hover:bg-gray-50 dark:hover:bg-surface-highlight rounded-lg text-sm font-medium text-gray-700 dark:text-gray-300 transition-colors">
                        Re-authenticate
                      </button>
                    </div>
                    <button @click="disconnectService(selectedService?.id); showSettingsModal = false" class="w-full px-3 py-2 border border-error/50 text-error hover:bg-error/10 rounded-lg text-sm font-medium transition-colors">
                      Disconnect Service
                    </button>
                  </div>
                </div>
              </div>
              
              <!-- Import Tab: Granular Import Preferences (Single source of truth) -->
              <div v-else-if="activeSettingsTab === 'import'" class="space-y-6">
                <div v-if="loadingServicePreferences" class="flex items-center justify-center py-8 gap-2 text-text-secondary">
                  <span class="material-symbols-outlined animate-spin text-[20px]">progress_activity</span>
                  <span class="text-sm">Loading preferences...</span>
                </div>
                <div v-else class="space-y-4">
                  <h4 class="text-sm font-semibold text-gray-900 dark:text-white">What will be imported:</h4>
                  <div class="space-y-2.5">
                    <label class="flex items-center justify-between p-3 bg-gray-50 dark:bg-surface-highlight/50 rounded-lg cursor-pointer hover:bg-gray-100 dark:hover:bg-surface-highlight transition-colors">
                      <div class="flex items-center gap-2.5">
                        <span class="material-symbols-outlined text-[20px] text-primary">favorite</span>
                        <span class="text-sm font-medium text-gray-700 dark:text-gray-300">Favorite tracks</span>
                      </div>
                      <input type="checkbox" v-model="servicePreferencesData.favorite_tracks" class="w-4 h-4 rounded border-gray-300 text-primary focus:ring-primary">
                    </label>

                    <label class="flex items-center justify-between p-3 bg-gray-50 dark:bg-surface-highlight/50 rounded-lg cursor-pointer hover:bg-gray-100 dark:hover:bg-surface-highlight transition-colors">
                      <div class="flex items-center gap-2.5">
                        <span class="material-symbols-outlined text-[20px] text-primary">album</span>
                        <span class="text-sm font-medium text-gray-700 dark:text-gray-300">Favorite albums</span>
                      </div>
                      <input type="checkbox" v-model="servicePreferencesData.favorite_albums" class="w-4 h-4 rounded border-gray-300 text-primary focus:ring-primary">
                    </label>

                    <label class="flex items-center justify-between p-3 bg-gray-50 dark:bg-surface-highlight/50 rounded-lg cursor-pointer hover:bg-gray-100 dark:hover:bg-surface-highlight transition-colors">
                      <div class="flex items-center gap-2.5">
                        <span class="material-symbols-outlined text-[20px] text-primary">person</span>
                        <span class="text-sm font-medium text-gray-700 dark:text-gray-300">Favorite artists</span>
                      </div>
                      <input type="checkbox" v-model="servicePreferencesData.favorite_artists" class="w-4 h-4 rounded border-gray-300 text-primary focus:ring-primary">
                    </label>

                    <label class="flex items-center justify-between p-3 bg-gray-50 dark:bg-surface-highlight/50 rounded-lg cursor-pointer hover:bg-gray-100 dark:hover:bg-surface-highlight transition-colors">
                      <div class="flex items-center gap-2.5">
                        <span class="material-symbols-outlined text-[20px] text-primary">queue_music</span>
                        <span class="text-sm font-medium text-gray-700 dark:text-gray-300">Playlists</span>
                      </div>
                      <input type="checkbox" v-model="servicePreferencesData.playlists" class="w-4 h-4 rounded border-gray-300 text-primary focus:ring-primary">
                    </label>

                    <label class="flex items-center justify-between p-3 bg-gray-50 dark:bg-surface-highlight/50 rounded-lg cursor-pointer hover:bg-gray-100 dark:hover:bg-surface-highlight transition-colors">
                      <div class="flex items-center gap-2.5">
                        <span class="material-symbols-outlined text-[20px] text-primary">shopping_bag</span>
                        <span class="text-sm font-medium text-gray-700 dark:text-gray-300">Purchases</span>
                      </div>
                      <input type="checkbox" v-model="servicePreferencesData.purchases" class="w-4 h-4 rounded border-gray-300 text-primary focus:ring-primary">
                    </label>

                    <label class="flex items-center justify-between p-3 bg-gray-50 dark:bg-surface-highlight/50 rounded-lg cursor-pointer hover:bg-gray-100 dark:hover:bg-surface-highlight transition-colors">
                      <div class="flex items-center gap-2.5">
                        <span class="material-symbols-outlined text-[20px] text-primary">history</span>
                        <span class="text-sm font-medium text-gray-700 dark:text-gray-300">History / Library tracks</span>
                      </div>
                      <input type="checkbox" v-model="servicePreferencesData.library_history" class="w-4 h-4 rounded border-gray-300 text-primary focus:ring-primary">
                    </label>

                    <label class="flex items-center justify-between p-3 bg-gray-50 dark:bg-surface-highlight/50 rounded-lg cursor-pointer hover:bg-gray-100 dark:hover:bg-surface-highlight transition-colors">
                      <div class="flex items-center gap-2.5">
                        <span class="material-symbols-outlined text-[20px] text-primary">visibility</span>
                        <span class="text-sm font-medium text-gray-700 dark:text-gray-300">Appearances</span>
                      </div>
                      <input type="checkbox" v-model="servicePreferencesData.include_appearances" class="w-4 h-4 rounded border-gray-300 text-primary focus:ring-primary">
                    </label>
                  </div>
                </div>
              </div>
              
              <!-- #197 (SB02): la pestaña «Advanced» del modal se retira con
                   el interruptor de sync incremental — ningún código lo leía
                   para decidir el recorrido del sync (siempre recorrido
                   completo). -->
            </div>
            
            <!-- Modal Footer -->
            <div class="px-6 py-4 border-t border-gray-200 dark:border-border-dark flex justify-end gap-3">
              <button @click="showSettingsModal = false" class="px-5 py-2 text-gray-700 dark:text-gray-300 hover:bg-gray-100 dark:hover:bg-surface-highlight rounded-lg text-sm font-medium transition-colors">
                Cancel
              </button>
              <button 
                @click="saveServicePreferences" 
                :disabled="savingServicePreferences"
                class="px-5 py-2 bg-primary hover:bg-primary-hover text-on-accent rounded-lg text-sm font-medium transition-colors flex items-center gap-2"
              >
                <span v-if="savingServicePreferences" class="material-symbols-outlined text-[16px] animate-spin">sync</span>
                {{ savingServicePreferences ? 'Saving...' : 'Save Changes' }}
              </button>
            </div>
          </div>
        </div>
      </Transition>
    </Teleport>
    
    <!-- Add Connection Wizard Modal -->
    <Teleport to="body">
      <Transition name="fade">
        <div v-if="showServiceModal" class="fixed inset-0 bg-black/50 flex items-center justify-center z-50 p-8" @click.self="showServiceModal = false">
          <div class="add-connection-wizard bg-white dark:bg-surface-dark rounded-2xl w-full max-w-2xl max-h-[90vh] overflow-hidden shadow-2xl">
            <!-- Modal Header -->
            <div class="px-6 py-4 border-b border-gray-200 dark:border-border-dark flex items-center justify-between">
              <h3 class="font-semibold text-gray-900 dark:text-white text-lg">Add New Service</h3>
              <button @click="showServiceModal = false" class="p-2 hover:bg-gray-100 dark:hover:bg-surface-highlight rounded-lg transition-colors">
                <span class="material-symbols-outlined text-gray-400">close</span>
              </button>
            </div>
            
            <!-- Service Grid -->
            <div class="p-6">
              <p class="text-sm text-text-secondary mb-4">Select a streaming service to connect:</p>
              <div class="grid grid-cols-3 gap-4">
                <button
                  v-for="service in services"
                  :key="service.id"
                  @click="connectService(service)"
                  :disabled="authLoading !== null"
                  class="disabled:opacity-50 disabled:cursor-not-allowed p-4 rounded-xl border border-gray-200 dark:border-border-dark hover:border-primary/50 hover:bg-primary/5 text-center transition-all cursor-pointer group"
                >
                  <div :class="['h-12 w-12 mx-auto rounded-xl flex items-center justify-center mb-2 transition-transform group-hover:scale-105', service.bgClass]">
                    <span class="material-symbols-outlined text-[24px]" aria-hidden="true">{{ service.icon }}</span>
                  </div>
                  <p class="font-medium text-gray-900 dark:text-white text-sm">{{ service.name }}</p>
                  <p v-if="service.status !== 'disconnected'" class="text-xs text-primary mt-1 font-medium">Add another account</p>
                  <p v-else class="text-xs text-text-secondary mt-1">Connect</p>
                </button>
              </div>
            </div>
          </div>
        </div>
      </Transition>
    </Teleport>
    
    <!-- Add Library Path Modal -->
    <Teleport to="body">
      <Transition name="fade">
        <div v-if="showScanDialog" class="fixed inset-0 bg-black/50 flex items-center justify-center z-50 p-8" @click.self="showScanDialog = false">
          <div class="scan-dialog bg-white dark:bg-surface-dark rounded-2xl w-full max-w-md shadow-2xl">
            <div class="px-6 py-4 border-b border-gray-200 dark:border-border-dark">
              <h3 class="text-lg font-semibold text-gray-900 dark:text-white">Add Local Library Path</h3>
            </div>
            
            <div class="p-6 space-y-4">
              <div>
                <label class="block text-sm font-medium text-gray-700 dark:text-gray-300 mb-2">Folder Path</label>
                <div class="flex gap-2">
                  <input v-model="newLibraryPath" type="text" placeholder="C:/Music/Library" class="flex-1 px-4 py-2.5 bg-gray-50 dark:bg-surface-highlight border border-gray-200 dark:border-border-dark rounded-lg text-gray-900 dark:text-white placeholder-gray-400 focus:outline-none focus:ring-2 focus:ring-primary/50 text-sm font-mono">
                  <button @click="browseFolder" class="px-4 py-2.5 bg-gray-100 dark:bg-surface-highlight hover:bg-gray-200 dark:hover:bg-gray-700 text-gray-700 dark:text-gray-300 rounded-lg text-sm font-medium transition-colors">
                    Browse...
                  </button>
                </div>
              </div>
              
              <div class="space-y-3">
                <label class="flex items-center gap-3 cursor-pointer">
                  <input type="checkbox" v-model="scanOptions.includeSubfolders" class="w-4 h-4 rounded border-gray-300 text-primary focus:ring-primary">
                  <span class="text-sm text-gray-700 dark:text-gray-300">Include subfolders</span>
                </label>
                <label class="flex items-center gap-3 cursor-pointer">
                  <input type="checkbox" v-model="scanOptions.watchForChanges" class="w-4 h-4 rounded border-gray-300 text-primary focus:ring-primary">
                  <span class="text-sm text-gray-700 dark:text-gray-300">Watch for changes (auto-rescan)</span>
                </label>
                <label class="flex items-center gap-3 cursor-pointer">
                  <input type="checkbox" v-model="scanOptions.skipSmallFiles" class="w-4 h-4 rounded border-gray-300 text-primary focus:ring-primary">
                  <span class="text-sm text-gray-700 dark:text-gray-300">Skip files under 1 MB</span>
                </label>
              </div>
            </div>
            
            <div class="px-6 py-4 border-t border-gray-200 dark:border-border-dark flex justify-end gap-3">
              <button @click="showScanDialog = false" class="px-5 py-2 text-gray-700 dark:text-gray-300 hover:bg-gray-100 dark:hover:bg-surface-highlight rounded-lg text-sm font-medium transition-colors">
                Cancel
              </button>
              <button
                @click="startScan"
                :disabled="isScanning"
                :class="[
                  'px-5 py-2 rounded-lg text-sm font-medium transition-colors',
                  isScanning ? 'bg-primary/50 text-on-accent cursor-not-allowed' : 'bg-primary hover:bg-primary-hover text-on-accent'
                ]"
              >
                {{ isScanning ? 'Scanning…' : 'Start Scan' }}
              </button>
            </div>
          </div>
        </div>
      </Transition>
    </Teleport>

    <!-- Import local files without presenting the folder as a remote service. -->
    <LocalLibrarySyncModal
      v-model="showLocalSyncModal"
      @sync-completed="handleLocalSyncCompleted"
    />

    <!-- Diálogo de baja de cuenta (issue #85, ADR-0007 decisión 3): explica
         qué se borra y qué se conserva ANTES de ejecutarlo, y el audio solo se
         borra con la casilla aparte, nunca implícito. -->
    <Teleport to="body">
      <Transition name="fade">
        <div
          v-if="deleteDialogAccount"
          class="fixed inset-0 z-50 flex items-center justify-center bg-black/50 p-4"
          data-testid="delete-account-dialog"
        >
          <div class="bg-surface rounded-xl shadow-xl max-w-md w-full p-5 text-sm">
            <h3 class="text-base font-semibold text-gray-900 dark:text-white mb-2">
              Remove “{{ deleteDialogAccount.label }}”?
            </h3>
            <div class="space-y-1.5 text-text-secondary mb-4">
              <p><span class="text-error font-medium">Deleted:</span> the account, its credentials, its imported library entries, favorites, playlists and sync history.</p>
              <p><span class="text-success font-medium">Kept:</span> canonical tracks, track sources and your downloaded files, so nothing shared is lost.</p>
              <p>This action cannot be undone.</p>
            </div>
            <label class="flex items-start gap-2 mb-4 rounded-lg bg-warning/5 border border-warning/30 p-2.5 cursor-pointer">
              <input
                v-model="deleteAudioChecked"
                type="checkbox"
                class="mt-0.5"
                data-testid="delete-audio-checkbox"
              />
              <span class="text-text-secondary">
                Also delete the audio files this account downloaded.
                <span class="block text-xs">Unchecked: the files stay on disk and in your library.</span>
              </span>
            </label>
            <div class="flex justify-end gap-2">
              <button
                type="button"
                @click="cancelDeleteDialog"
                class="px-4 py-2 rounded-lg text-text-secondary hover:bg-surface-highlight"
              >Cancel</button>
              <button
                type="button"
                @click="confirmDeleteAccount"
                :disabled="deletingAccount"
                class="px-4 py-2 rounded-lg bg-error text-white hover:opacity-90 disabled:opacity-50"
                data-testid="confirm-delete-account"
              >{{ deletingAccount ? 'Deleting…' : 'Delete account' }}</button>
            </div>
          </div>
        </div>
      </Transition>
    </Teleport>

    <!-- Spotify API Credentials Modal (C-01 / C-02: Hidden in modal unless deliberately opened) -->
    <Teleport to="body">
      <Transition name="fade">
        <div v-if="showSpotifyApiModal" class="fixed inset-0 bg-black/50 flex items-center justify-center z-50 p-8" @click.self="showSpotifyApiModal = false">
          <div class="bg-white dark:bg-surface-dark rounded-2xl w-full max-w-xl max-h-[90vh] overflow-hidden shadow-2xl flex flex-col" data-testid="spotify-api-section" id="spotify-api-config">
            <div class="px-6 py-4 border-b border-gray-200 dark:border-border-dark flex items-center justify-between">
              <div class="flex items-center gap-2">
                <span class="material-symbols-outlined text-primary">key</span>
                <h3 class="font-semibold text-gray-900 dark:text-white text-lg">Spotify API Credentials</h3>
              </div>
              <button @click="showSpotifyApiModal = false" class="p-2 hover:bg-gray-100 dark:hover:bg-surface-highlight rounded-lg transition-colors">
                <span class="material-symbols-outlined text-gray-400">close</span>
              </button>
            </div>
            <div class="p-6 overflow-y-auto">
              <SpotifyApiConfigCard ref="spotifyApiCard" @saved="onSpotifyApiSaved" />
            </div>
          </div>
        </div>
      </Transition>
    </Teleport>
  </div>
</template>

<script setup lang="ts">
import AccountEmail from '@/components/AccountEmail.vue'
import { ref, reactive, onMounted, onBeforeUnmount } from 'vue'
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
import { playlistsApi } from '@/api/playlists'
import type { ImportPlaylistFromFileResult } from '@/api/playlists'
import { useToast } from '@/composables/useToast'
import type { AccountLifecycleState, ImportResult, ServiceSyncResult } from '@/api/types'
import { useEventBus, TauriEvents } from '@/composables/useEventBus'
import { useGlobalTasks } from '@/composables/useGlobalTasks'
import { useSyncSettings } from '@/composables/useSyncSettings'
import { useAccountsStatus, SERVICE_ICON_SYMBOLS, claimIdentityRefreshRun } from '@/composables/useAccountsStatus'
import { useDownloadSettings } from '@/composables/useDownloadSettings'
import LocalLibrarySyncModal from '@/components/LocalLibrarySyncModal.vue';
import SpotifyApiConfigCard from '@/components/SpotifyApiConfigCard.vue'
import AccountSyncProfile from '@/components/AccountSyncProfile.vue'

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
  isLoading,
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
  matched_by?: 'external_user_id' | 'email' | 'no_identity' | null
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
    message: siblings > 0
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

/** #546: enlace del login PKCE de Tidal en curso y la dirección pegada por el usuario. */
const tidalLoginLink = ref<string | null>(null)
const tidalRedirectInput = ref('')
const tidalRedirectError = ref<string | null>(null)
/** #765: el backend ofrece el navegador del sistema (la ventana no avanzó en 60 s). */
const tidalFallbackOffered = ref(false)
/** Dueño del enlace mostrado y generación del intento: una respuesta tardía de
 *  un intento anterior (aunque sea del mismo perfil) no pisa al actual. */
const tidalLoginLinkOwner = ref<string | null>(null)
let tidalLoginGeneration = 0

function resetTidalLoginPanel() {
  tidalLoginGeneration++
  tidalLoginLink.value = null
  tidalLoginLinkOwner.value = null
  tidalRedirectInput.value = ''
  tidalRedirectError.value = null
  tidalFallbackOffered.value = false
}

async function loadTidalLoginLink(profileKey: string) {
  resetTidalLoginPanel()
  const generation = tidalLoginGeneration
  // El backend registra el enlace al abrir la ventana, un instante después de
  // `start_account_login`: unos reintentos cortos mientras el intento siga vivo.
  for (let i = 0; i < 15 && activeLoginProfileKey.value === profileKey; i++) {
    try {
      const link = await accountsApi.getTidalLoginLink(profileKey)
      if (generation !== tidalLoginGeneration) return
      tidalLoginLink.value = link
      tidalLoginLinkOwner.value = profileKey
      return
    } catch {
      await new Promise(resolve => setTimeout(resolve, 300))
    }
  }
  // Sin enlace (device code con SYNCIFY_TIDAL_DEVICE_LOGIN=1): no hay nada que mostrar.
}

async function openTidalLoginInBrowser() {
  const profileKey = activeLoginProfileKey.value
  if (!profileKey) return
  const generation = tidalLoginGeneration
  tidalRedirectError.value = null
  try {
    await accountsApi.openTidalLoginInBrowser(profileKey)
  } catch (e) {
    if (generation === tidalLoginGeneration) {
      tidalRedirectError.value = `Could not open the browser: ${safeAuthError(e)}. Copy the link below and open it by hand.`
    }
  }
}

async function copyTidalLoginLink() {
  if (!tidalLoginLink.value) return
  try {
    await navigator.clipboard.writeText(tidalLoginLink.value)
    showToast('Tidal sign-in link copied', 'success')
  } catch {
    showToast('Could not copy: select the link and copy it by hand', 'error')
  }
}

async function submitTidalRedirect() {
  const profileKey = activeLoginProfileKey.value
  if (!profileKey) return
  const generation = tidalLoginGeneration
  tidalRedirectError.value = null
  try {
    await accountsApi.submitTidalLoginRedirect(profileKey, tidalRedirectInput.value)
  } catch (e) {
    if (generation === tidalLoginGeneration) tidalRedirectError.value = safeAuthError(e)
  }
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
  if (authLoading.value === 'tidal') void loadTidalLoginLink(profileKey)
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
      listen<AccountLoginPayload>(TauriEvents.ACCOUNT_LOGIN_FALLBACK, event => {
        if (event?.payload?.profile_key && event.payload.profile_key !== profileKey) return
        tidalFallbackOffered.value = true
      }).then(unlisten => {
        if (settled) unlisten()
        else loginOutcomeUnlisteners.push(unlisten)
      }),
    ]).then(async () => {
      if (settled) return
      if (authLoading.value === 'tidal') {
        // #765: la oferta del navegador pudo salir antes de que escucháramos.
        const offered = await accountsApi.isTidalFallbackOffered(profileKey).catch(() => false)
        if (offered === true) tidalFallbackOffered.value = true
      }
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
  viewDisposed = true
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

function accountLabelCollision(accounts: { id: number; display_name?: string | null; email?: string | null }[], account: { id: number; display_name?: string | null; email?: string | null }) {
  return accounts.filter(item => formatAccountLabel(item) === formatAccountLabel(account)).length > 1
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
  const date = new Date(value)
  if (Number.isNaN(date.getTime())) return ''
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

/** Reconnect a single account (re-authenticate) instead of the whole service. */
async function reconnectAccount(account: any) {
  if (!account) return
  // Same auth flow as connecting: re-do the provider login for this service.
  const serviceId = findServiceIdForAccount(account)
  if (serviceId) await connectServiceFromCard(serviceId)
}

/**
 * Reautentica UNA cuenta desde su aviso de pausa (87b, #449).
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
  authLoading.value = serviceId ?? 'reauth'
  try {
    const started = await accountsApi.reauthenticateAccount(accountId)
    if (await cancelLoginStartedAfterUnmount(started.profile_key)) return
    const { outcome, payload } = await awaitLoginOutcome(started.profile_key)
    if (outcome === 'completed') {
      await fetchData()
      highlightedAccountId.value = accountId
      showToast(
        `Reconnected ${formatAccountLabel(account)}: sync and downloads resumed for this account`,
        'success',
      )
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
    .replace(/https?:\/\/\S+/gi, '[URL omitida]')
    .replace(/\b(?:Bearer\s+|sp_dc\s*[=:]\s*|sp_key\s*[=:]\s*|access_token\s*[=:]\s*|refresh_token\s*[=:]\s*|client_secret\s*[=:]\s*)\S+/gi, '[credencial omitida]')
    .slice(0, 300)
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
  if (serviceId === 'tidal') resetTidalLoginPanel()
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
        showToast(`Connected to ${serviceId} successfully!`, 'success')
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
  if (!isTest && typeof window !== 'undefined' && window.confirm) {
    const ok = window.confirm(`Disconnect the ${serviceId} account? You will need to sign in again to sync.`)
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
  const confirmed = window.confirm(
    `Re-sync this ${serviceName} account from scratch? Its imported tracks, favorites, playlists and counters will be deleted. The account, its credentials and your downloads are kept.`,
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

// Reconnect service (re-authenticate)
async function reconnectService(serviceId: string) {
  // Same as connect - just re-do the auth flow
  await connectServiceFromCard(serviceId)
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
    const serviceName = result.service.charAt(0).toUpperCase() + result.service.slice(1)
    const contentType = result.content_type.charAt(0).toUpperCase() + result.content_type.slice(1)

    showToast(`Added to download queue: ${serviceName} ${contentType} (${result.id})`, 'success')

    activityLog.value.unshift({
      id: Date.now(),
      time: 'Just now',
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
  const taskId = globalTasks.startSyncTask(serviceName)
  showToast(`Syncing ${serviceName}...`, 'info')
  
  try {
    const syncRes = await accountsApi.syncService(serviceKey, accountId ?? findAccountForService(serviceKey)?.id)

    // Genuine auth failures reject the invoke with a `RequiresAuth:` error and
    // are handled in the catch below. A resolved sync result with per-item
    // errors is never an auth failure: classifying those strings by substring
    // turned provider IDs containing "401" into a false reconnect prompt.
    if (!syncRes.success && syncRes.errors?.length > 0) {
      // Generic failures are also reduced to a safe message: a provider string
      // may carry session/cookie material.
      const safeErr = 'Sync failed — check the service connection'
      globalTasks.completeTask(taskId, false, safeErr)
      showToast(`${safeErr}`, 'error')
      activityLog.value.unshift({
        id: Date.now(),
        time: 'Just now',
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
        time: 'Just now',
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
        time: 'Just now',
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
    const formattedServiceName = serviceName.charAt(0).toUpperCase() + serviceName.slice(1)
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
      time: 'Just now',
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
    } else if (errorMsg.includes('400') || errorMsg.includes('CloudLibrary') || errorMsg.includes('Insufficient')) {
      showToast(`Apple Music: enable "Sync Library" in your Apple Music or iTunes app to allow syncing.`, 'error')
    } else {
      showToast(`Sync failed: something went wrong with ${formattedServiceName}`, 'error')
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
      time: 'Just now',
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
      time: 'Just now',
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
export interface LibraryPathEntry {
  id: number | string
  path: string
  tracks: string
  status: 'healthy' | 'pending'
  lastScan: string
}

export interface ActivityItem {
  id: number | string
  time: string
  service: string
  serviceIcon: string
  action: string
  result: string
  success: boolean
}

// Reactive state initialized honestly empty (no hardcoded mocks)
const libraryPaths = ref<LibraryPathEntry[]>([])

async function loadLibraryPaths() {
  try {
    await downloadSettings.loadSettings().catch(() => {})
    const configuredPath = (downloadSettings.downloadPath.value || downloadSettings.libraryRoot.value || '').trim()
    if (configuredPath && !libraryPaths.value.some(p => p.path === configuredPath)) {
      const stats = await libraryApi.getLibraryStats().catch(() => null)
      const tracksCount = stats?.total_tracks ? stats.total_tracks.toLocaleString() : '0'
      libraryPaths.value.push({
        id: Date.now(),
        path: configuredPath,
        tracks: tracksCount,
        status: 'healthy',
        lastScan: 'Configured',
      })
    }
  } catch (e) {
    console.warn('Failed to load library download paths:', e)
  }
}

// Activity Log
const showActivityLog = ref(false)
const activityLog = ref<ActivityItem[]>([])

// Service Settings Modal
const showSettingsModal = ref(false)
const selectedService = ref<any>(null)
const activeSettingsTab = ref('import')
const loadingServicePreferences = ref(false)
const savingServicePreferences = ref(false)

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
  loadingServicePreferences.value = true

  // SyncRun: reconciliar corridas vivas y traer el historial reciente de las
  // cuentas de este servicio (issue #65).
  void reconcileLiveRunsWithBackend(service.accounts || [])
  void refreshRunHistoryForAccounts(service.accounts || [])
  
  try {
    const prefs = await accountsApi.getServiceImportPreferences(service.id)
    servicePreferencesData.service_name = prefs.service_name || service.id
    servicePreferencesData.favorite_tracks = prefs.favorite_tracks
    servicePreferencesData.favorite_albums = prefs.favorite_albums
    servicePreferencesData.favorite_artists = prefs.favorite_artists
    servicePreferencesData.playlists = prefs.playlists
    servicePreferencesData.purchases = prefs.purchases
    servicePreferencesData.library_history = prefs.library_history
    servicePreferencesData.include_appearances = prefs.include_appearances
  } catch (e) {
    console.error('Failed to load service import preferences:', e)
  } finally {
    loadingServicePreferences.value = false
  }
}

async function saveServicePreferences() {
  if (!selectedService.value) return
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
async function handleLocalSyncCompleted(report: { imported: number; errors: string[] }) {
  if (report.errors.length > 0) {
    toast.error(report.errors[0])
    return
  }
  toast.success(`Local library updated: ${report.imported} tracks imported`)
  await loadLibraryPaths()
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
      
      // Add to library paths
      const newPath = {
        id: Date.now(),
        path,
        tracks: count.toLocaleString(),
        status: 'healthy' as const,
        lastScan: 'Just now',
      }
      libraryPaths.value.push(newPath)
      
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
        time: 'Just now',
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
      pathEntry.tracks = result.data.total_files.toLocaleString()
      pathEntry.status = 'healthy'
      pathEntry.lastScan = 'Just now'
      globalTasks.completeTask(taskId, true)
      showToast(`Rescanned: ${result.data.total_files} files`, 'success')
      activityLog.value.unshift({
        id: Date.now(),
        time: 'Just now',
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
        time: 'Just now',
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
function removePath(pathEntry: LibraryPathEntry) {
  const index = libraryPaths.value.findIndex(p => p.id === pathEntry.id)
  if (index !== -1) {
    libraryPaths.value.splice(index, 1)
    // FE-6: if the path had an auto-rescan watcher, stop it.
    libraryApi.stopLibraryWatcher(pathEntry.path).catch(() => {})
    showToast('Library path removed', 'info')
  }
}

// Initialize
onMounted(async () => {
  await fetchData()
  await loadLibraryPaths()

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
        time: 'Just now',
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
        time: 'Just now',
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
        time: 'Just now',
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
      const sName = payload.service.charAt(0).toUpperCase() + payload.service.slice(1)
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
.custom-scrollbar::-webkit-scrollbar {
  width: 8px;
  height: 8px;
}

.custom-scrollbar::-webkit-scrollbar-track {
  background: transparent;
}

.custom-scrollbar::-webkit-scrollbar-thumb {
  background: rgba(128, 128, 128, 0.3);
  border-radius: 4px;
}

.custom-scrollbar::-webkit-scrollbar-thumb:hover {
  background: rgba(128, 128, 128, 0.5);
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
