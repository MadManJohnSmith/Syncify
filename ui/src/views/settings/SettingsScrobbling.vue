<template>
  <div class="space-y-6 animate-in fade-in duration-300" data-testid="settings-scrobbling">
    <p class="text-sm text-ink-2">
      Send completed plays and now-playing updates to your listening history services.
      Credentials and tokens are stored encrypted and only shown masked here.
    </p>

    <div
      v-if="loadError"
      role="alert"
      class="rounded-xl border border-error/30 bg-error/10 p-4 flex items-center justify-between gap-3"
      data-testid="scrobbling-load-error"
    >
      <p class="text-sm text-error">{{ loadError }}</p>
      <button type="button" class="btn btn--secondary btn--compact shrink-0" @click="loadAll">
        Retry
      </button>
    </div>

    <div v-if="isLoading" class="flex items-center gap-2 text-ink-2 py-4" data-testid="scrobbling-loading">
      <span class="material-symbols-outlined animate-spin text-[18px]" aria-hidden="true">progress_activity</span>
      <span class="text-sm">Loading scrobbling status…</span>
    </div>

    <template v-else-if="status">
      <!-- Last.fm Provider Card -->
      <section
        class="rounded-xl border border-line bg-surface p-4 space-y-4"
        data-testid="scrobbling-lastfm-card"
      >
        <div class="flex flex-wrap items-start justify-between gap-3 pb-3 border-b border-line">
          <div class="min-w-0">
            <h3 class="text-base font-semibold text-ink">Last.fm</h3>
            <p class="text-xs text-ink-2 mt-1">
              Scrobble playback history using your Last.fm API credentials and browser authorization.
            </p>
          </div>
          <div class="flex flex-wrap items-center gap-2 shrink-0">
            <span
              v-if="status.lastfm.pendingCount > 0"
              class="text-xs font-medium px-2 py-1 rounded-full bg-warn/10 text-warn border border-warn/30"
              data-testid="lastfm-pending-badge"
            >
              {{ formatPendingCount(status.lastfm.pendingCount) }}
            </span>
            <span
              class="text-xs font-medium px-2 py-1 rounded-full"
              :class="status.lastfm.sessionConfigured
                ? 'bg-ok/10 text-ok border border-ok/20'
                : 'bg-elevated text-ink-2'"
              data-testid="lastfm-connection-badge"
            >
              {{ lastfmConnectionLabel }}
            </span>
          </div>
        </div>

        <!-- Inline Auth Paused Alert -->
        <div
          v-if="status.lastfm.authPaused"
          role="alert"
          class="rounded-lg border border-warn/30 bg-warn/10 p-3 flex flex-col sm:flex-row sm:items-center justify-between gap-3"
          data-testid="lastfm-auth-paused-banner"
        >
          <div class="flex items-start gap-2 min-w-0">
            <span class="material-symbols-outlined text-[18px] text-warn shrink-0" aria-hidden="true">warning</span>
            <div class="min-w-0 text-xs text-ink">
              <p class="font-medium">Last.fm authorization is paused</p>
              <p class="text-ink-2 mt-1">
                Retries are paused because Last.fm rejected or revoked the session.
                <template v-if="status.lastfm.pendingCount > 0">
                  {{ formatPendingCount(status.lastfm.pendingCount) }} will flush automatically after you reconnect.
                </template>
              </p>
            </div>
          </div>
          <button
            type="button"
            class="btn btn--secondary btn--compact shrink-0"
            :disabled="busy.lastfm !== undefined"
            data-testid="lastfm-reconnect-btn"
            @click="handleReconnectLastfm"
          >
            Reconnect
          </button>
        </div>

        <BaseToggle
          title="Enable Last.fm scrobbling"
          subtitle="Submit played tracks and now-playing updates to your Last.fm profile"
          :checked="status.lastfm.enabled"
          :disabled="!status.lastfm.sessionConfigured || busy.lastfm !== undefined"
          test-id="lastfm-enable-toggle"
          @click="handleToggleProvider('lastfm')"
        />

        <!-- API Key & Secret -->
        <div class="grid grid-cols-1 md:grid-cols-2 gap-4 pt-2 border-t border-line">
          <div class="space-y-2">
            <div class="flex items-center justify-between gap-2">
              <label :for="lastfmApiKeyInputId" class="text-xs font-medium text-ink">
                API Key
              </label>
              <span class="text-xs text-ink-2" data-testid="lastfm-api-key-status">
                {{ lastfmApiKeyStatusLabel }}
              </span>
            </div>
            <div class="flex gap-2">
              <input
                :id="lastfmApiKeyInputId"
                ref="lastfmApiKeyInputRef"
                v-model="lastfmApiKeyDraft"
                type="password"
                autocomplete="off"
                spellcheck="false"
                :aria-invalid="lastfmApiKeyField.ariaInvalid.value"
                :aria-describedby="lastfmApiKeyField.describedBy.value"
                :placeholder="status.lastfm.apiKeyConfigured ? 'Enter new API key to replace' : 'Paste Last.fm API key'"
                data-testid="lastfm-api-key-input"
                class="flex-1 min-w-0 min-h-8 px-3 py-2 bg-shell border border-line rounded-lg text-ink text-sm placeholder:text-ink-2"
                @keyup.enter="handleSaveLastfmApiKey"
              />
              <button
                type="button"
                class="btn btn--secondary btn--compact shrink-0"
                :disabled="!lastfmApiKeyDraft.trim() || busy.lastfm !== undefined"
                data-testid="lastfm-api-key-save"
                @click="handleSaveLastfmApiKey"
              >
                Save
              </button>
            </div>
          </div>

          <div class="space-y-2">
            <div class="flex items-center justify-between gap-2">
              <label :for="lastfmApiSecretInputId" class="text-xs font-medium text-ink">
                API Secret
              </label>
              <span class="text-xs text-ink-2" data-testid="lastfm-api-secret-status">
                {{ lastfmApiSecretStatusLabel }}
              </span>
            </div>
            <div class="flex gap-2">
              <input
                :id="lastfmApiSecretInputId"
                ref="lastfmApiSecretInputRef"
                v-model="lastfmApiSecretDraft"
                type="password"
                autocomplete="off"
                spellcheck="false"
                :aria-invalid="lastfmApiSecretField.ariaInvalid.value"
                :aria-describedby="lastfmApiSecretField.describedBy.value"
                :placeholder="status.lastfm.apiSecretConfigured ? 'Enter new API secret to replace' : 'Paste Last.fm API secret'"
                data-testid="lastfm-api-secret-input"
                class="flex-1 min-w-0 min-h-8 px-3 py-2 bg-shell border border-line rounded-lg text-ink text-sm placeholder:text-ink-2"
                @keyup.enter="handleSaveLastfmApiSecret"
              />
              <button
                type="button"
                class="btn btn--secondary btn--compact shrink-0"
                :disabled="!lastfmApiSecretDraft.trim() || busy.lastfm !== undefined"
                data-testid="lastfm-api-secret-save"
                @click="handleSaveLastfmApiSecret"
              >
                Save
              </button>
            </div>
          </div>
        </div>

        <!-- Two-step OAuth confirmation -->
        <div
          v-if="lastfmPendingAuth"
          class="rounded-lg border border-accent/30 bg-accent-soft p-3 space-y-3"
          data-testid="lastfm-auth-confirm"
        >
          <p class="text-xs text-ink">
            Approve Syncify in your browser, then click Complete Connection to finish signing in to Last.fm.
          </p>
          <div class="flex flex-wrap items-center gap-2">
            <button
              type="button"
              class="btn btn--primary btn--compact"
              :disabled="busy.lastfm !== undefined"
              data-testid="lastfm-complete-auth-btn"
              @click="handleCompleteLastfmAuth"
            >
              Complete Connection
            </button>
            <button
              type="button"
              class="btn btn--secondary btn--compact"
              :disabled="busy.lastfm !== undefined"
              data-testid="lastfm-reopen-auth-btn"
              @click="reopenLastfmAuthUrl"
            >
              Open Authorization Page
            </button>
            <button
              type="button"
              class="btn btn--secondary btn--compact"
              :disabled="busy.lastfm !== undefined"
              data-testid="lastfm-cancel-auth-btn"
              @click="lastfmPendingAuth = null"
            >
              Cancel
            </button>
          </div>
        </div>

        <!-- Last.fm Account Actions -->
        <div class="flex flex-wrap items-center justify-between gap-3 pt-2 border-t border-line">
          <div class="flex flex-wrap items-center gap-2">
            <button
              v-if="!lastfmPendingAuth"
              type="button"
              class="btn btn--primary btn--compact"
              :disabled="!canStartLastfmAuth || busy.lastfm !== undefined"
              data-testid="lastfm-connect-btn"
              @click="handleStartLastfmAuth"
            >
              {{ status.lastfm.sessionConfigured ? 'Reconnect Last.fm' : 'Connect Last.fm' }}
            </button>
            <button
              v-if="status.lastfm.sessionConfigured"
              type="button"
              class="btn btn--secondary btn--compact"
              :disabled="busy.lastfm !== undefined"
              data-testid="lastfm-disconnect-btn"
              @click="handleDisconnectLastfm"
            >
              Disconnect
            </button>
          </div>
          <p v-if="!canStartLastfmAuth" class="text-xs text-ink-2">
            Save both API Key and API Secret before connecting.
          </p>
        </div>

        <!-- Last.fm Queue Controls -->
        <div
          v-if="status.lastfm.pendingCount > 0"
          class="rounded-lg border border-line bg-shell p-3 flex flex-col sm:flex-row sm:items-center justify-between gap-3"
          data-testid="lastfm-queue-controls"
        >
          <div class="text-xs text-ink-2">
            <span class="font-medium text-ink">{{ formatPendingCount(status.lastfm.pendingCount) }}</span>
            waiting in the offline Last.fm queue.
          </div>
          <div class="flex items-center gap-2 shrink-0">
            <button
              type="button"
              class="btn btn--secondary btn--compact"
              :disabled="status.lastfm.authPaused || !status.lastfm.sessionConfigured || busy.lastfm !== undefined"
              data-testid="lastfm-retry-queue-btn"
              @click="handleRetryQueue('lastfm')"
            >
              Retry Now
            </button>
            <button
              type="button"
              class="btn btn--danger btn--compact"
              :disabled="busy.lastfm !== undefined"
              data-testid="lastfm-clear-queue-btn"
              @click="handleClearQueue('lastfm')"
            >
              Clear Queue
            </button>
          </div>
        </div>

        <div aria-live="assertive" aria-atomic="true">
          <p
            v-if="errors.lastfm"
            :id="lastfmErrorId"
            role="alert"
            class="text-sm text-error"
            data-testid="lastfm-error"
          >
            {{ errors.lastfm }}
          </p>
        </div>
      </section>

      <!-- ListenBrainz Provider Card -->
      <section
        class="rounded-xl border border-line bg-surface p-4 space-y-4"
        data-testid="scrobbling-listenbrainz-card"
      >
        <div class="flex flex-wrap items-start justify-between gap-3 pb-3 border-b border-line">
          <div class="min-w-0">
            <h3 class="text-base font-semibold text-ink">ListenBrainz</h3>
            <p class="text-xs text-ink-2 mt-1">
              Scrobble listens to ListenBrainz using your personal user token.
            </p>
          </div>
          <div class="flex flex-wrap items-center gap-2 shrink-0">
            <span
              v-if="status.listenbrainz.pendingCount > 0"
              class="text-xs font-medium px-2 py-1 rounded-full bg-warn/10 text-warn border border-warn/30"
              data-testid="listenbrainz-pending-badge"
            >
              {{ formatPendingCount(status.listenbrainz.pendingCount) }}
            </span>
            <span
              class="text-xs font-medium px-2 py-1 rounded-full"
              :class="status.listenbrainz.tokenConfigured
                ? 'bg-ok/10 text-ok border border-ok/20'
                : 'bg-elevated text-ink-2'"
              data-testid="listenbrainz-connection-badge"
            >
              {{ listenbrainzConnectionLabel }}
            </span>
          </div>
        </div>

        <!-- Inline Auth Paused Alert -->
        <div
          v-if="status.listenbrainz.authPaused"
          role="alert"
          class="rounded-lg border border-warn/30 bg-warn/10 p-3 flex flex-col sm:flex-row sm:items-center justify-between gap-3"
          data-testid="listenbrainz-auth-paused-banner"
        >
          <div class="flex items-start gap-2 min-w-0">
            <span class="material-symbols-outlined text-[18px] text-warn shrink-0" aria-hidden="true">warning</span>
            <div class="min-w-0 text-xs text-ink">
              <p class="font-medium">ListenBrainz authorization is paused</p>
              <p class="text-ink-2 mt-1">
                Retries are paused because ListenBrainz rejected your user token.
                <template v-if="status.listenbrainz.pendingCount > 0">
                  {{ formatPendingCount(status.listenbrainz.pendingCount) }} will flush automatically after you save a valid token.
                </template>
              </p>
            </div>
          </div>
          <button
            type="button"
            class="btn btn--secondary btn--compact shrink-0"
            :disabled="busy.listenbrainz !== undefined"
            data-testid="listenbrainz-reconnect-btn"
            @click="focusListenBrainzTokenInput"
          >
            Reconnect
          </button>
        </div>

        <BaseToggle
          title="Enable ListenBrainz scrobbling"
          subtitle="Submit played tracks and playing-now updates to ListenBrainz"
          :checked="status.listenbrainz.enabled"
          :disabled="!status.listenbrainz.tokenConfigured || busy.listenbrainz !== undefined"
          test-id="listenbrainz-enable-toggle"
          @click="handleToggleProvider('listenbrainz')"
        />

        <!-- ListenBrainz Token Form -->
        <div class="space-y-2 pt-2 border-t border-line">
          <div class="flex items-center justify-between gap-2">
            <label :for="listenbrainzTokenInputId" class="text-xs font-medium text-ink">
              User Token
            </label>
            <span class="text-xs text-ink-2" data-testid="listenbrainz-token-status">
              {{ listenbrainzTokenStatusLabel }}
            </span>
          </div>
          <div class="flex flex-col sm:flex-row gap-2">
            <input
              :id="listenbrainzTokenInputId"
              ref="listenbrainzTokenInputRef"
              v-model="listenbrainzTokenDraft"
              type="password"
              autocomplete="off"
              spellcheck="false"
              :aria-invalid="listenbrainzTokenField.ariaInvalid.value"
              :aria-describedby="listenbrainzTokenField.describedBy.value"
              :placeholder="status.listenbrainz.tokenConfigured ? 'Paste a new token to replace' : 'Paste ListenBrainz user token'"
              data-testid="listenbrainz-token-input"
              class="flex-1 min-w-0 min-h-8 px-3 py-2 bg-shell border border-line rounded-lg text-ink text-sm placeholder:text-ink-2"
              @keyup.enter="handleValidateListenBrainz"
            />
            <button
              type="button"
              class="btn btn--primary btn--compact shrink-0"
              :disabled="!listenbrainzTokenDraft.trim() || busy.listenbrainz !== undefined"
              data-testid="listenbrainz-connect-btn"
              @click="handleValidateListenBrainz"
            >
              Validate and Connect
            </button>
            <button
              v-if="status.listenbrainz.tokenConfigured"
              type="button"
              class="btn btn--secondary btn--compact shrink-0"
              :disabled="busy.listenbrainz !== undefined"
              data-testid="listenbrainz-disconnect-btn"
              @click="handleDisconnectListenBrainz"
            >
              Disconnect
            </button>
          </div>
        </div>

        <!-- ListenBrainz Queue Controls -->
        <div
          v-if="status.listenbrainz.pendingCount > 0"
          class="rounded-lg border border-line bg-shell p-3 flex flex-col sm:flex-row sm:items-center justify-between gap-3"
          data-testid="listenbrainz-queue-controls"
        >
          <div class="text-xs text-ink-2">
            <span class="font-medium text-ink">{{ formatPendingCount(status.listenbrainz.pendingCount) }}</span>
            waiting in the offline ListenBrainz queue.
          </div>
          <div class="flex items-center gap-2 shrink-0">
            <button
              type="button"
              class="btn btn--secondary btn--compact"
              :disabled="status.listenbrainz.authPaused || !status.listenbrainz.tokenConfigured || busy.listenbrainz !== undefined"
              data-testid="listenbrainz-retry-queue-btn"
              @click="handleRetryQueue('listenbrainz')"
            >
              Retry Now
            </button>
            <button
              type="button"
              class="btn btn--danger btn--compact"
              :disabled="busy.listenbrainz !== undefined"
              data-testid="listenbrainz-clear-queue-btn"
              @click="handleClearQueue('listenbrainz')"
            >
              Clear Queue
            </button>
          </div>
        </div>

        <div aria-live="assertive" aria-atomic="true">
          <p
            v-if="errors.listenbrainz"
            :id="listenbrainzErrorId"
            role="alert"
            class="text-sm text-error"
            data-testid="listenbrainz-error"
          >
            {{ errors.listenbrainz }}
          </p>
        </div>
      </section>
    </template>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, reactive, ref, watch } from 'vue'
import BaseToggle from '@/components/settings/BaseToggle.vue'
import {
  clearScrobbleQueue,
  completeLastfmAuth,
  disconnectLastfm,
  disconnectListenBrainz,
  getLastfmApiKeyStatus,
  getScrobbleStatus,
  retryScrobbleQueue,
  setLastfmApiKey,
  setLastfmApiSecret,
  setScrobbleEnabled,
  startLastfmAuth,
  validateAndSaveListenBrainzToken,
  type LastfmAuthStart,
  type LastfmKeyStatus,
  type ScrobbleStatus,
} from '@/api/settings'
import { formatActionError } from '@/composables/useActionError'
import { useFieldError } from '@/composables/useFieldError'
import { confirmDestructive, useToast } from '@/composables/useToast'
import { nextFormId } from '@/utils/formId'
import { openExternal } from '@/utils/openExternal'

type ScrobbleProviderId = 'lastfm' | 'listenbrainz'

const toast = useToast()

const lastfmApiKeyInputId = nextFormId('scrobble-lastfm-api-key')
const lastfmApiSecretInputId = nextFormId('scrobble-lastfm-api-secret')
const listenbrainzTokenInputId = nextFormId('scrobble-listenbrainz-token')
const lastfmErrorId = nextFormId('scrobble-lastfm-error')
const listenbrainzErrorId = nextFormId('scrobble-listenbrainz-error')

const lastfmApiKeyInputRef = ref<HTMLInputElement | null>(null)
const lastfmApiSecretInputRef = ref<HTMLInputElement | null>(null)
const listenbrainzTokenInputRef = ref<HTMLInputElement | null>(null)

const isLoading = ref(true)
const loadError = ref<string | null>(null)
const status = ref<ScrobbleStatus | null>(null)
const lastfmKeyStatus = ref<LastfmKeyStatus | null>(null)

const lastfmApiKeyDraft = ref('')
const lastfmApiSecretDraft = ref('')
const listenbrainzTokenDraft = ref('')
const lastfmPendingAuth = ref<LastfmAuthStart | null>(null)

const busy = reactive<Record<ScrobbleProviderId, string | undefined>>({
  lastfm: undefined,
  listenbrainz: undefined,
})

const errors = reactive<Record<ScrobbleProviderId, string | null>>({
  lastfm: null,
  listenbrainz: null,
})
const lastfmInvalidTarget = ref<'apiKey' | 'apiSecret' | 'both' | null>(null)
const listenbrainzTokenInvalid = ref(false)

watch(() => errors.lastfm, (value) => {
  if (!value) lastfmInvalidTarget.value = null
})
watch(() => errors.listenbrainz, (value) => {
  if (!value) listenbrainzTokenInvalid.value = false
})

const lastfmApiKeyField = useFieldError({
  errorId: lastfmErrorId,
  error: () => Boolean(errors.lastfm) && (lastfmInvalidTarget.value === 'apiKey' || lastfmInvalidTarget.value === 'both'),
})
const lastfmApiSecretField = useFieldError({
  errorId: lastfmErrorId,
  error: () => Boolean(errors.lastfm) && (lastfmInvalidTarget.value === 'apiSecret' || lastfmInvalidTarget.value === 'both'),
})
const listenbrainzTokenField = useFieldError({
  errorId: listenbrainzErrorId,
  error: () => Boolean(errors.listenbrainz) && listenbrainzTokenInvalid.value,
})

const canStartLastfmAuth = computed(
  () => Boolean(status.value?.lastfm.apiKeyConfigured && status.value?.lastfm.apiSecretConfigured),
)

const lastfmConnectionLabel = computed(() => {
  const lfm = status.value?.lastfm
  if (!lfm?.sessionConfigured) return 'Not connected'
  return lfm.username ? `Connected · @${lfm.username}` : 'Connected'
})

const listenbrainzConnectionLabel = computed(() => {
  const lb = status.value?.listenbrainz
  if (!lb?.tokenConfigured) return 'Not connected'
  return lb.username ? `Connected · @${lb.username}` : 'Connected'
})

const lastfmApiKeyStatusLabel = computed(() => {
  const lfm = status.value?.lastfm
  if (!lfm?.apiKeyConfigured) return 'Not configured'
  const masked = lfm.apiKeyMasked ?? lastfmKeyStatus.value?.masked ?? '••••'
  if (lastfmKeyStatus.value?.source === 'env') return `From environment · ${masked}`
  return `Saved · ${masked}`
})

const lastfmApiSecretStatusLabel = computed(() => {
  const lfm = status.value?.lastfm
  if (!lfm?.apiSecretConfigured) return 'Not configured'
  return `Saved · ${lfm.apiSecretMasked ?? '••••'}`
})

const listenbrainzTokenStatusLabel = computed(() => {
  const lb = status.value?.listenbrainz
  if (!lb?.tokenConfigured) return 'Not configured'
  return `Saved · ${lb.tokenMasked ?? '••••'}`
})

function formatPendingCount(count: number): string {
  return count === 1 ? '1 pending scrobble' : `${count} pending scrobbles`
}

async function loadAll() {
  isLoading.value = true
  loadError.value = null
  try {
    const [scrobbleState, keyState] = await Promise.all([
      getScrobbleStatus(),
      getLastfmApiKeyStatus().catch(() => null),
    ])
    status.value = scrobbleState
    lastfmKeyStatus.value = keyState
  } catch (err) {
    loadError.value = formatActionError(err) || 'Failed to load scrobbling status.'
  } finally {
    isLoading.value = false
  }
}

async function refreshLastfmState() {
  const [scrobbleState, keyState] = await Promise.all([
    getScrobbleStatus(),
    getLastfmApiKeyStatus().catch(() => null),
  ])
  status.value = scrobbleState
  lastfmKeyStatus.value = keyState
}

async function handleSaveLastfmApiKey() {
  const value = lastfmApiKeyDraft.value.trim()
  if (!value) return
  busy.lastfm = 'save-key'
  errors.lastfm = null
  try {
    await setLastfmApiKey(value)
    lastfmApiKeyDraft.value = ''
    await refreshLastfmState()
  } catch (err) {
    lastfmInvalidTarget.value = 'apiKey'
    errors.lastfm = formatActionError(err)
  } finally {
    busy.lastfm = undefined
  }
}

async function handleSaveLastfmApiSecret() {
  const value = lastfmApiSecretDraft.value.trim()
  if (!value) return
  busy.lastfm = 'save-secret'
  errors.lastfm = null
  try {
    await setLastfmApiSecret(value)
    lastfmApiSecretDraft.value = ''
    status.value = await getScrobbleStatus()
  } catch (err) {
    lastfmInvalidTarget.value = 'apiSecret'
    errors.lastfm = formatActionError(err)
  } finally {
    busy.lastfm = undefined
  }
}

async function handleStartLastfmAuth() {
  busy.lastfm = 'start-auth'
  errors.lastfm = null
  try {
    const started = await startLastfmAuth()
    lastfmPendingAuth.value = started
    await openExternal(started.authUrl).catch(() => {
      // Browser launch can fail in restricted environments; user can retry via button.
    })
  } catch (err) {
    lastfmInvalidTarget.value = 'both'
    errors.lastfm = formatActionError(err)
  } finally {
    busy.lastfm = undefined
  }
}

async function reopenLastfmAuthUrl() {
  if (!lastfmPendingAuth.value) return
  errors.lastfm = null
  try {
    await openExternal(lastfmPendingAuth.value.authUrl)
  } catch (err) {
    errors.lastfm = formatActionError(err)
  }
}

async function handleCompleteLastfmAuth() {
  if (!lastfmPendingAuth.value) return
  busy.lastfm = 'complete-auth'
  errors.lastfm = null
  try {
    const updated = await completeLastfmAuth(lastfmPendingAuth.value.token)
    status.value = updated
    lastfmPendingAuth.value = null
    toast.success(
      'Last.fm Connected',
      updated.lastfm.username
        ? `Connected as @${updated.lastfm.username}.`
        : 'Last.fm scrobbling is now enabled.',
    )
  } catch (err) {
    errors.lastfm = formatActionError(err)
  } finally {
    busy.lastfm = undefined
  }
}

async function handleReconnectLastfm() {
  if (!status.value?.lastfm.apiKeyConfigured) {
    lastfmApiKeyInputRef.value?.focus()
    return
  }
  if (!status.value?.lastfm.apiSecretConfigured) {
    lastfmApiSecretInputRef.value?.focus()
    return
  }
  await handleStartLastfmAuth()
}

async function handleDisconnectLastfm() {
  busy.lastfm = 'disconnect'
  errors.lastfm = null
  try {
    status.value = await disconnectLastfm()
    lastfmPendingAuth.value = null
  } catch (err) {
    errors.lastfm = formatActionError(err)
  } finally {
    busy.lastfm = undefined
  }
}

async function handleValidateListenBrainz() {
  const token = listenbrainzTokenDraft.value.trim()
  if (!token) return
  busy.listenbrainz = 'connect'
  errors.listenbrainz = null
  try {
    const updated = await validateAndSaveListenBrainzToken(token)
    status.value = updated
    listenbrainzTokenDraft.value = ''
    toast.success(
      'ListenBrainz Connected',
      updated.listenbrainz.username
        ? `Connected as @${updated.listenbrainz.username}.`
        : 'ListenBrainz scrobbling is now enabled.',
    )
  } catch (err) {
    listenbrainzTokenInvalid.value = true
    errors.listenbrainz = formatActionError(err)
  } finally {
    busy.listenbrainz = undefined
  }
}

function focusListenBrainzTokenInput() {
  listenbrainzTokenInputRef.value?.focus()
}

async function handleDisconnectListenBrainz() {
  busy.listenbrainz = 'disconnect'
  errors.listenbrainz = null
  try {
    status.value = await disconnectListenBrainz()
    listenbrainzTokenDraft.value = ''
  } catch (err) {
    errors.listenbrainz = formatActionError(err)
  } finally {
    busy.listenbrainz = undefined
  }
}

async function handleToggleProvider(provider: ScrobbleProviderId) {
  if (!status.value) return
  const current = provider === 'lastfm' ? status.value.lastfm.enabled : status.value.listenbrainz.enabled
  busy[provider] = 'toggle'
  errors[provider] = null
  try {
    status.value = await setScrobbleEnabled(provider, !current)
  } catch (err) {
    errors[provider] = formatActionError(err)
  } finally {
    busy[provider] = undefined
  }
}

async function handleRetryQueue(provider: ScrobbleProviderId) {
  busy[provider] = 'retry'
  errors[provider] = null
  try {
    status.value = await retryScrobbleQueue(provider)
  } catch (err) {
    errors[provider] = formatActionError(err)
  } finally {
    busy[provider] = undefined
  }
}

async function handleClearQueue(provider: ScrobbleProviderId) {
  const providerName = provider === 'lastfm' ? 'Last.fm' : 'ListenBrainz'
  const count = provider === 'lastfm'
    ? (status.value?.lastfm.pendingCount ?? 0)
    : (status.value?.listenbrainz.pendingCount ?? 0)
  const confirmed = await confirmDestructive(
    `Clear ${formatPendingCount(count)} queued for ${providerName}? Removed offline listens cannot be recovered.`,
    {
      title: `Clear ${providerName} Queue`,
      confirmLabel: 'Clear queue',
    },
  )
  if (confirmed !== true) return

  busy[provider] = 'clear'
  errors[provider] = null
  try {
    status.value = await clearScrobbleQueue(provider)
  } catch (err) {
    errors[provider] = formatActionError(err)
  } finally {
    busy[provider] = undefined
  }
}

onMounted(() => {
  void loadAll()
})
</script>
