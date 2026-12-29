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
import AppBadge from '@/components/ui/AppBadge.vue'
import ServiceLogo from '@/components/ui/ServiceLogo.vue'
import { preflightMigration, migrationPreflightReason } from '@/api/migration'
import { formatAccountLabel } from '@/composables/useAccountsStatus'
import type { useMigration } from '@/composables/useMigration'
import type { Account, MigrationPreflightReport, MigrationOptions, ServiceStatus } from '@/api/types'

const props = defineProps<{
  accounts: Account[]
  statuses: ServiceStatus[]
  migration: ReturnType<typeof useMigration>
  supportedDestinations: string[]
}>()

const emit = defineEmits<{ (e: 'completed', jobIds: string[]): void }>()

type ContentId = 'favorites' | 'playlists' | 'albums' | 'artists'
const CONTENT: { id: ContentId; label: string; collection: string }[] = [
  { id: 'favorites', label: 'Favorites', collection: 'tracks' },
  { id: 'playlists', label: 'Playlists', collection: 'playlists' },
  { id: 'albums', label: 'Albums', collection: 'albums' },
  { id: 'artists', label: 'Artists', collection: 'artists' },
]

const sourceKey = (a: Account): string => `${a.service_name.toLowerCase()}:${a.id}`
const usable = (a: Account): boolean => !a.credentials_invalid

const sourceAccounts = computed(() => props.accounts.filter(usable))
const serviceGroups = computed(() => {
  const groups = new Map<string, Account[]>()
  for (const account of sourceAccounts.value) {
    const id = account.service_name.toLowerCase()
    groups.set(id, [...(groups.get(id) ?? []), account])
  }
  return [...groups].map(([id, accounts]) => ({ id, accounts }))
})

const selected = ref<string[]>([])
const content = reactive<Record<string, ContentId[]>>({})
const destinationId = ref<number | null>(null)
const destination = computed(() => props.accounts.find(a => a.id === destinationId.value && usable(a)) ?? null)
const destinationChoices = computed(() =>
  sourceAccounts.value.filter(a => props.supportedDestinations.map(d => d.toLowerCase()).includes(a.service_name.toLowerCase())),
)

function contentFor(key: string): ContentId[] {
  return (content[key] ??= ['favorites', 'playlists'])
}
function toggleContent(key: string, id: ContentId): void {
  const list = contentFor(key)
  content[key] = list.includes(id) ? list.filter(c => c !== id) : [...list, id]
}
function toggleSource(account: Account): void {
  const key = sourceKey(account)
  selected.value = selected.value.includes(key) ? selected.value.filter(k => k !== key) : [...selected.value, key]
}
function selectAllConnected(): void {
  selected.value = sourceAccounts.value.filter(a => !isDestination(a)).map(sourceKey)
}
function clearSelection(): void {
  selected.value = []
}
function quickToggle(id: ContentId): void {
  const keys = selected.value.length ? selected.value : []
  const everyHas = keys.length > 0 && keys.every(k => contentFor(k).includes(id))
  for (const key of keys) {
    content[key] = everyHas ? contentFor(key).filter(c => c !== id) : [...new Set([...contentFor(key), id])]
  }
}

function isDestination(account: Account): boolean {
  return destinationId.value === account.id
}

/** El destino declara qué colecciones acepta; el resto no se envía. */
function destinationCollections(): Set<string> {
  const cap = props.migration.capabilities.value.find(c => c.service.toLowerCase() === destination.value?.service_name.toLowerCase())
  return new Set((cap?.collections ?? []).filter(cell => cell.supported).map(cell => cell.collection as string))
}

interface Pair {
  key: string
  account: Account
  collections: string[]
}
const pairs = computed<Pair[]>(() => {
  if (!destination.value) return []
  const supported = destinationCollections()
  return selected.value
    .map(key => ({ key, account: sourceAccounts.value.find(a => sourceKey(a) === key) }))
    .filter((p): p is { key: string; account: Account } => !!p.account && !isDestination(p.account))
    .map(p => {
      const collections = CONTENT.filter(c => contentFor(p.key).includes(c.id) && supported.has(c.collection)).map(c => c.collection)
      // M-13: las playlists se rellenan con las pistas transferidas; como en el
      // asistente, pedir Playlists sin Favorites también lleva las pistas.
      if (collections.includes('playlists') && !collections.includes('tracks') && supported.has('tracks')) collections.unshift('tracks')
      return { key: p.key, account: p.account, collections }
    })
})
const emptyPairs = computed(() => pairs.value.filter(p => p.collections.length === 0))

const manifest = computed(() => {
  const services = new Set(pairs.value.map(p => p.account.service_name.toLowerCase()))
  const totals = { tracks: 0, playlists: 0, favorites: 0 }
  for (const status of props.statuses) {
    if (!services.has(status.name.toLowerCase())) continue
    totals.tracks += status.library_count
    totals.playlists += status.playlists_count
    totals.favorites += status.favorites_count
  }
  return { ...totals, items: totals.tracks + totals.playlists + totals.favorites, services: services.size }
})

const OPTIONS: MigrationOptions = { ...props.migration.defaultOptions }

// Preflight por par (esquema, credenciales y capacidades) — bloquea con su motivo.
const preflight = reactive<Record<string, MigrationPreflightReport | null>>({})
const preflightError = ref<string | null>(null)
let preflightSeq = 0
async function runPreflight(): Promise<void> {
  const seq = ++preflightSeq
  preflightError.value = null
  for (const key of Object.keys(preflight)) delete preflight[key]
  if (!destination.value) return
  for (const pair of pairs.value) {
    if (pair.collections.length === 0) continue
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
  pairs.value.length > 0 && !preflightBlock.value && pairs.value.every(p => p.collections.length === 0 || preflight[p.key]?.ready === true),
)

// Dry run por par + confirmación explícita.
interface DryRun {
  total: number
  matched: number
  unmatched: number
}
const dryRuns = reactive<Record<string, DryRun>>({})
const dryRunError = ref<string | null>(null)
const dryRunning = ref(false)
const confirmed = ref(false)

function invalidateRun(): void {
  for (const key of Object.keys(dryRuns)) delete dryRuns[key]
  dryRunError.value = null
  confirmed.value = false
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
  if (!destination.value || dryRunning.value) return
  invalidateRun()
  dryCancelRequested.value = false
  dryRunning.value = true
  try {
    for (const pair of pairs.value) {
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
const runStates = reactive<Record<string, RunState>>({})
const running = ref(false)
const runError = ref<string | null>(null)
const jobIds = ref<string[]>([])

const blockReason = computed<string | null>(() => {
  if (!destination.value) return 'Choose a destination account.'
  if (pairs.value.length === 0) return 'Select at least one source account.'
  if (emptyPairs.value.length > 0) return 'A selected source has no content the destination accepts.'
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
  jobIds.value = []
  cancelRequested.value = false
  for (const pair of pairs.value) runStates[pair.key] = 'queued'
  const failed: string[] = []
  const reasons: string[] = []
  for (const pair of pairs.value) {
    if (cancelRequested.value) {
      runStates[pair.key] = 'cancelled'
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
      runStates[pair.key] = finishedState()
      if (runStates[pair.key] === 'failed') failed.push(formatAccountLabel(pair.account))
      jobIds.value.push(jobId)
    } else {
      runStates[pair.key] = 'failed'
      failed.push(formatAccountLabel(pair.account))
      if (props.migration.startError?.value) reasons.push(`${formatAccountLabel(pair.account)}: ${props.migration.startError.value}`)
    }
  }
  running.value = false
  if (failed.length > 0) {
    runError.value = `Could not migrate: ${failed.join(', ')}. The other sources were migrated.`
    if (reasons.length > 0) runError.value += ` ${reasons.join(' · ')}`
  }
  if (jobIds.value.length > 0) emit('completed', jobIds.value)
}

const routeLabel = computed(() => {
  if (!destination.value || pairs.value.length === 0) return 'No route yet'
  const sources = [...new Set(pairs.value.map(p => p.account.service_name))].join(' + ')
  return `${sources} → ${destination.value.service_name}`
})
const sourceCount = (id: string): number => serviceGroups.value.find(g => g.id === id)?.accounts.length ?? 0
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
      <span class="ml-auto flex items-center gap-2 text-xs text-ink-2">
        Quick toggle:
        <button
          v-for="c in CONTENT"
          :key="c.id"
          type="button"
          class="btn btn--compact btn--secondary"
          :data-testid="`multi-quick-${c.id}`"
          @click="quickToggle(c.id)"
        >{{ c.label }}</button>
      </span>
    </div>

    <div class="grid gap-4 lg:grid-cols-[minmax(0,2fr)_minmax(0,1fr)]">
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
              <h3 class="font-semibold capitalize text-ink">{{ group.id.replace('_', ' ') }}</h3>
              <p class="text-xs text-ink-2">{{ sourceCount(group.id) }} account(s) connected</p>
            </div>
          </header>
          <div class="space-y-2">
            <div
              v-for="account in group.accounts"
              :key="account.id"
              class="rounded-lg border p-2"
              :class="selected.includes(sourceKey(account)) ? 'border-accent/50 bg-accent-soft' : 'border-line bg-lowest'"
            >
              <label class="flex items-center gap-2 text-sm text-ink">
                <input
                  type="checkbox"
                  :checked="selected.includes(sourceKey(account))"
                  :disabled="isDestination(account)"
                  :data-testid="`multi-source-${account.id}`"
                  @change="toggleSource(account)"
                >
                <span class="truncate">{{ formatAccountLabel(account) }}</span>
                <span v-if="isDestination(account)" class="ml-auto text-xs text-ink-2">Destination</span>
              </label>
              <div v-if="selected.includes(sourceKey(account))" class="mt-2 flex flex-wrap gap-2">
                <label v-for="c in CONTENT" :key="c.id" class="flex items-center gap-1 text-xs text-ink-2">
                  <input
                    type="checkbox"
                    :checked="contentFor(sourceKey(account)).includes(c.id)"
                    :data-testid="`multi-content-${account.id}-${c.id}`"
                    @change="toggleContent(sourceKey(account), c.id)"
                  >
                  {{ c.label }}
                </label>
              </div>
              <p v-if="runStates[sourceKey(account)]" class="mt-1 text-xs text-ink-2" :data-testid="`multi-run-${account.id}`">
                {{ RUN_LABEL[runStates[sourceKey(account)]] }}
              </p>
              <p v-else-if="dryRuns[sourceKey(account)]" class="mt-1 text-xs text-ink-2" :data-testid="`multi-dry-${account.id}`">
                Dry run: {{ dryRuns[sourceKey(account)].matched }} matched · {{ dryRuns[sourceKey(account)].unmatched }} unmatched
                of {{ dryRuns[sourceKey(account)].total }}
              </p>
            </div>
          </div>
        </article>
      </section>

      <aside class="space-y-4" aria-label="Migration summary and target">
        <section class="rounded-xl border border-line bg-surface p-4" aria-label="Selected manifest" data-testid="multi-manifest">
          <h3 class="mb-2 text-xs font-semibold uppercase tracking-wide text-ink-2">Selected manifest</h3>
          <div class="grid grid-cols-3 gap-2 text-center tabular-nums">
            <div class="rounded-lg border border-line p-2"><p class="text-xs text-ink-2">Tracks</p><p class="font-semibold text-ink" data-testid="multi-manifest-tracks">{{ manifest.tracks }}</p></div>
            <div class="rounded-lg border border-line p-2"><p class="text-xs text-ink-2">Playlists</p><p class="font-semibold text-ink" data-testid="multi-manifest-playlists">{{ manifest.playlists }}</p></div>
            <div class="rounded-lg border border-line p-2"><p class="text-xs text-ink-2">Favorites</p><p class="font-semibold text-ink" data-testid="multi-manifest-favorites">{{ manifest.favorites }}</p></div>
          </div>
          <p class="mt-2 text-xs text-ink-2">Service totals, one count per service. Tracks already in the destination are skipped by the engine as each source migrates.</p>
        </section>

        <section class="rounded-xl border border-line bg-surface p-4" aria-label="Destination target">
          <div class="mb-2 flex items-center justify-between">
            <h3 class="text-xs font-semibold uppercase tracking-wide text-ink-2">Destination target</h3>
            <span v-if="preflightPassed" class="text-xs text-ok" data-testid="multi-preflight-ok">Preflight passed</span>
            <span v-else-if="preflightBlock" class="text-xs text-error" data-testid="multi-preflight-block">{{ preflightBlock }}</span>
          </div>
          <p v-if="destinationChoices.length === 0" class="text-sm text-ink-2">No connected account can receive a migration.</p>
          <label
            v-for="account in destinationChoices"
            :key="account.id"
            class="mb-2 flex items-center gap-2 rounded-lg border p-2 text-sm text-ink"
            :class="destinationId === account.id ? 'border-accent/60 bg-accent-soft' : 'border-line'"
          >
            <input
              v-model="destinationId"
              type="radio"
              name="multi-destination"
              :value="account.id"
              :data-testid="`multi-destination-${account.id}`"
            >
            <span class="truncate">{{ account.service_name }} · {{ formatAccountLabel(account) }}</span>
          </label>
        </section>
      </aside>
    </div>

    <footer class="mt-4 flex flex-wrap items-center gap-3 rounded-xl border border-line bg-surface p-4">
      <button type="button" class="btn btn--secondary" data-testid="multi-dry-run" :disabled="pairs.length === 0 || !!preflightBlock || dryRunning || running" @click="runDryRun">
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
      <!-- M-14: el progreso del origen en curso, con los conteos reales del backend. -->
      <div v-if="running" class="w-full text-xs text-ink-2" data-testid="multi-progress">
        <div class="h-1.5 w-full rounded-full bg-elevated overflow-hidden mb-1">
          <div class="h-full bg-accent" :style="{ width: `${migration.progress.total_items > 0 ? Math.round((migration.progress.current_item / migration.progress.total_items) * 100) : 0}%` }"></div>
        </div>
        <span>{{ migration.progress.current_item }} / {{ migration.progress.total_items }}</span>
        · <span class="text-ok">{{ migration.progress.completed_count }} done</span>
        · <span class="text-error">{{ migration.progress.failed_count }} failed</span>
        · <span>{{ migration.progress.skipped_count }} skipped</span>
        <span v-if="migration.progress.current_action"> · {{ migration.progress.current_action }}</span>
      </div>
      <p v-if="blockReason && !running" class="w-full text-xs text-ink-2" data-testid="multi-block-reason">{{ blockReason }}</p>
      <p v-if="dryRunError" class="w-full text-xs text-error" data-testid="multi-dry-error">{{ dryRunError }}</p>
      <p v-if="runError" class="w-full text-xs text-error" data-testid="multi-run-error">{{ runError }}</p>
    </footer>
  </div>
</template>
