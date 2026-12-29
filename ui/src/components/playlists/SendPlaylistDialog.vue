<script setup lang="ts">
/**
 * Envía una playlist a una cuenta de Spotify, Qobuz o Tidal (#888).
 *
 * Elegir la cuenta solo prepara una vista previa. Se escribe en el servicio al
 * pulsar «Send», que pide antes marcar la casilla con el nombre de la cuenta.
 */
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import BaseModal from '@/components/ui/BaseModal.vue'
import AppBadge from '@/components/ui/AppBadge.vue'
import AppIcon from '@/components/ui/AppIcon.vue'
import EmptyState from '@/components/ui/EmptyState.vue'
import ErrorMessage from '@/components/ui/ErrorMessage.vue'
import ProgressBar from '@/components/ui/ProgressBar.vue'
import ServiceLogo from '@/components/ui/ServiceLogo.vue'
import ShellBanner from '@/components/ui/ShellBanner.vue'
import SkeletonRows from '@/components/ui/SkeletonRows.vue'
import { ICONS } from '@/design/icons'
import { playlistsApi } from '@/api/playlists'
import { useCopy } from '@/composables/useCopy'
import { TauriEvents, useEventBus } from '@/composables/useEventBus'
import { displayPlaylistName, formatPlaylistServiceName } from '@/utils/playlistCatalog'
import { parseSqliteUtc } from '@/utils/statusTelemetry'
import type {
  PlaylistSendAccount,
  PlaylistSendPreview,
  PlaylistSendProgress,
  PlaylistSendResult,
  PlaylistSendTrack,
} from '@/api/types'

const props = defineProps<{
  open: boolean
  playlistId: number | null
  playlistName: string
  /** Cuenta que se revisa al abrir, sin pasar por la lista. */
  accountId?: number | null
}>()

const emit = defineEmits<{
  close: []
  /** Hubo escritura en la cuenta, completa o a medias. */
  sent: [result: PlaylistSendResult]
  'open-accounts': []
}>()

type Step = 'accounts' | 'preparing' | 'preview' | 'sending' | 'result'

const step = ref<Step>('accounts')
const accounts = ref<PlaylistSendAccount[]>([])
const loadingAccounts = ref(false)
const accountsError = ref('')
const account = ref<PlaylistSendAccount | null>(null)
const progress = ref<{ done: number; total: number } | null>(null)
const preview = ref<PlaylistSendPreview | null>(null)
const previewError = ref('')
const confirmed = ref(false)
const result = ref<PlaylistSendResult | null>(null)
const sendError = ref('')
/** Descarta respuestas de una apertura o de una cuenta anterior. */
let seq = 0

const { copied: listCopied, copy: copyList } = useCopy()
const eventBus = useEventBus()
void eventBus.on<PlaylistSendProgress>(TauriEvents.PLAYLIST_SEND_PROGRESS, (payload) => {
  if (step.value !== 'preparing') return
  if (payload.playlist_id !== props.playlistId || payload.account_id !== account.value?.account_id) return
  progress.value = { done: payload.done, total: payload.total }
})

const serviceName = computed(() => (account.value ? formatPlaylistServiceName(account.value.service_name) : ''))
const destination = computed(() => (account.value ? `${serviceName.value} · ${account.value.account_label}` : ''))
const progressPercent = computed(() =>
  progress.value?.total ? (progress.value.done / progress.value.total) * 100 : 0,
)
const busySending = computed(() => step.value === 'sending')
const anyBlocked = computed(() => accounts.value.some(item => item.blocked_reason))

const subtitle = computed(() => {
  if (step.value === 'accounts') return `Choose where to send “${displayPlaylistName(props.playlistName)}”. You will see a preview first.`
  if (step.value === 'preparing') return `Preparing the preview for ${destination.value}. Nothing is sent yet.`
  if (step.value === 'preview') return previewError.value ? destination.value : `Preview for ${destination.value}. Nothing has been sent yet.`
  return destination.value
})

/** Título de la vista previa: qué pasará en la cuenta si se confirma. */
const outcome = computed(() => {
  const plan = preview.value
  if (!plan) return ''
  const localLabel = displayPlaylistName(plan.playlist_name)
  const remoteLabel = displayPlaylistName(plan.remote_name ?? plan.playlist_name)
  if (plan.creates_playlist && plan.to_add_count) {
    return `A new private playlist, “${localLabel}”, will be created with ${tracks(plan.to_add_count)}.`
  }
  const name = `“${remoteLabel}”`
  if (plan.to_add_count && plan.renames_playlist) {
    return `${name} will be renamed to “${localLabel}” and get ${tracks(plan.to_add_count)} more.`
  }
  if (plan.to_add_count) return `${name} will get ${tracks(plan.to_add_count)} more.`
  if (plan.renames_playlist) return `${name} will be renamed to “${localLabel}”.`
  if (plan.unmatched_count) return `Nothing to send: the missing tracks aren't available on ${serviceName.value}.`
  return plan.creates_playlist
    ? 'This playlist has no tracks to send.'
    : `${name} already has everything. There is nothing to send.`
})

const failedLookups = computed(() => preview.value?.unmatched.filter(track => track.error).length ?? 0)

/** El servicio acepta la petición y a veces omite pistas: se compara el total. */
const skippedByService = computed(() => {
  const sent = result.value
  if (!sent || sent.error || sent.remote_total === null) return 0
  return Math.max(0, sent.expected_total - sent.remote_total)
})

const everythingArrived = computed(() => {
  const sent = result.value
  return !!sent && sent.added >= sent.requested && (sent.requested > 0 || sent.renamed)
})

const resultTitle = computed(() => {
  const sent = result.value
  if (!sent) return ''
  if (sent.created) return `Created on ${serviceName.value} with ${tracks(sent.added)}.`
  if (sent.added) return `${tracks(sent.added)} added on ${serviceName.value}.`
  return `Renamed on ${serviceName.value}.`
})

function tracks(count: number): string {
  return `${count.toLocaleString()} ${count === 1 ? 'track' : 'tracks'}`
}

function trackLabel(track: PlaylistSendTrack): string {
  return track.artist ? `${track.title} — ${track.artist}` : track.title
}

function lastSent(item: PlaylistSendAccount): string {
  if (!item.last_sent_at) return ''
  return parseSqliteUtc(item.last_sent_at)?.toLocaleString() ?? ''
}

function copyUnmatched() {
  const plan = preview.value
  if (!plan) return
  const lines = plan.unmatched
    .map(track => track.error ? `${trackLabel(track)} (${track.error})` : trackLabel(track))
  const rest = plan.unmatched_count - plan.unmatched.length
  if (rest > 0) lines.push(`…and ${rest.toLocaleString()} more`)
  void copyList(lines.join('\n'))
}

function reset() {
  seq += 1
  step.value = 'accounts'
  account.value = null
  progress.value = null
  preview.value = null
  previewError.value = ''
  confirmed.value = false
  result.value = null
  sendError.value = ''
}

async function loadAccounts(presetId: number | null = null) {
  if (props.playlistId === null) return
  const current = seq
  loadingAccounts.value = true
  accountsError.value = ''
  try {
    const list = await playlistsApi.listPlaylistSendAccounts(props.playlistId)
    if (current !== seq) return
    accounts.value = list
    const preset = list.find(item => item.account_id === presetId)
    if (preset && !preset.blocked_reason) void prepare(preset)
  } catch (error) {
    if (current === seq) accountsError.value = String(error)
  } finally {
    if (current === seq) loadingAccounts.value = false
  }
}

async function prepare(target: PlaylistSendAccount) {
  if (props.playlistId === null || target.blocked_reason) return
  const current = ++seq
  loadingAccounts.value = false
  account.value = target
  step.value = 'preparing'
  progress.value = null
  preview.value = null
  previewError.value = ''
  confirmed.value = false
  try {
    const plan = await playlistsApi.previewPlaylistSend(props.playlistId, target.account_id)
    if (current !== seq) return
    preview.value = plan
  } catch (error) {
    if (current !== seq) return
    previewError.value = String(error)
  }
  step.value = 'preview'
}

function discardPreview() {
  if (step.value !== 'preparing' && !preview.value) return Promise.resolve()
  return playlistsApi.cancelPlaylistSendPreview().catch(error => console.error('Failed to cancel the preview', error))
}

async function backToAccounts() {
  const cancelled = discardPreview()
  reset()
  const current = seq
  loadingAccounts.value = true
  // Una cancelación que llegara tarde anularía la vista previa siguiente.
  await cancelled
  if (current === seq) void loadAccounts()
}

async function send() {
  const plan = preview.value
  if (!plan || !plan.has_changes || !confirmed.value || busySending.value) return
  step.value = 'sending'
  sendError.value = ''
  // Una vista previa se confirma una vez, salga como salga.
  preview.value = null
  try {
    result.value = await playlistsApi.confirmPlaylistSend(plan.preview_id)
    emit('sent', result.value)
  } catch (error) {
    sendError.value = String(error)
  }
  step.value = 'result'
}

function close() {
  if (busySending.value) return
  void discardPreview()
  reset()
  emit('close')
}

watch(() => props.open, (open) => {
  if (!open) return
  reset()
  accounts.value = []
  void loadAccounts(props.accountId ?? null)
}, { immediate: true })

onBeforeUnmount(() => {
  if (props.open) void discardPreview()
})
</script>

<template>
  <BaseModal
    :open="open"
    title="Send playlist"
    :subtitle="subtitle"
    size="lg"
    close-label="Close"
    :persistent="busySending"
    :hide-close="busySending"
    data-testid="send-playlist-dialog"
    @close="close"
  >
    <!-- 1. A qué cuenta -->
    <template v-if="step === 'accounts'">
      <SkeletonRows v-if="loadingAccounts" :count="3" label="Loading accounts…" />
      <ErrorMessage
        v-else-if="accountsError"
        title="Could not load your accounts"
        :message="accountsError"
        retry-label="Try again"
        @retry="loadAccounts()"
      />
      <EmptyState
        v-else-if="!accounts.length"
        compact
        :icon="ICONS.sync.unlinked"
        title="No account can receive this playlist"
        hint="Connect Spotify, Qobuz or Tidal in Accounts."
        action-label="Open Accounts"
        data-testid="send-playlist-no-accounts"
        @action="emit('open-accounts')"
      />
      <div v-else class="space-y-2">
        <button
          v-for="item in accounts"
          :key="item.account_id"
          type="button"
          class="choice-card flex items-center gap-3"
          :disabled="!!item.blocked_reason"
          :data-testid="`send-playlist-account-${item.account_id}`"
          @click="prepare(item)"
        >
          <ServiceLogo :service="item.service_name" size="lg" />
          <span class="min-w-0 flex-1">
            <span class="block text-sm font-medium text-ink truncate">
              {{ formatPlaylistServiceName(item.service_name) }} · {{ item.account_label }}
            </span>
            <span v-if="item.blocked_reason" class="block text-xs text-ink-2 mt-1">{{ item.blocked_reason }}</span>
            <span v-else-if="lastSent(item)" class="block text-xs text-ink-2 mt-1">Last sent {{ lastSent(item) }}</span>
          </span>
          <AppBadge v-if="!item.blocked_reason && item.status === 'pending'" tone="warn">Changes not sent</AppBadge>
          <AppIcon v-if="!item.blocked_reason" :name="ICONS.nav.forward" size="md" />
        </button>
        <button
          v-if="anyBlocked"
          type="button"
          class="btn btn--ghost btn--compact target-min text-accent-ink"
          @click="emit('open-accounts')"
        >
          Open Accounts
        </button>
      </div>
    </template>

    <!-- 2. Buscando las pistas en la cuenta -->
    <div v-else-if="step === 'preparing'" class="space-y-3 py-2" role="status" data-testid="send-playlist-preparing">
      <p class="text-sm text-ink">
        <template v-if="progress">
          Looking up track {{ progress.done.toLocaleString() }} of {{ progress.total.toLocaleString() }} on {{ serviceName }}…
        </template>
        <template v-else>Reading your {{ serviceName }} account…</template>
      </p>
      <ProgressBar :value="progressPercent" :indeterminate="!progress" label="Preparing the preview" />
    </div>

    <!-- 3. Vista previa -->
    <template v-else-if="step === 'preview'">
      <ErrorMessage
        v-if="previewError"
        title="Could not prepare the preview"
        :message="previewError"
        retry-label="Try again"
        retry-testid="send-playlist-retry-preview"
        data-testid="send-playlist-preview-error"
        @retry="account && prepare(account)"
      />
      <div v-else-if="preview" class="space-y-4" data-testid="send-playlist-preview">
        <p class="text-sm font-semibold text-ink select-text" data-testid="send-playlist-outcome">{{ outcome }}</p>

        <div class="flex flex-wrap gap-2">
          <AppBadge v-if="preview.to_add_count" tone="accent">{{ preview.to_add_count.toLocaleString() }} to add</AppBadge>
          <AppBadge v-if="preview.already_there" tone="ok">{{ preview.already_there.toLocaleString() }} already there</AppBadge>
          <AppBadge v-if="preview.unmatched_count" tone="warn">{{ preview.unmatched_count.toLocaleString() }} not found</AppBadge>
        </div>

        <ShellBanner v-if="preview.replaces_missing" tone="warn">
          The copy you sent before is no longer on {{ serviceName }}, so a new one will be created.
        </ShellBanner>
        <ShellBanner v-if="preview.same_name_exists" tone="warn">
          This account already has a playlist called “{{ displayPlaylistName(preview.playlist_name) }}” that Syncify didn't send. Sending will create a second one.
        </ShellBanner>
        <ShellBanner v-if="preview.name_stays" tone="info">
          It keeps the name “{{ displayPlaylistName(preview.remote_name) }}”: Syncify can't rename playlists on {{ serviceName }}.
        </ShellBanner>
        <ShellBanner v-if="preview.approximate_count" tone="warn">
          {{ tracks(preview.approximate_count) }} matched by title and artist only, so check they are the right version.
        </ShellBanner>
        <ul v-if="preview.only_on_service || preview.removed_on_service" class="space-y-1 text-xs text-ink-2">
          <li v-if="preview.only_on_service">
            {{ tracks(preview.only_on_service) }} only on {{ serviceName }} will stay there. Syncify never removes tracks when it sends.
          </li>
          <li v-if="preview.removed_on_service">
            {{ tracks(preview.removed_on_service) }} you removed on {{ serviceName }} won't be added again.
          </li>
        </ul>

        <details v-if="preview.to_add_count" class="send-list" data-testid="send-playlist-to-add">
          <summary>Tracks to add ({{ preview.to_add_count.toLocaleString() }})</summary>
          <ul class="custom-scrollbar">
            <li v-for="track in preview.to_add" :key="track.track_id">
              <span class="truncate select-text">{{ trackLabel(track) }}</span>
              <AppBadge v-if="track.matched_by === 'metadata'" tone="warn">Check version</AppBadge>
            </li>
            <li v-if="preview.to_add_count > preview.to_add.length">
              and {{ (preview.to_add_count - preview.to_add.length).toLocaleString() }} more
            </li>
          </ul>
        </details>

        <details v-if="preview.unmatched_count" class="send-list" open data-testid="send-playlist-unmatched">
          <summary>Not found on {{ serviceName }}, won't be sent ({{ preview.unmatched_count.toLocaleString() }})</summary>
          <ul class="custom-scrollbar">
            <li v-for="track in preview.unmatched" :key="track.track_id">
              <span class="min-w-0 flex-1 select-text">
                <span class="block truncate">{{ trackLabel(track) }}</span>
                <span v-if="track.error" class="block text-error break-words">{{ track.error }}</span>
              </span>
            </li>
            <li v-if="preview.unmatched_count > preview.unmatched.length">
              and {{ (preview.unmatched_count - preview.unmatched.length).toLocaleString() }} more
            </li>
          </ul>
          <div class="flex flex-wrap gap-2 mt-2">
            <button type="button" class="btn btn--ghost btn--compact target-min" @click="copyUnmatched">
              <AppIcon :name="listCopied ? ICONS.status.check : ICONS.action.copy" size="xs" />
              {{ listCopied ? 'Copied' : preview.unmatched_count > preview.unmatched.length ? `Copy first ${preview.unmatched.length.toLocaleString()}` : 'Copy list' }}
            </button>
            <button
              v-if="failedLookups"
              type="button"
              class="btn btn--ghost btn--compact target-min"
              @click="account && prepare(account)"
            >
              <AppIcon :name="ICONS.sync.retry" size="xs" />
              Look up again
            </button>
          </div>
        </details>

        <label v-if="preview.has_changes" class="form-check border-t border-line pt-3">
          <input v-model="confirmed" type="checkbox" data-testid="send-playlist-confirm">
          <span class="text-ink">Yes, make these changes in <strong>{{ destination }}</strong></span>
        </label>
      </div>
    </template>

    <!-- 4. Escribiendo en la cuenta -->
    <div v-else-if="step === 'sending'" class="space-y-3 py-2" role="status" data-testid="send-playlist-sending">
      <p class="text-sm text-ink">Sending to {{ destination }}…</p>
      <ProgressBar indeterminate label="Sending the playlist" />
    </div>

    <!-- 5. Resultado -->
    <div v-else class="space-y-3" data-testid="send-playlist-result">
      <ErrorMessage v-if="sendError" title="The playlist was not sent" :message="sendError" />
      <template v-else-if="result">
        <template v-if="result.error">
          <ErrorMessage :title="everythingArrived ? 'The playlist was sent, with a problem' : 'The playlist was not sent completely'" :message="result.error" />
          <p v-if="!everythingArrived && result.requested" class="text-xs text-ink-2">
            {{ result.added.toLocaleString() }} of {{ tracks(result.requested) }} reached {{ serviceName }}.
            Review again to send the rest.
          </p>
        </template>
        <template v-else>
          <ShellBanner tone="ok">{{ resultTitle }}</ShellBanner>
          <ShellBanner v-if="skippedByService" tone="warn" data-testid="send-playlist-skipped">
            {{ serviceName }} now lists {{ tracks(result.remote_total ?? 0) }} and {{ result.expected_total.toLocaleString() }} were expected.
            It may still be updating, or it left some tracks out.
          </ShellBanner>
          <p v-if="result.not_found" class="text-xs text-ink-2">
            {{ tracks(result.not_found) }} could not be found on {{ serviceName }} and stayed only in Syncify.
          </p>
        </template>
      </template>
    </div>

    <template #footer>
      <template v-if="step === 'accounts'">
        <button type="button" class="btn btn--secondary" @click="close">Cancel</button>
      </template>
      <template v-else-if="step === 'preparing'">
        <button type="button" class="btn btn--secondary" data-testid="send-playlist-stop" @click="backToAccounts">Stop</button>
      </template>
      <template v-else-if="step === 'preview'">
        <button type="button" class="btn btn--ghost mr-auto" @click="backToAccounts">Choose another account</button>
        <button type="button" class="btn btn--secondary" @click="close">{{ preview?.has_changes ? 'Cancel' : 'Close' }}</button>
        <button
          v-if="preview?.has_changes"
          type="button"
          class="btn btn--primary"
          :disabled="!confirmed"
          data-testid="send-playlist-submit"
          @click="send"
        >
          Send to {{ serviceName }}
        </button>
      </template>
      <template v-else-if="step === 'result'">
        <button
          v-if="sendError || result?.error"
          type="button"
          class="btn btn--secondary"
          data-testid="send-playlist-review-again"
          @click="account && prepare(account)"
        >
          Review again
        </button>
        <button type="button" class="btn btn--primary" data-testid="send-playlist-done" @click="close">Done</button>
      </template>
    </template>
  </BaseModal>
</template>

<style scoped>
.send-list {
  border: 1px solid var(--border);
  border-radius: var(--radius-lg);
  padding: var(--space-3);
  font-size: 12px;
  color: var(--text-2);
}
.send-list summary { cursor: pointer; font-weight: 600; color: var(--text-1); }
.send-list summary:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }
.send-list ul { margin-top: var(--space-2); max-height: 200px; overflow-y: auto; }
.send-list li { display: flex; align-items: center; justify-content: space-between; gap: var(--space-2); padding: var(--space-1) 0; }
</style>
