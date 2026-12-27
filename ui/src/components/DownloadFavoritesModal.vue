<template>
  <BaseModal
    :open="modelValue"
    title="Download Favorites"
    subtitle="The job is created in the background; you can close this window once it starts."
    :icon="ICONS.action.download"
    size="lg"
    data-testid="download-job-modal"
    @close="handleClose"
  >
    <div class="space-y-4">
      <ErrorMessage
        v-if="error"
        variant="inline"
        :title="error"
        secondary-label="Dismiss"
        @secondary="error = null"
      />
      <div v-if="emptyMessage" class="notice-banner">
        <AppIcon :name="ICONS.status.info" size="md" />
        <p>{{ emptyMessage }}</p>
      </div>
      <div v-if="confirmation" class="space-y-4" data-testid="job-estimate-confirmation">
        <div class="notice-banner is-warn flex-col items-stretch">
          <div class="flex items-start gap-3">
            <AppIcon :name="ICONS.status.verified" size="md" />
            <div class="flex-1">
              <p class="font-semibold text-ink">Confirm this large download</p>
              <p class="text-xs text-ink-2 mt-1">
                This job requests {{ confirmation.estimate.total.toLocaleString() }} tracks
                (~{{ formatSizeMb(confirmation.estimate.estimatedSizeMb) }}). Confirm to create it.
              </p>
            </div>
          </div>

          <div class="grid grid-cols-2 sm:grid-cols-3 gap-2 mt-4 pt-3 border-t border-line text-xs" data-testid="job-estimate-summary">
            <div class="bg-elevated border border-line rounded-lg p-2 text-center">
              <div class="font-bold text-sm text-ink">{{ confirmation.estimate.total.toLocaleString() }}</div>
              <div class="text-ink-2">Tracks</div>
            </div>
            <div class="bg-elevated border border-line rounded-lg p-2 text-center">
              <div class="font-bold text-sm text-accent-ink">{{ confirmation.estimate.byCapacity.hires.toLocaleString() }}</div>
              <div class="text-ink-2">Hi-Res</div>
            </div>
            <div class="bg-elevated border border-line rounded-lg p-2 text-center">
              <div class="font-bold text-sm text-ok">{{ confirmation.estimate.byCapacity.lossless.toLocaleString() }}</div>
              <div class="text-ink-2">Lossless</div>
            </div>
            <div class="bg-elevated border border-line rounded-lg p-2 text-center">
              <div class="font-bold text-sm text-warn">{{ confirmation.estimate.byCapacity.high.toLocaleString() }}</div>
              <div class="text-ink-2">High</div>
            </div>
            <div class="bg-elevated border border-line rounded-lg p-2 text-center">
              <div class="font-bold text-sm text-ink-2">{{ confirmation.estimate.byCapacity.lossy.toLocaleString() }}</div>
              <div class="text-ink-2">Lossy</div>
            </div>
            <div class="bg-elevated border border-line rounded-lg p-2 text-center">
              <div class="font-bold text-sm text-info">{{ confirmation.estimate.byCapacity.unknown.toLocaleString() }}</div>
              <div class="text-ink-2">No source</div>
            </div>
          </div>

          <div v-if="confirmation.estimate.bySource.length > 0" class="mt-3 text-[11px] text-ink-2 flex flex-wrap gap-x-3 gap-y-1">
            <span class="font-semibold">Sources:</span>
            <span v-for="item in confirmation.estimate.bySource" :key="`src-${item.service}`">
              {{ formatServiceName(item.service) }}: {{ item.count.toLocaleString() }}
            </span>
          </div>
          <div v-if="confirmation.estimate.byDestination.length > 0" class="mt-1 text-[11px] text-ink-2 flex flex-wrap gap-x-3 gap-y-1">
            <span class="font-semibold">Destinations:</span>
            <span v-for="item in confirmation.estimate.byDestination" :key="`dst-${item.service}`">
              {{ formatServiceName(item.service) }}: {{ item.count.toLocaleString() }}
            </span>
          </div>
        </div>
      </div>
      <div v-if="!confirmation" class="space-y-5">
        <div class="grid grid-cols-1 sm:grid-cols-2 gap-4">
          <!-- Source -->
          <div>
            <label class="form-label" for="job-source">
              Source service
            </label>
            <select
              id="job-source"
              v-model="selectedService"
              data-testid="job-source"
              class="form-field"
            >
              <option v-for="svc in sourceOptions" :key="svc.value" :value="svc.value">{{ svc.label }}</option>
            </select>
            <p class="form-hint">Library service the tracks come from.</p>
          </div>

          <!-- Destination -->
          <div>
            <label class="form-label" for="job-destination">
              Destination
            </label>
            <select
              id="job-destination"
              v-model="selectedDestination"
              data-testid="job-destination"
              class="form-field"
            >
              <option value="">Automatic (resolver decides)</option>
              <option v-for="svc in destinationOptions" :key="svc.value" :value="svc.value">{{ svc.label }}</option>
            </select>
            <p class="form-hint">Provider that delivers the audio.</p>
          </div>

          <!-- Account override -->
          <div>
            <label class="form-label" for="job-account">
              Account override
            </label>
            <select
              id="job-account"
              v-model="selectedAccountId"
              data-testid="job-account"
              class="form-field"
            >
              <option :value="undefined">Automatic (preferred account)</option>
              <option v-for="account in accountOptions" :key="account.id" :value="account.id">
                {{ accountLabel(account) }}
              </option>
            </select>
            <p class="form-hint">Soft preference: another account is used if it cannot serve.</p>
          </div>

          <!-- Favorites type -->
          <div>
            <label class="form-label" for="job-type">
              Type
            </label>
            <select
              id="job-type"
              v-model="selectedType"
              data-testid="job-type"
              class="form-field"
            >
              <option v-for="item in typeOptions" :key="item.value" :value="item.value">{{ item.label }}</option>
            </select>
          </div>
        </div>

        <!-- Quality Preference Selection -->
        <div>
          <span :id="`${formId}-quality-label`" class="form-label block">
            Quality profile
          </span>
          <div role="group" :aria-labelledby="`${formId}-quality-label`" class="grid grid-cols-2 sm:grid-cols-4 gap-2">
            <button
              type="button"
              v-for="q in qualityOptions"
              :key="q.value"
              :data-testid="`job-quality-${q.value || 'default'}`"
              :disabled="q.disabled"
              :aria-pressed="selectedQuality === q.value"
              @click="selectedQuality = q.value"
              class="choice-card flex flex-col gap-1 p-3 text-left"
            >
              <div class="flex items-center justify-between">
                <span class="font-semibold text-xs text-ink">{{ q.label }}</span>
                <AppBadge v-if="q.badge" tone="accent">{{ q.badge }}</AppBadge>
              </div>
              <span class="text-xs text-ink-2 leading-tight">{{ q.desc }}</span>
            </button>
          </div>
        </div>

        <!-- Batch Limit Selection -->
        <div>
          <span :id="`${formId}-limit-label`" class="form-label block">
            Limit
          </span>
          <div role="group" :aria-labelledby="`${formId}-limit-label`" class="grid grid-cols-5 gap-2">
            <button
              type="button"
              v-for="lim in limitOptions"
              :key="lim.label"
              :aria-pressed="selectedLimit === lim.value"
              @click="selectedLimit = lim.value"
              class="choice-card flex flex-col items-center justify-center gap-0.5 p-2 text-xs font-medium"
            >
              <span>{{ lim.label }}</span>
              <span class="text-xs text-ink-2">{{ lim.sub }}</span>
            </button>
          </div>
          <p class="form-hint">
            A job above {{ CONFIRM_THRESHOLD.toLocaleString() }} tracks asks for confirmation with an aggregate estimate.
          </p>
        </div>

        <!-- Priority & Options -->
        <div class="space-y-2">
          <div class="flex items-center justify-between rounded-xl border border-line bg-elevated p-3">
            <div class="flex items-center gap-2">
              <AppIcon :name="ICONS.action.priority" size="md" class="text-accent" />
              <div>
                <label :for="`${formId}-high-priority`" class="text-xs font-semibold text-ink block cursor-pointer">High queue priority</label>
                <span :id="`${formId}-high-priority-desc`" class="text-[11px] text-ink-2">Process this job ahead of normal manual downloads.</span>
              </div>
            </div>
            <input
              :id="`${formId}-high-priority`"
              :aria-describedby="`${formId}-high-priority-desc`"
              type="checkbox"
              v-model="highPriority"
              data-testid="job-high-priority"
            />
          </div>

          <div class="flex items-center justify-between rounded-xl border border-line bg-elevated p-3">
            <div class="flex items-center gap-2">
              <AppIcon :name="ICONS.sync.sync" size="md" class="text-accent" />
              <div>
                <label :for="`${formId}-sync-first`" class="text-xs font-semibold text-ink block cursor-pointer">Sync cloud favorites first</label>
                <span :id="`${formId}-sync-first-desc`" class="text-[11px] text-ink-2">Fetch latest favorites from streaming services before enqueuing.</span>
              </div>
            </div>
            <input
              :id="`${formId}-sync-first`"
              :aria-describedby="`${formId}-sync-first-desc`"
              type="checkbox"
              data-testid="job-sync-first"
              v-model="syncBeforeDownload"
            />
          </div>
        </div>
      </div>
    </div>
    <template #footer>
      <template v-if="confirmation">
        <button
          type="button"
          @click="confirmation = null"
          class="btn btn--secondary"
        >
          Back
        </button>
        <button
          type="button"
          @click="confirmAndStart"
          data-testid="job-confirm"
          class="btn btn--primary"
        >
          <AppIcon :name="ICONS.status.verified" size="sm" />
          <span>Confirm and create job ({{ confirmation.estimate.total.toLocaleString() }})</span>
        </button>
      </template>
      <template v-else>
        <button
          type="button"
          @click="handleClose"
          class="btn btn--secondary"
        >
          Cancel
        </button>
        <button
          type="button"
          @click="submit"
          :disabled="isEstimating || isSyncing"
          data-testid="job-submit"
          class="btn btn--primary"
        >
          <AppIcon :name="isEstimating || isSyncing ? ICONS.status.loading : ICONS.nav.downloads" size="sm" :class="{ 'animate-spin': isEstimating || isSyncing }" />
          <span>{{ isSyncing ? 'Syncing favorites...' : (isEstimating ? 'Estimating...' : 'Create download job') }}</span>
        </button>
      </template>
    </template>
  </BaseModal>
</template>

<script setup lang="ts">
import BaseModal from '@/components/ui/BaseModal.vue'
import AppBadge from '@/components/ui/AppBadge.vue'
import AppIcon from '@/components/ui/AppIcon.vue'
import ErrorMessage from '@/components/ui/ErrorMessage.vue'
import { ICONS } from '@/design/icons'
import { computed, ref, watch } from 'vue'
import { syncFavorites } from '../api/library'
import {
  estimateDownloadJob,
  type DownloadJobEstimate,
  type DownloadJobRequest,
} from '../api/downloadJobs'
import { enqueueDownloads, isAlreadyQueued } from '../api/downloadEnqueue'
import { getGlobalMaxQuality } from '../api/settings'
import { JOB_QUALITY_OPTIONS, isAboveCeiling, qualityName, type JobQuality } from '../utils/downloadQuality'
import { accountsApi } from '../api/accounts'
import type { Account } from '../api/types'
import { useToast } from '../composables/useToast'
import { formatServiceName } from '../composables/useGlobalTasks'
import { nextFormId } from '@/utils/formId'

const formId = nextFormId('download-favorites')

/** Jobs above this count confirm with an aggregate estimate first. */
const CONFIRM_THRESHOLD = 1000

export interface DownloadJobCreated {
  job_id: number
  total: number
  message: string
}

const props = defineProps<{
  modelValue: boolean
  /** Calidad elegida en la flecha del botón; sin ella, la de Ajustes. */
  initialQuality?: JobQuality
  /** L-73: la pestaña abierta en Favorites (tracks, albums o artists). */
  initialType?: 'tracks' | 'albums' | 'artists'
  /** L-73: el servicio filtrado en Favorites; vacío o «local» es «All services». */
  initialService?: string
}>()

const emit = defineEmits<{
  (e: 'update:modelValue', value: boolean): void
  (e: 'enqueued', result: DownloadJobCreated): void
}>()

const toast = useToast()

const selectedService = ref<string>('all')
const selectedDestination = ref<string>('')
const selectedAccountId = ref<number | undefined>(undefined)
const selectedType = ref<string>('all')
/** `''` es «Default»: no se envía calidad y manda lo que digan los Ajustes. */
const selectedQuality = ref<JobQuality | ''>('')
const qualityCeiling = ref<string>('any')
// L-73: por defecto todo lo que muestra Favorites, no una muestra de 5.
const selectedLimit = ref<number | undefined>(undefined)
const highPriority = ref<boolean>(true)
const syncBeforeDownload = ref<boolean>(false)

const isEstimating = ref<boolean>(false)
const isSyncing = ref<boolean>(false)
const error = ref<string | null>(null)
const emptyMessage = ref<string | null>(null)
const confirmation = ref<{ request: DownloadJobRequest; estimate: DownloadJobEstimate } | null>(null)
const accounts = ref<Account[]>([])

const sourceOptions = [
  { value: 'all', label: 'All services' },
  { value: 'qobuz', label: 'Qobuz' },
  { value: 'tidal', label: 'Tidal' },
  { value: 'deezer', label: 'Deezer' },
  { value: 'soundcloud', label: 'SoundCloud' },
  { value: 'spotify', label: 'Spotify' },
  { value: 'apple_music', label: 'Apple Music' },
]

const destinationOptions = [
  { value: 'qobuz', label: 'Qobuz' },
  { value: 'tidal', label: 'Tidal' },
  { value: 'soundcloud', label: 'SoundCloud' },
  { value: 'amazon', label: 'Amazon Music' },
]

const typeOptions = [
  { value: 'all', label: 'All items' },
  { value: 'tracks', label: 'Tracks' },
  { value: 'albums', label: 'Albums' },
  { value: 'artists', label: 'Artists' },
]

const qualityOptions = computed(() => [
  { value: '' as const, label: 'Default', desc: 'Follow Settings', badge: 'Recommended', disabled: false },
  ...JOB_QUALITY_OPTIONS.map((option) => {
    const disabled = isAboveCeiling(option.value, qualityCeiling.value)
    return {
      value: option.value,
      label: option.label,
      desc: disabled ? `Above your Settings limit (${qualityName(qualityCeiling.value)})` : option.description,
      badge: '',
      disabled,
    }
  }),
])

/** D-33: cuántas pistas son «All» con el origen y tipo elegidos; sin dato, nada. */
const allCount = ref<number | null>(null)
let allCountSeq = 0
async function loadAllCount(): Promise<void> {
  const seq = ++allCountSeq
  allCount.value = null
  try {
    const estimate = await estimateDownloadJob({ ...buildRequest(), limit: undefined })
    if (seq === allCountSeq) allCount.value = estimate?.total ?? null
  } catch {
    // La estimación al crear el trabajo enseña el error.
  }
}

const limitOptions = computed(() => [
  { value: 5, label: '5', sub: 'Sample' },
  { value: 25, label: '25', sub: 'Quick' },
  { value: 50, label: '50', sub: 'Medium' },
  { value: 100, label: '100', sub: 'Large' },
  { value: undefined, label: 'All', sub: allCount.value === null ? 'favorites' : `${allCount.value.toLocaleString()} tracks` },
])

const accountOptions = computed(() => {
  if (!selectedDestination.value) return accounts.value
  return accounts.value.filter(
    (account) => account.service_name?.toLowerCase() === selectedDestination.value,
  )
})

watch(selectedDestination, () => {
  if (
    selectedAccountId.value !== undefined
    && !accountOptions.value.some((account) => account.id === selectedAccountId.value)
  ) {
    selectedAccountId.value = undefined
  }
})

function accountLabel(account: Account): string {
  const identity = account.display_name || account.email || `Account #${account.id}`
  const service = formatServiceName(account.service_name)
  return `${identity} (${service})`
}

function formatSizeMb(sizeMb: number): string {
  if (!sizeMb || sizeMb <= 0) return '0 MB'
  if (sizeMb >= 1024) return `${(sizeMb / 1024).toFixed(2)} GB`
  return `${Math.round(sizeMb)} MB`
}

function resetForm() {
  const service = (props.initialService ?? '').toLowerCase()
  selectedService.value = sourceOptions.some(o => o.value === service) ? service : 'all'
  selectedDestination.value = ''
  selectedAccountId.value = undefined
  selectedType.value = props.initialType ?? 'all'
  selectedQuality.value = props.initialQuality ?? ''
  selectedLimit.value = undefined
  highPriority.value = true
  syncBeforeDownload.value = false
  isEstimating.value = false
  isSyncing.value = false
  error.value = null
  emptyMessage.value = null
  confirmation.value = null
}

function handleClose() {
  error.value = null
  emptyMessage.value = null
  confirmation.value = null
  emit('update:modelValue', false)
}

function buildRequest(): DownloadJobRequest {
  return {
    kind: 'favorites',
    sourceService: selectedService.value === 'all' ? undefined : selectedService.value,
    destinationService: selectedDestination.value || undefined,
    preferredAccountId: selectedAccountId.value,
    qualityPreference: selectedQuality.value || undefined,
    priority: highPriority.value ? 60 : 50,
    allowFallback: true,
    limit: selectedLimit.value,
    filter: {
      itemType: selectedType.value === 'all'
        ? undefined
        : (selectedType.value as DownloadJobRequest['filter']['itemType']),
    },
  }
}

/** Servicios con sync de favoritos en `sync_favorites` (favorites.rs). */
const FAVORITES_SYNC_SERVICES = new Set(['tidal', 'qobuz', 'spotify', 'deezer', 'soundcloud', 'apple_music'])

/**
 * L-71: «Sync cloud favorites first» sincroniza cada cuenta activa del
 * servicio elegido (o de todos), con tipo «all» cuando no hay filtro (antes
 * mandaba '' y el backend no entraba en ninguna rama), y avisa de los fallos
 * en vez de dejarlos en la consola.
 */
async function syncFavoritesIfRequested(serviceParam: string | undefined, typeParam: string): Promise<void> {
  if (!syncBeforeDownload.value) return
  isSyncing.value = true
  try {
    // Pulsar Download antes de que lleguen las cuentas no debe saltarse el sync.
    const loaded = await (accountsLoad ?? loadAccounts())
    if (!loaded && !serviceParam) {
      toast.warning('Favorites were not synced first', 'Your accounts could not be loaded. The download uses what is already in your library.')
      return
    }
    const favType = typeParam || 'all'
    const targets = accounts.value.filter(a =>
      a.is_active
      && FAVORITES_SYNC_SERVICES.has(a.service_name.toLowerCase())
      && (!serviceParam || a.service_name.toLowerCase() === serviceParam))
    const failed: string[] = []
    if (targets.length === 0 && serviceParam) {
      try {
        await syncFavorites(serviceParam, favType)
      } catch (syncError) {
        failed.push(`${serviceParam}: ${syncError instanceof Error ? syncError.message : String(syncError)}`)
      }
    }
    for (const account of targets) {
      try {
        await syncFavorites(account.service_name, favType, account.id)
      } catch (syncError) {
        failed.push(`${account.service_name}: ${syncError instanceof Error ? syncError.message : String(syncError)}`)
      }
    }
    if (failed.length > 0) {
      toast.warning('Some favorites could not be synced first', `${failed.join('; ')}. The download uses what is already in your library.`)
    }
  } finally {
    isSyncing.value = false
  }
}

function startJob(request: DownloadJobRequest, estimate: DownloadJobEstimate) {
  const promise = enqueueDownloads({ target: 'job', request })
  // The modal closes before the promise resolves; the job continues in the
  // background and the panel picks it up through the job-progress event.
  handleClose()

  promise
    .then((created) => {
      const result: DownloadJobCreated = {
        job_id: created.jobId,
        total: estimate.total,
        message: `Download job #${created.jobId} created with ${estimate.total.toLocaleString()} candidate tracks (~${formatSizeMb(estimate.estimatedSizeMb)}).`,
      }
      emit('enqueued', result)
      toast.success('Download job created', result.message)
    })
    .catch((createError) => {
      if (isAlreadyQueued(createError)) {
        toast.info('Already in the queue', 'Every track this job asks for is already queued or downloading. No new job was created.')
        return
      }
      const message = typeof createError === 'string' ? createError : (createError?.message || 'Failed to create the download job.')
      toast.error('Could not create the download job', message)
    })
}

async function submit() {
  if (isEstimating.value) return
  isEstimating.value = true
  error.value = null
  emptyMessage.value = null
  confirmation.value = null

  const request = buildRequest()
  const serviceParam = request.sourceService
  const typeParam = request.filter.itemType || ''

  try {
    await syncFavoritesIfRequested(serviceParam, typeParam)
    const estimate = await estimateDownloadJob(request)

    // The user may have closed the modal while the estimate was running.
    if (!props.modelValue) return

    if (estimate.total === 0) {
      emptyMessage.value = 'No tracks match these criteria. Adjust the source, type or limit and try again.'
      return
    }

    if (estimate.total > CONFIRM_THRESHOLD) {
      confirmation.value = { request, estimate }
      return
    }

    startJob(request, estimate)
  } catch (estimateError: any) {
    console.error('Failed to estimate download job:', estimateError)
    error.value = typeof estimateError === 'string'
      ? estimateError
      : (estimateError?.message || 'Failed to estimate the download job.')
  } finally {
    isEstimating.value = false
    isSyncing.value = false
  }
}

function confirmAndStart() {
  if (!confirmation.value) return
  const { request, estimate } = confirmation.value
  startJob(request, estimate)
}

async function loadQualityCeiling() {
  qualityCeiling.value = (await getGlobalMaxQuality()) || 'any'
  // La calidad de un trabajo solo puede bajar respecto a Ajustes.
  if (selectedQuality.value && isAboveCeiling(selectedQuality.value, qualityCeiling.value)) {
    selectedQuality.value = ''
  }
}

/** La carga en curso de las cuentas; «Sync first» la espera antes de elegir. */
let accountsLoad: Promise<boolean> | null = null

function loadAccounts(): Promise<boolean> {
  accountsLoad = (async () => {
    try {
      accounts.value = await accountsApi.getAccounts()
      return true
    } catch (loadError) {
      // The override is optional: without the account list the job still works
      // with the account resolved by the backend.
      console.warn('Could not load accounts for the account override:', loadError)
      return false
    }
  })()
  return accountsLoad
}

watch([selectedService, selectedType, selectedDestination], () => {
  if (props.modelValue) void loadAllCount()
})

watch(
  () => props.modelValue,
  (open) => {
    if (!open) return
    resetForm()
    void loadAccounts()
    void loadQualityCeiling()
    void loadAllCount()
  },
  { immediate: true },
)
</script>
