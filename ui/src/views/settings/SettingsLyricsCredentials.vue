<template>
  <section id="lyrics-credentials" class="space-y-4" data-testid="lyrics-source-credentials">
    <h3 class="text-lg font-semibold text-ink pb-2 border-b border-line">Source Credentials</h3>
    <p class="text-sm text-ink-2">
      Credentials are stored encrypted and never sent back to the interface: only the mask is shown.
      The probe reports whether the source answers, is missing its credential, or is unavailable.
    </p>

    <div
      v-for="source in sources"
      :key="source.providerId"
      class="rounded-lg border border-line bg-surface p-4 space-y-3"
      :data-testid="`lyrics-credential-${source.providerId}`"
    >
      <div class="flex items-center justify-between gap-3">
        <div class="flex items-center gap-3 min-w-0">
          <ServiceLogo :service="source.providerId" size="lg" />
          <div class="min-w-0">
            <div class="font-medium text-ink">{{ source.label }}</div>
            <div class="text-xs text-ink-2">{{ source.hint }}</div>
          </div>
        </div>
        <span
          class="text-xs px-2 py-1 rounded-full"
          :class="source.requiresCredential
            ? 'bg-warn/10 text-ink border border-warn/30'
            : 'bg-elevated text-ink-2'"
        >
          {{ source.requiresCredential ? 'Required' : 'Optional' }}
        </span>
      </div>

      <div class="flex items-center gap-2 text-sm">
        <span class="material-symbols-outlined text-[18px]" :class="statusIconClass(source.providerId)">
          {{ statusIcon(source.providerId) }}
        </span>
        <span class="text-ink-2" :data-testid="`credential-status-${source.providerId}`">
          {{ statusLabel(source.providerId) }}
        </span>
      </div>

      <div class="flex flex-col sm:flex-row gap-2">
        <input
          :id="`credential-input-${source.providerId}`"
          v-model="drafts[source.providerId]"
          type="password"
          :aria-label="`${source.label} credential`"
          :aria-required="source.requiresCredential || undefined"
          :aria-invalid="Boolean(errors[source.providerId]) || undefined"
          :aria-describedby="errors[source.providerId] ? `credential-error-${source.providerId}` : undefined"
          autocomplete="off"
          spellcheck="false"
          :placeholder="source.requiresCredential ? 'Paste credential' : 'Paste optional token'"
          :data-testid="`credential-input-${source.providerId}`"
          :class="[
            'flex-1 min-h-8 px-3 py-2 bg-shell border rounded-lg text-ink text-sm placeholder:text-ink-3',
            errors[source.providerId] ? 'border-error' : 'border-line',
          ]"
          @change="save(source.providerId)"
        />
        <button
          type="button"
          :disabled="busy[source.providerId] !== undefined || statuses[source.providerId]?.source !== 'settings'"
          :data-testid="`clear-credential-${source.providerId}`"
          class="btn btn--secondary"
          @click="clear(source.providerId)"
        >
          Clear
        </button>
        <button
          type="button"
          :disabled="busy[source.providerId] !== undefined && busy[source.providerId] !== 'save'"
          :data-testid="`test-source-${source.providerId}`"
          class="btn btn--secondary"
          @click="test(source.providerId)"
        >
          Test source
        </button>
      </div>

      <div aria-live="assertive" aria-atomic="true">
        <p
          v-if="errors[source.providerId]"
          :id="`credential-error-${source.providerId}`"
          class="text-sm text-error"
          role="alert"
          :data-testid="`credential-error-${source.providerId}`"
        >
          {{ errors[source.providerId] }}
        </p>
      </div>

      <div aria-live="polite" aria-atomic="true">
        <p
          v-if="probes[source.providerId]"
          class="text-sm"
          :class="probeClass(probes[source.providerId]!.status)"
          role="status"
          aria-live="polite"
          :data-testid="`probe-status-${source.providerId}`"
        >
          {{ probeLabel(probes[source.providerId]!) }}
        </p>
      </div>
    </div>
  </section>
</template>

<script setup lang="ts">
import { formatActionError } from '@/composables/useActionError'
import { onMounted, reactive, ref } from 'vue'
import {
  LYRICS_CREDENTIAL_SOURCES,
  clearLyricsSourceCredential,
  getLyricsSourceCredentialStatus,
  saveLyricsSourceCredential,
  testLyricsSource,
} from '@/api/lyricsCredentials'
import { reportSaveError } from '@/api/saveStatus'
import type { LyricsSourceCredentialStatus, LyricsSourceProbe } from '@/api/types'
import ServiceLogo from '@/components/ui/ServiceLogo.vue'

type BusyKind = 'save' | 'clear' | 'test'

const sources = LYRICS_CREDENTIAL_SOURCES
const statuses = ref<Record<string, LyricsSourceCredentialStatus | null>>({})
const drafts = ref<Record<string, string>>({})
const probes = ref<Record<string, LyricsSourceProbe | null>>({})
const errors = ref<Record<string, string | null>>({})
const busy = reactive<Record<string, BusyKind | undefined>>({})
// «Test source» pulsado justo después de pegar: el campo guarda al perder el
// foco y la sonda tiene que esperar a esa escritura.
const pendingSaves: Record<string, Promise<void> | undefined> = {}

function messageOf(error: unknown): string {
  return formatActionError(error)
}

async function loadStatus(providerId: string) {
  try {
    statuses.value[providerId] = await getLyricsSourceCredentialStatus(providerId)
    errors.value[providerId] = null
  } catch (error) {
    statuses.value[providerId] = null
    errors.value[providerId] = messageOf(error)
  }
}

function statusLabel(providerId: string): string {
  const status = statuses.value[providerId]
  if (!status) return 'Status unavailable'
  if (status.source === 'settings') return `Saved · ${status.masked ?? '••••'}`
  if (status.source === 'env') return `From environment · ${status.masked ?? '••••'}`
  return status.credential_required ? 'Not configured (required)' : 'Not configured (optional)'
}

function statusIcon(providerId: string): string {
  const status = statuses.value[providerId]
  if (!status) return 'help'
  return status.configured ? 'check_circle' : 'error'
}

function statusIconClass(providerId: string): string {
  const status = statuses.value[providerId]
  if (!status) return 'text-ink-3'
  return status.configured ? 'text-ok' : 'text-warn'
}

function probeLabel(probe: LyricsSourceProbe): string {
  if (probe.status === 'ok') return 'Probe OK: the source answered as expected.'
  if (probe.status === 'missing_credential') {
    return 'Missing credential: save one above (or set the documented environment variable).'
  }
  return probe.detail
    ? `Source unavailable: ${probe.detail}`
    : 'Source unavailable: the source did not answer or rejected the credential.'
}

function probeClass(status: LyricsSourceProbe['status']): string {
  if (status === 'ok') return 'text-ok'
  if (status === 'missing_credential') return 'text-warn'
  return 'text-error'
}

function save(providerId: string): Promise<void> {
  const write = persist(providerId)
  pendingSaves[providerId] = write
  return write
}

/** Guarda al perder el foco o con Enter; un campo vacío no borra nada. */
async function persist(providerId: string) {
  const credential = (drafts.value[providerId] ?? '').trim()
  if (!credential) {
    errors.value[providerId] = null
    return
  }
  if (/\s/.test(credential)) {
    errors.value[providerId] = 'A credential cannot contain spaces or line breaks. Paste the token without whitespace.'
    reportSaveError(errors.value[providerId]!)
    return
  }
  busy[providerId] = 'save'
  try {
    statuses.value[providerId] = await saveLyricsSourceCredential(providerId, credential)
    drafts.value[providerId] = ''
    probes.value[providerId] = null
    errors.value[providerId] = null
  } catch (error) {
    errors.value[providerId] = messageOf(error)
  } finally {
    busy[providerId] = undefined
  }
}

async function clear(providerId: string) {
  busy[providerId] = 'clear'
  try {
    statuses.value[providerId] = await clearLyricsSourceCredential(providerId)
    drafts.value[providerId] = ''
    probes.value[providerId] = null
    errors.value[providerId] = null
  } catch (error) {
    errors.value[providerId] = messageOf(error)
  } finally {
    busy[providerId] = undefined
  }
}

async function test(providerId: string) {
  await pendingSaves[providerId]
  busy[providerId] = 'test'
  try {
    probes.value[providerId] = await testLyricsSource(providerId)
    errors.value[providerId] = null
  } catch (error) {
    probes.value[providerId] = null
    errors.value[providerId] = messageOf(error)
  } finally {
    busy[providerId] = undefined
  }
}

onMounted(async () => {
  await Promise.all(sources.map(source => loadStatus(source.providerId)))
})
</script>
