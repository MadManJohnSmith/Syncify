<script setup lang="ts">
import { formatActionError } from '@/composables/useActionError'
/**
 * MigrationMultiSourcePanel — multi-source selection and route (Stitch 07).
 *
 * Elige varias cuentas de origen y un destino. El motor sigue migrando UN par
 * origen→destino por trabajo (con su propia vista previa, diario y deshacer),
 * así que esta vista orquesta una migración por origen, en serie, hacia el
 * mismo destino:
 *  - cada par exige su dry run y una confirmación explícita antes de lanzar
 *    (misma regla que el asistente de un origen);
 *  - el preflight del backend se consulta por par y bloquea con su motivo;
 *  - no hay dedupe ISRC global: lo que ya está en el destino lo omite el
 *    motor al migrar cada origen, y el manifiesto lo dice.
 * Las cifras del manifiesto son los totales del servicio (el backend no las
 * da por cuenta) y cada servicio cuenta una sola vez.
 */
import { computed, reactive, ref, watch } from 'vue'
import { useRouter } from 'vue-router'
import AppBadge from '@/components/ui/AppBadge.vue'
import ServiceLogo from '@/components/ui/ServiceLogo.vue'
import MigrationPreviewIndicator from '@/components/MigrationPreviewIndicator.vue'
import MigrationReviewPanel from '@/components/MigrationReviewPanel.vue'
import { preflightMigration, migrationPreflightReason } from '@/api/migration'
import { formatAccountLabel } from '@/composables/useAccountsStatus'
import { formatServiceName } from '@/utils/serviceMetadata'
import {
  MIGRATION_COLLECTION_BY_CONTENT,
  supportedCollectionsForDestination,
  type MigrationContentId,
} from '@/utils/migrationCapabilities'
import type { useMigration } from '@/composables/useMigration'
import type { Account, MigrationPreflightReport, MigrationOptions, ServiceStatus } from '@/api/types'

export interface MultiSourceDetailsPayload {
  jobId: string
  source: string
  sourceAccountId: number
  dest: string
  destinationAccountId: number
  totalCount: number
  successCount: number
  failedCount: number
  skippedCount: number
  status?: string
  expandFailed: boolean
}

const props = defineProps<{
  accounts: Account[]
  statuses: ServiceStatus[]
  migration: ReturnType<typeof useMigration>
  supportedDestinations: string[]
}>()

const emit = defineEmits<{
  (e: 'completed', jobIds: string[]): void
  (e: 'view-details', payload: MultiSourceDetailsPayload): void
}>()

type ContentId = MigrationContentId
const CONTENT: { id: ContentId; label: string; collection: string }[] = [
  { id: 'favorites', label: 'Favorites', collection: MIGRATION_COLLECTION_BY_CONTENT.favorites },
  { id: 'playlists', label: 'Playlists', collection: MIGRATION_COLLECTION_BY_CONTENT.playlists },
  { id: 'albums', label: 'Albums', collection: MIGRATION_COLLECTION_BY_CONTENT.albums },
  { id: 'artists', label: 'Artists', collection: MIGRATION_COLLECTION_BY_CONTENT.artists },
]

const router = useRouter()
function goToAccounts(): void {
  if (router) {
    void router.push('/accounts')
  }
}

const sourceKey = (a: Account): string => `${a.service_name.toLowerCase()}:${a.id}`
const usable = (a: Account): boolean => !a.credentials_invalid

const usableAccounts = computed(() => props.accounts.filter(usable))
const allAccountsInvalid = computed(() => props.accounts.length > 0 && usableAccounts.value.length === 0)
const serviceGroups = computed(() => {
  const groups = new Map<string, Account[]>()
  for (const account of props.accounts) {
    const id = account.service_name.toLowerCase()
    groups.set(id, [...(groups.get(id) ?? []), account])
  }
  return [...groups].map(([id, accounts]) => {
    const validCount = accounts.filter(usable).length
    const invalidCount = accounts.length - validCount
    return { id, accounts, validCount, invalidCount }
  })
})

const selected = ref<string[]>([])
const content = reactive<Record<string, ContentId[]>>({})
const destinationId = ref<number | null>(null)
const destination = computed(() => props.accounts.find(a => a.id === destinationId.value && usable(a)) ?? null)
const destinationChoices = computed(() => {
  const supported = props.supportedDestinations.map(d => d.toLowerCase())
  return props.accounts.filter(a => supported.includes(a.service_name.toLowerCase()))
})
const usableDestinationChoices = computed(() => destinationChoices.value.filter(usable))

const destinationCollections = computed<Set<string>>(() =>
  supportedCollectionsForDestination(props.migration.capabilities.value, destination.value?.service_name),
)

function isContentSupported(id: ContentId): boolean {
  if (!destination.value) return true
  return destinationCollections.value.has(MIGRATION_COLLECTION_BY_CONTENT[id])
}

const unsupportedContentLabels = computed<string[]>(() => {
  if (!destination.value) return []
  return CONTENT.filter(c => !destinationCollections.value.has(c.collection)).map(c => c.label)
})

function contentFor(key: string): ContentId[] {
  return (content[key] ??= ['favorites', 'playlists'])
}
function toggleContent(key: string, id: ContentId): void {
  const list = contentFor(key)
  if (!list.includes(id) && !isContentSupported(id)) return
  content[key] = list.includes(id) ? list.filter(c => c !== id) : [...list, id]
}
function toggleSource(account: Account): void {
  if (!usable(account) || isDestination(account)) return
  const key = sourceKey(account)
  selected.value = selected.value.includes(key) ? selected.value.filter(k => k !== key) : [...selected.value, key]
}
function selectAllConnected(): void {
  selected.value = usableAccounts.value.filter(a => !isDestination(a)).map(sourceKey)
}
function clearSelection(): void {
  selected.value = []
}
function quickToggle(id: ContentId): void {
  if (!isContentSupported(id)) return
  const keys = selected.value.length ? selected.value : []
  const everyHas = keys.length > 0 && keys.every(k => contentFor(k).includes(id))
  for (const key of keys) {
    content[key] = everyHas ? contentFor(key).filter(c => c !== id) : [...new Set([...contentFor(key), id])]
  }
}

function isDestination(account: Account): boolean {
  return destinationId.value === account.id
}

interface UnsupportedSelection {
  id: ContentId
  label: string
  collection: string
}

interface Pair {
  key: string
  account: Account
  collections: string[]
  unsupportedContent: UnsupportedSelection[]
}
const pairs = computed<Pair[]>(() => {
  if (!destination.value) return []
  const supported = destinationCollections.value
  return selected.value
    .map(key => ({ key, account: usableAccounts.value.find(a => sourceKey(a) === key) }))
    .filter((p): p is { key: string; account: Account } => !!p.account && !isDestination(p.account))
    .map(p => {
      const checked = contentFor(p.key)
      const unsupportedContent = CONTENT.filter(c => checked.includes(c.id) && !supported.has(c.collection))
      const collections = CONTENT.filter(c => checked.includes(c.id) && supported.has(c.collection)).map(c => c.collection)
      // M-13: las playlists se rellenan con las pistas transferidas; como en el
      // asistente, pedir Playlists sin Favorites también lleva las pistas.
      if (collections.includes('playlists') && !collections.includes('tracks') && supported.has('tracks')) collections.unshift('tracks')
      return { key: p.key, account: p.account, collections, unsupportedContent }
    })
})
const emptyPairs = computed(() => pairs.value.filter(p => p.collections.length === 0 && p.unsupportedContent.length === 0))

interface CapabilityConflict {
  key: string
  account: Account
  accountLabel: string
  serviceLabel: string
  collections: string[]
  destinationName: string
  message: string
}

const capabilityConflicts = computed<CapabilityConflict[]>(() => {
  if (!destination.value) return []
  const destinationName = formatServiceName(destination.value.service_name)
  return pairs.value
    .filter(p => p.unsupportedContent.length > 0)
    .map(p => {
      const serviceLabel = formatServiceName(p.account.service_name)
      const accountLabel = formatAccountLabel(p.account)
      const collections = p.unsupportedContent.map(c => c.label)
      const message = `${serviceLabel} (${accountLabel}): ${collections.join(', ')} cannot be transferred to ${destinationName}`
      return { key: p.key, account: p.account, accountLabel, serviceLabel, collections, destinationName, message }
    })
})

const capabilityConflictByKey = computed<Record<string, CapabilityConflict>>(() => {
  const map: Record<string, CapabilityConflict> = {}
  for (const conflict of capabilityConflicts.value) {
    map[conflict.key] = conflict
  }
  return map
})

const capabilityConflictText = computed<string>(() =>
  capabilityConflicts.value.map(c => c.message).join('; '),
)

const manifest = computed(() => {
  const supported = destinationCollections.value
  const serviceFlags = new Map<string, { favorites: boolean; playlists: boolean }>()
  let albumsChecked = false
  let artistsChecked = false
  let playlistsIncludesTracks = false

  for (const pair of pairs.value) {
    const svc = pair.account.service_name.toLowerCase()
    const checked = contentFor(pair.key)
    const hasFavorites = checked.includes('favorites') && supported.has('tracks')
    const hasPlaylists = checked.includes('playlists') && supported.has('playlists')
    const hasAlbums = checked.includes('albums') && supported.has('albums')
    const hasArtists = checked.includes('artists') && supported.has('artists')

    const existing = serviceFlags.get(svc) ?? { favorites: false, playlists: false }
    existing.favorites = existing.favorites || hasFavorites
    existing.playlists = existing.playlists || hasPlaylists
    serviceFlags.set(svc, existing)

    if (hasAlbums) albumsChecked = true
    if (hasArtists) artistsChecked = true
    if (hasPlaylists && !hasFavorites && supported.has('tracks')) playlistsIncludesTracks = true
  }

  const totals = { tracks: 0, playlists: 0, favorites: 0 }
  for (const status of props.statuses) {
    const flags = serviceFlags.get(status.name.toLowerCase())
    if (!flags) continue
    if (flags.favorites) {
      totals.tracks += status.library_count
      totals.favorites += status.favorites_count
    }
    if (flags.playlists) {
      totals.playlists += status.playlists_count
    }
  }
  return {
    ...totals,
    items: totals.tracks + totals.playlists + totals.favorites,
    services: serviceFlags.size,
    albumsChecked,
    artistsChecked,
    playlistsIncludesTracks,
  }
})

const OPTIONS: MigrationOptions = { ...props.migration.defaultOptions }

// Preflight por par (esquema, credenciales y capacidades) — bloquea con su motivo.
const preflight = reactive<Record<string, MigrationPreflightReport | null>>({})
const preflightError = ref<string | null>(null)
const preflightLoading = ref(false)
let preflightSeq = 0
async function runPreflight(): Promise<void> {
  const seq = ++preflightSeq
  preflightError.value = null
  for (const key of Object.keys(preflight)) delete preflight[key]
  const checkablePairs = destination.value && capabilityConflicts.value.length === 0
    ? pairs.value.filter(p => p.collections.length > 0)
    : []
  if (!destination.value || checkablePairs.length === 0) {
    preflightLoading.value = false
    return
  }
  preflightLoading.value = true
  try {
    for (const pair of checkablePairs) {
      try {
        const report = await preflightMigration(
          pair.account.service_name,
          [{ service: destination.value.service_name, accountId: destination.value.id }],
          OPTIONS,
          pair.account.id,
          pair.collections,
        )
        if (seq !== preflightSeq) return
        preflight[pair.key] = report
      } catch (e) {
        if (seq !== preflightSeq) return
        preflightError.value = formatActionError(e)
      }
    }
  } finally {
    if (seq === preflightSeq) preflightLoading.value = false
  }
}
const preflightBlock = computed<string | null>(() => {
  if (preflightError.value) return `Preflight failed: ${preflightError.value}`
  for (const pair of pairs.value) {
    const report = preflight[pair.key]
    if (report && !report.ready) return migrationPreflightReason(report)
  }
  return null
})
const preflightPassed = computed(() =>
  !preflightLoading.value
  && capabilityConflicts.value.length === 0
  && emptyPairs.value.length === 0
  && pairs.value.length > 0
  && !preflightBlock.value
  && pairs.value.every(p => p.collections.length === 0 || preflight[p.key]?.ready === true),
)

// Dry run por par + confirmación explícita + revisión inline por par.
interface DryRun {
  total: number
  matched: number
  unmatched: number
}
interface ActiveDryRun {
  label: string
  index: number
  total: number
}
const dryRuns = reactive<Record<string, DryRun>>({})
const dryRunError = ref<string | null>(null)
const dryRunning = ref(false)
const activeDryRun = ref<ActiveDryRun | null>(null)
const confirmed = ref(false)
const openReviewKey = ref<string | null>(null)

const activeReviewPair = computed<Pair | null>(() => {
  if (!openReviewKey.value) return null
  const key = openReviewKey.value
  if (!(key in dryRuns)) return null
  return pairs.value.find(p => p.key === key) ?? null
})

function toggleReview(key: string): void {
  openReviewKey.value = openReviewKey.value === key ? null : key
}

function applyReviewDecision(pairKey: string, matchedDelta: number): void {
  const current = dryRuns[pairKey]
  if (!current || matchedDelta === 0) return
  const matched = Math.min(current.total, Math.max(0, current.matched + matchedDelta))
  dryRuns[pairKey] = {
    ...current,
    matched,
    unmatched: current.total - matched,
  }
}

function invalidateRun(): void {
  for (const key of Object.keys(dryRuns)) delete dryRuns[key]
  for (const key of Object.keys(runStates)) delete runStates[key]
  dryRunError.value = null
  confirmed.value = false
  openReviewKey.value = null
  completedRuns.value = []
  runWarning.value = null
  runError.value = null
}
watch([selected, destinationId, () => ({ ...content })], () => {
  invalidateRun()
  void runPreflight()
}, { deep: true })

const dryRunComplete = computed(() => pairs.value.length > 0 && pairs.value.every(p => p.key in dryRuns))

/** M-15: cancelar el dry run detiene el origen en curso y no arranca los siguientes. */
const dryCancelRequested = ref(false)
async function cancelDryRun(): Promise<void> {
  dryCancelRequested.value = true
  await props.migration.cancelPreview()
}

async function runDryRun(): Promise<void> {
  if (!destination.value || dryRunning.value || !preflightPassed.value || preflightLoading.value) return
  invalidateRun()
  dryCancelRequested.value = false
  dryRunning.value = true
  try {
    for (const [index, pair] of pairs.value.entries()) {
      activeDryRun.value = {
        label: `${formatServiceName(pair.account.service_name)} · ${formatAccountLabel(pair.account)}`,
        index: index + 1,
        total: pairs.value.length,
      }
      const result = await props.migration.preview(
        pair.account.service_name,
        destination.value.service_name,
        undefined,
        OPTIONS,
        pair.account.id,
        destination.value.id,
        pair.collections,
      )
      if (dryCancelRequested.value) {
        dryRunError.value = 'Dry run cancelled.'
        return
      }
      if (!result) {
        dryRunError.value = props.migration.previewFailure.value ?? `Could not preview ${formatAccountLabel(pair.account)}.`
        return
      }
      dryRuns[pair.key] = { total: result.total_tracks, matched: result.matched_tracks, unmatched: result.unmatched_tracks }
    }
  } finally {
    dryRunning.value = false
    activeDryRun.value = null
  }
}

// Lanzamiento: un trabajo por origen, en serie (start_migration resuelve al terminar el trabajo).
type RunState = 'queued' | 'running' | 'done' | 'partial' | 'failed' | 'cancelled'
const RUN_LABEL: Record<RunState, string> = {
  queued: 'Queued',
  running: 'Running',
  done: 'Done',
  partial: 'Done with failures',
  failed: 'Failed',
  cancelled: 'Cancelled',
}
/** M-14: cancelar para la serie; los orígenes que faltan no arrancan. */
const cancelRequested = ref(false)
async function cancelLiveTransfer(): Promise<void> {
  cancelRequested.value = true
  await props.migration.cancel()
}
/** M-14: el estado de un origen sale de los conteos finales, no solo del id. */
function finishedState(): RunState {
  const p = props.migration.progress
  if (p.status === 'cancelled') return 'cancelled'
  if (p.status === 'failed') return 'failed'
  if (p.failed_count > 0 && p.completed_count === 0) return 'failed'
  if (p.failed_count > 0) return 'partial'
  return 'done'
}
interface CompletedRunSummary {
  key: string
  jobId: string | null
  sourceService: string
  sourceAccountId: number
  sourceLabel: string
  destinationService: string
  destinationAccountId: number
  state: RunState
  status?: string
  total: number
  added: number
  preexisting: number
  skipped: number
  failed: number
}
const runStates = reactive<Record<string, RunState>>({})
const completedRuns = ref<CompletedRunSummary[]>([])
const running = ref(false)
const runError = ref<string | null>(null)
const runWarning = ref<string | null>(null)
const jobIds = ref<string[]>([])

const summaryOutcome = computed<{ label: string; tone: 'ok' | 'warn' | 'error' | 'neutral' }>(() => {
  if (completedRuns.value.some(r => r.state === 'partial' || r.state === 'failed')) {
    return { label: 'Done with failures', tone: 'warn' }
  }
  if (completedRuns.value.some(r => r.state === 'cancelled')) {
    return { label: 'Cancelled', tone: 'neutral' }
  }
  return { label: 'Transfer complete', tone: 'ok' }
})

function emitViewDetails(row: CompletedRunSummary, expandFailed: boolean): void {
  if (!row.jobId) return
  emit('view-details', {
    jobId: row.jobId,
    source: row.sourceService,
    sourceAccountId: row.sourceAccountId,
    dest: row.destinationService,
    destinationAccountId: row.destinationAccountId,
    totalCount: row.total,
    successCount: row.added,
    failedCount: row.failed,
    skippedCount: row.skipped,
    status: row.status,
    expandFailed,
  })
}

const blockReason = computed<string | null>(() => {
  if (!destination.value) return 'Choose a destination account.'
  if (pairs.value.length === 0) return 'Select at least one source account.'
  if (capabilityConflicts.value.length > 0) return capabilityConflictText.value
  if (emptyPairs.value.length > 0) return 'A selected source has no content selected.'
  if (preflightLoading.value) return 'Checking preflight…'
  if (preflightBlock.value) return preflightBlock.value
  if (!preflightPassed.value) return 'Preflight has not passed yet.'
  if (!dryRunComplete.value) return 'Run a dry run for every selected source first.'
  if (!confirmed.value) return 'Confirm the dry runs to enable the transfer.'
  return null
})

async function runLiveTransfer(): Promise<void> {
  if (blockReason.value || running.value || !destination.value) return
  running.value = true
  runError.value = null
  runWarning.value = null
  openReviewKey.value = null
  completedRuns.value = []
  jobIds.value = []
  cancelRequested.value = false
  for (const pair of pairs.value) runStates[pair.key] = 'queued'
  const failed: string[] = []
  const partial: string[] = []
  const reasons: string[] = []
  for (const pair of pairs.value) {
    const sourceLabel = `${formatServiceName(pair.account.service_name)} · ${formatAccountLabel(pair.account)}`
    if (cancelRequested.value) {
      runStates[pair.key] = 'cancelled'
      completedRuns.value.push({
        key: pair.key,
        jobId: null,
        sourceService: pair.account.service_name,
        sourceAccountId: pair.account.id,
        sourceLabel,
        destinationService: destination.value.service_name,
        destinationAccountId: destination.value.id,
        state: 'cancelled',
        status: 'cancelled',
        total: 0,
        added: 0,
        preexisting: 0,
        skipped: 0,
        failed: 0,
      })
      continue
    }
    runStates[pair.key] = 'running'
    const jobId = await props.migration.start(
      pair.account.service_name,
      destination.value.service_name,
      undefined,
      OPTIONS,
      pair.account.id,
      destination.value.id,
      pair.collections,
    )
    if (jobId) {
      const state = finishedState()
      runStates[pair.key] = state
      if (state === 'failed') failed.push(formatAccountLabel(pair.account))
      if (state === 'partial') partial.push(formatAccountLabel(pair.account))
      jobIds.value.push(jobId)
      const p = props.migration.progress
      const added = p.completed_count
      const preexisting = p.preexisting_count ?? 0
      const failedCount = p.failed_count
      const skippedCount = p.skipped_count
      const total = p.total_items > 0 ? p.total_items : added + preexisting + failedCount + skippedCount
      completedRuns.value.push({
        key: pair.key,
        jobId,
        sourceService: pair.account.service_name,
        sourceAccountId: pair.account.id,
        sourceLabel,
        destinationService: destination.value.service_name,
        destinationAccountId: destination.value.id,
        state,
        status: p.status,
        total,
        added,
        preexisting,
        skipped: skippedCount,
        failed: failedCount,
      })
    } else {
      runStates[pair.key] = 'failed'
      failed.push(formatAccountLabel(pair.account))
      if (props.migration.startError?.value) reasons.push(`${formatAccountLabel(pair.account)}: ${props.migration.startError.value}`)
      completedRuns.value.push({
        key: pair.key,
        jobId: null,
        sourceService: pair.account.service_name,
        sourceAccountId: pair.account.id,
        sourceLabel,
        destinationService: destination.value.service_name,
        destinationAccountId: destination.value.id,
        state: 'failed',
        status: 'failed',
        total: 0,
        added: 0,
        preexisting: 0,
        skipped: 0,
        failed: 0,
      })
    }
  }
  running.value = false
  if (failed.length > 0) {
    runError.value = `Could not migrate: ${failed.join(', ')}. The other sources were migrated.`
    if (reasons.length > 0) runError.value += ` ${reasons.join(' · ')}`
  }
  if (partial.length > 0) {
    runWarning.value = `Done with failures: ${partial.join(', ')}. Inspect failed items in the summary below.`
  }
  if (jobIds.value.length > 0) emit('completed', jobIds.value)
}

const routeLabel = computed(() => {
  if (!destination.value || pairs.value.length === 0) return 'No route yet'
  const sources = [...new Set(pairs.value.map(p => formatServiceName(p.account.service_name)))].join(' + ')
  return `${sources} → ${formatServiceName(destination.value.service_name)}`
})

function groupStatusSummary(group: { validCount: number; invalidCount: number }): string {
  if (group.validCount === 0 && group.invalidCount > 0) {
    return group.invalidCount === 1
      ? '1 account needs reconnection'
      : `${group.invalidCount} accounts need reconnection`
  }
  const connected = group.validCount === 1
    ? '1 account connected'
    : `${group.validCount} accounts connected`
  if (group.invalidCount > 0) {
    return `${connected} · ${group.invalidCount} need reconnection`
  }
  return connected
}
</script>

<template>
  <div class="multi-source" data-testid="migration-multi-source">
    <header class="mb-4 flex flex-wrap items-start justify-between gap-3">
      <div>
        <h2 class="text-2xl font-bold text-ink">Multi-source selection and route</h2>
        <p class="text-ink-2">Combine several accounts, choose their content, then pick one destination account.</p>
      </div>
      <p class="text-xs text-ink-2" data-testid="multi-route">Route: <span class="font-medium text-ink">{{ routeLabel }}</span></p>
    </header>

    <div class="mb-4 flex flex-wrap items-center gap-2">
      <AppBadge tone="ok" data-testid="multi-selected-count">{{ pairs.length }} source account(s) · {{ manifest.services }} service(s)</AppBadge>
      <button type="button" class="btn btn--compact btn--secondary" data-testid="multi-select-all" @click="selectAllConnected">Select all connected</button>
      <button type="button" class="btn btn--compact btn--secondary" data-testid="multi-clear" @click="clearSelection">Clear selection</button>
      <span class="ml-auto flex flex-wrap items-center gap-2 text-xs text-ink-2">
        Quick toggle:
        <button
          v-for="c in CONTENT"
          :key="c.id"
          type="button"
          class="btn btn--compact btn--secondary"
          :disabled="!!destination && !isContentSupported(c.id)"
          :title="destination && !isContentSupported(c.id) ? `Not supported by ${formatServiceName(destination.service_name)}` : undefined"
          :data-testid="`multi-quick-${c.id}`"
          @click="quickToggle(c.id)"
        >{{ c.label }}</button>
      </span>
    </div>

    <div
      v-if="allAccountsInvalid"
      class="mb-4 flex flex-wrap items-center justify-between gap-3 rounded-xl border border-warn/40 bg-warn/10 px-4 py-3 text-sm text-warn"
      role="status"
      data-testid="multi-reauth-required"
    >
      <span>All connected accounts need reauthentication before you can start a migration.</span>
      <a
        href="/accounts"
        class="inline-flex min-h-8 items-center text-xs font-semibold text-accent-ink hover:underline"
        data-testid="multi-reauth-link"
        @click.prevent="goToAccounts"
      >
        Reconnect in Accounts
      </a>
    </div>

    <div
      v-if="capabilityConflicts.length > 0"
      class="mb-4 rounded-xl border border-warn/40 bg-warn/10 px-4 py-3 text-sm font-medium text-warn"
      role="alert"
      data-testid="multi-capability-conflict"
    >
      {{ capabilityConflictText }} — deselect the unsupported collection or pick another destination.
    </div>

    <div class="grid gap-4 lg:grid-cols-[minmax(0,2fr)_minmax(0,1fr)]">
      <div class="space-y-4">
        <section aria-label="Source services and accounts" class="grid gap-4 sm:grid-cols-2">
          <p v-if="serviceGroups.length === 0" class="text-sm text-ink-2" data-testid="multi-no-accounts">
            No connected accounts. Connect a service in Accounts first.
          </p>
          <article
            v-for="group in serviceGroups"
            :key="group.id"
            class="rounded-xl border border-line bg-surface p-4"
            :data-testid="`multi-service-${group.id}`"
          >
            <header class="mb-3 flex items-center gap-3">
              <ServiceLogo :service="group.id" size="lg" />
              <div>
                <h3 class="font-semibold text-ink">{{ formatServiceName(group.id) }}</h3>
                <p
                  class="text-xs"
                  :class="group.validCount === 0 && group.invalidCount > 0 ? 'text-warn' : 'text-ink-2'"
                >
                  {{ groupStatusSummary(group) }}
                </p>
              </div>
            </header>
            <div class="space-y-2">
              <div
                v-for="account in group.accounts"
                :key="account.id"
                class="rounded-lg border p-2"
                :class="[
                  selected.includes(sourceKey(account)) ? 'border-accent/50 bg-accent-soft' : 'border-line bg-lowest',
                  !usable(account) ? 'opacity-80' : '',
                ]"
                :data-testid="`multi-account-row-${account.id}`"
              >
                <div class="flex flex-wrap items-center justify-between gap-2">
                  <label
                    class="flex min-w-0 items-center gap-2 text-sm"
                    :class="!usable(account) || isDestination(account) ? 'cursor-not-allowed text-ink-2' : 'cursor-pointer text-ink'"
                  >
                    <input
                      type="checkbox"
                      :checked="selected.includes(sourceKey(account))"
                      :disabled="isDestination(account) || !usable(account)"
                      :data-testid="`multi-source-${account.id}`"
                      @change="toggleSource(account)"
                    >
                    <span class="truncate">{{ formatAccountLabel(account) }}</span>
                  </label>
                  <span v-if="isDestination(account)" class="ml-auto text-xs text-ink-2">Destination</span>
                  <div v-else-if="!usable(account)" class="ml-auto flex items-center gap-2">
                    <AppBadge tone="warn" :data-testid="`multi-reconnect-badge-${account.id}`">Reconnect required</AppBadge>
                    <a
                      href="/accounts"
                      class="inline-flex min-h-8 items-center text-xs font-medium text-accent-ink hover:underline"
                      :data-testid="`multi-reconnect-${account.id}`"
                      @click.prevent="goToAccounts"
                    >
                      Reconnect
                    </a>
                  </div>
                </div>
                <div v-if="selected.includes(sourceKey(account)) && usable(account)" class="mt-2 grid grid-cols-2 gap-2">
                  <label
                    v-for="c in CONTENT"
                    :key="c.id"
                    class="flex items-center gap-1 text-xs"
                    :class="[
                      !isContentSupported(c.id) && !contentFor(sourceKey(account)).includes(c.id)
                        ? 'cursor-not-allowed text-ink-3 opacity-60'
                        : !isContentSupported(c.id)
                          ? 'cursor-pointer text-warn'
                          : 'cursor-pointer text-ink-2',
                    ]"
                    :title="destination && !isContentSupported(c.id) ? `Not supported by ${formatServiceName(destination.service_name)}` : undefined"
                  >
                    <input
                      type="checkbox"
                      :checked="contentFor(sourceKey(account)).includes(c.id)"
                      :disabled="!isContentSupported(c.id) && !contentFor(sourceKey(account)).includes(c.id)"
                      :data-testid="`multi-content-${account.id}-${c.id}`"
                      @change="toggleContent(sourceKey(account), c.id)"
                    >
                    <span>
                      {{ c.label }}
                      <span
                        v-if="destination && !isContentSupported(c.id)"
                        class="text-label-sm"
                        :data-testid="`multi-unsupported-${account.id}-${c.id}`"
                      >(Not supported)</span>
                    </span>
                  </label>
                </div>
                <p
                  v-if="capabilityConflictByKey[sourceKey(account)]"
                  class="mt-2 text-xs font-medium text-warn"
                  role="alert"
                  :data-testid="`multi-conflict-${account.id}`"
                >
                  {{ capabilityConflictByKey[sourceKey(account)].message }}
                </p>
                <p v-if="runStates[sourceKey(account)]" class="mt-1 text-xs text-ink-2" :data-testid="`multi-run-${account.id}`">
                  {{ RUN_LABEL[runStates[sourceKey(account)]] }}
                </p>
                <div v-else-if="dryRuns[sourceKey(account)]" class="mt-2 flex flex-wrap items-center justify-between gap-2 border-t border-line pt-2">
                  <p class="text-xs text-ink-2 tabular-nums" :data-testid="`multi-dry-${account.id}`">
                    Dry run: {{ dryRuns[sourceKey(account)].matched }} matched · {{ dryRuns[sourceKey(account)].unmatched }} unmatched
                    of {{ dryRuns[sourceKey(account)].total }}
                  </p>
                  <button
                    type="button"
                    class="inline-flex min-h-8 items-center gap-1 rounded-lg border px-2 py-1 text-xs font-medium transition-colors"
                    :class="openReviewKey === sourceKey(account)
                      ? 'border-accent bg-accent text-on-accent'
                      : dryRuns[sourceKey(account)].unmatched > 0
                        ? 'border-warn/40 bg-warn/10 text-warn hover:bg-warn/20'
                        : 'border-line-control bg-surface text-ink-2 hover:bg-elevated hover:text-ink'"
                    :aria-expanded="openReviewKey === sourceKey(account)"
                    :data-testid="`multi-review-${account.id}`"
                    @click="toggleReview(sourceKey(account))"
                  >
                    {{ openReviewKey === sourceKey(account)
                      ? 'Hide review'
                      : dryRuns[sourceKey(account)].unmatched > 0
                        ? `Review matches (${dryRuns[sourceKey(account)].unmatched})`
                        : 'Review matches' }}
                  </button>
                </div>
              </div>
            </div>
          </article>
        </section>

        <div v-if="activeReviewPair && destination" data-testid="multi-review-slot">
          <div class="mb-2 flex items-center justify-between gap-2 text-xs text-ink-2">
            <span>
              Reviewing <strong class="text-ink">{{ formatServiceName(activeReviewPair.account.service_name) }} · {{ formatAccountLabel(activeReviewPair.account) }}</strong>
              → <strong class="text-ink">{{ formatServiceName(destination.service_name) }} · {{ formatAccountLabel(destination) }}</strong>
            </span>
            <button
              type="button"
              class="btn btn--compact btn--secondary"
              data-testid="multi-review-close"
              @click="openReviewKey = null"
            >
              Close review
            </button>
          </div>
          <MigrationReviewPanel
            :key="`${activeReviewPair.key}:${destination.id}`"
            :active="true"
            :source-service="activeReviewPair.account.service_name"
            :source-account-id="activeReviewPair.account.id"
            :destination-service="destination.service_name"
            :destination-account-id="destination.id"
            :options="OPTIONS"
            @decided="(delta) => applyReviewDecision(activeReviewPair!.key, delta)"
          />
        </div>
      </div>

      <aside class="space-y-4" aria-label="Migration summary and target">
        <section class="rounded-xl border border-line bg-surface p-4" aria-label="Selected manifest" data-testid="multi-manifest">
          <h3 class="mb-2 text-xs font-semibold uppercase tracking-wide text-ink-2">Selected manifest</h3>
          <div class="grid grid-cols-3 gap-2 text-center tabular-nums">
            <div class="rounded-lg border border-line p-2"><p class="text-xs text-ink-2">Tracks</p><p class="font-semibold text-ink" data-testid="multi-manifest-tracks">{{ manifest.tracks }}</p></div>
            <div class="rounded-lg border border-line p-2"><p class="text-xs text-ink-2">Playlists</p><p class="font-semibold text-ink" data-testid="multi-manifest-playlists">{{ manifest.playlists }}</p></div>
            <div class="rounded-lg border border-line p-2"><p class="text-xs text-ink-2">Favorites</p><p class="font-semibold text-ink" data-testid="multi-manifest-favorites">{{ manifest.favorites }}</p></div>
          </div>
          <div v-if="manifest.albumsChecked || manifest.artistsChecked" class="mt-2 divide-y divide-line rounded-lg border border-line bg-lowest px-3">
            <div v-if="manifest.albumsChecked" class="flex items-center justify-between py-2 text-xs" data-testid="multi-manifest-albums">
              <span class="text-ink">Albums</span>
              <span class="font-medium text-ink-2">Count on dry run</span>
            </div>
            <div v-if="manifest.artistsChecked" class="flex items-center justify-between py-2 text-xs" data-testid="multi-manifest-artists">
              <span class="text-ink">Artists</span>
              <span class="font-medium text-ink-2">Count on dry run</span>
            </div>
          </div>
          <p v-if="manifest.playlistsIncludesTracks" class="mt-2 text-xs text-ink-2" data-testid="multi-manifest-m13-note">
            Playlists without Favorites also include playlist tracks so destination playlists can be populated.
          </p>
          <p class="mt-2 text-xs text-ink-2">
            <template v-if="destination && unsupportedContentLabels.length > 0">
              Excluded: {{ unsupportedContentLabels.join(', ') }} (not supported by {{ formatServiceName(destination.service_name) }}).
            </template>
            Totals update from checked collections (one count per service). Tracks already in the destination are skipped by the engine as each source migrates.
          </p>
        </section>

        <section class="rounded-xl border border-line bg-surface p-4" aria-label="Destination target">
          <div class="mb-2 flex items-center justify-between gap-2">
            <h3 class="text-xs font-semibold uppercase tracking-wide text-ink-2">Destination target</h3>
            <span v-if="preflightLoading" class="text-xs text-ink-2" data-testid="multi-preflight-loading">Checking preflight…</span>
            <span v-else-if="preflightPassed" class="text-xs text-ok" data-testid="multi-preflight-ok">Preflight passed</span>
            <span v-else-if="preflightBlock" class="text-xs text-error" data-testid="multi-preflight-block">{{ preflightBlock }}</span>
          </div>
          <p v-if="destinationChoices.length === 0" class="text-sm text-ink-2">No connected account can receive a migration.</p>
          <p
            v-else-if="usableDestinationChoices.length === 0"
            class="mb-2 text-xs text-warn"
            data-testid="multi-dest-reauth-needed"
          >
            All destination accounts need reauthentication in Accounts before receiving a migration.
          </p>
          <div
            v-for="account in destinationChoices"
            :key="account.id"
            class="mb-2 flex flex-wrap items-center justify-between gap-2 rounded-lg border p-2 text-sm"
            :class="[
              destinationId === account.id ? 'border-accent/60 bg-accent-soft text-ink' : 'border-line text-ink',
              !usable(account) ? 'opacity-60' : '',
            ]"
            :data-testid="`multi-dest-row-${account.id}`"
          >
            <label
              class="flex min-w-0 items-center gap-2"
              :class="!usable(account) ? 'cursor-not-allowed text-ink-2' : 'cursor-pointer'"
            >
              <input
                v-model="destinationId"
                type="radio"
                name="multi-destination"
                :value="account.id"
                :disabled="!usable(account)"
                :data-testid="`multi-destination-${account.id}`"
              >
              <span class="truncate">{{ formatServiceName(account.service_name) }} · {{ formatAccountLabel(account) }}</span>
            </label>
            <div v-if="!usable(account)" class="ml-auto flex items-center gap-2">
              <AppBadge tone="warn" :data-testid="`multi-dest-reconnect-badge-${account.id}`">Reconnect required</AppBadge>
              <a
                href="/accounts"
                class="inline-flex min-h-8 items-center text-xs font-medium text-accent-ink hover:underline"
                :data-testid="`multi-dest-reconnect-${account.id}`"
                @click.prevent="goToAccounts"
              >
                Reconnect
              </a>
            </div>
          </div>
        </section>
      </aside>
    </div>

    <footer class="mt-4 flex flex-wrap items-center gap-3 rounded-xl border border-line bg-surface p-4">
      <button type="button" class="btn btn--secondary" data-testid="multi-dry-run" :disabled="!preflightPassed || preflightLoading || dryRunning || running" @click="runDryRun">
        {{ dryRunning ? 'Running dry run…' : 'Dry run all sources' }}
      </button>
      <button v-if="dryRunning" type="button" class="btn btn--secondary" data-testid="multi-dry-cancel" :disabled="dryCancelRequested" @click="cancelDryRun">
        {{ dryCancelRequested ? 'Cancelling…' : 'Cancel dry run' }}
      </button>
      <label class="flex items-center gap-2 text-sm text-ink">
        <input v-model="confirmed" type="checkbox" data-testid="multi-confirm" :disabled="!dryRunComplete">
        I reviewed every dry run and want to transfer
      </label>
      <button type="button" class="btn btn--primary ml-auto" data-testid="multi-run" :disabled="!!blockReason || running" @click="runLiveTransfer">
        {{ running ? 'Transferring…' : 'Run Live Transfer' }}
      </button>
      <button v-if="running" type="button" class="btn btn--secondary" data-testid="multi-cancel" :disabled="cancelRequested" @click="cancelLiveTransfer">
        {{ cancelRequested ? 'Cancelling…' : 'Cancel' }}
      </button>
      <!-- Live dry-run progress for the active source pair -->
      <div v-if="dryRunning" class="w-full rounded-lg border border-line bg-lowest p-4" data-testid="multi-dry-progress">
        <p v-if="activeDryRun" class="mb-2 text-center text-xs font-medium text-ink-2" data-testid="multi-dry-active">
          Dry run {{ activeDryRun.index }} of {{ activeDryRun.total }}: <span class="text-ink">{{ activeDryRun.label }}</span>
        </p>
        <MigrationPreviewIndicator
          :progress="migration.previewProgress.value"
          @cancel="cancelDryRun"
        />
      </div>
      <!-- M-14: el progreso del origen en curso, con los conteos reales del backend. -->
      <div v-if="running" class="w-full text-xs text-ink-2" data-testid="multi-progress">
        <div class="mb-1 h-2 w-full overflow-hidden rounded-full bg-elevated">
          <div class="h-full bg-accent" :style="{ width: `${migration.progress.total_items > 0 ? Math.round((migration.progress.current_item / migration.progress.total_items) * 100) : 0}%` }"></div>
        </div>
        <span>{{ migration.progress.current_item }} / {{ migration.progress.total_items }}</span>
        · <span class="text-ok">{{ migration.progress.completed_count }} done</span>
        · <span class="text-error">{{ migration.progress.failed_count }} failed</span>
        · <span>{{ migration.progress.skipped_count }} skipped</span>
        <span v-if="migration.progress.current_action"> · {{ migration.progress.current_action }}</span>
      </div>
      <p v-if="blockReason && !running && !dryRunning" class="w-full text-xs text-ink-2" data-testid="multi-block-reason">{{ blockReason }}</p>
      <p v-if="dryRunError" class="w-full text-xs text-error" data-testid="multi-dry-error">{{ dryRunError }}</p>
      <div v-if="runWarning && !running" class="w-full rounded-lg border border-warn/40 bg-warn/10 px-3 py-2 text-xs text-warn" role="status" data-testid="multi-run-warning">
        {{ runWarning }}
      </div>
      <p v-if="runError" class="w-full text-xs text-error" data-testid="multi-run-error">{{ runError }}</p>
      <!-- Inline completion summary card with per-source rows -->
      <section
        v-if="!running && completedRuns.length > 0"
        aria-label="Recent run summary"
        class="w-full rounded-lg border border-line bg-lowest p-3"
        data-testid="multi-completion-summary"
      >
        <div class="mb-2 flex flex-wrap items-center gap-2 border-b border-line pb-2">
          <AppBadge :tone="summaryOutcome.tone" data-testid="multi-summary-status">{{ summaryOutcome.label }}</AppBadge>
          <span class="text-xs font-medium text-ink-2">Recent run summary</span>
        </div>
        <div class="divide-y divide-line">
          <div
            v-for="row in completedRuns"
            :key="row.key"
            class="flex flex-wrap items-center justify-between gap-2 py-2 text-xs tabular-nums"
            :data-testid="`multi-summary-row-${row.sourceAccountId}`"
          >
            <div class="flex flex-wrap items-center gap-2">
              <span class="font-medium text-ink">{{ row.sourceLabel }}</span>
              <span class="text-ink-2">
                {{ row.added }} added · {{ row.preexisting }} already there · {{ row.skipped }} skipped · {{ row.failed }} failed
              </span>
            </div>
            <div v-if="row.jobId" class="flex items-center gap-3">
              <button
                v-if="row.failed > 0"
                type="button"
                class="inline-flex min-h-8 items-center text-xs font-medium text-error hover:underline"
                :data-testid="`multi-view-failed-${row.sourceAccountId}`"
                @click="emitViewDetails(row, true)"
              >
                View failed items
              </button>
              <button
                type="button"
                class="inline-flex min-h-8 items-center text-xs font-medium text-accent-ink hover:underline"
                :data-testid="`multi-view-details-${row.sourceAccountId}`"
                @click="emitViewDetails(row, false)"
              >
                View details
              </button>
            </div>
          </div>
        </div>
      </section>
    </footer>
  </div>
</template>
