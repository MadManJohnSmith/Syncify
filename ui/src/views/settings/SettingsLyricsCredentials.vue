<template>
  <section class="space-y-4" data-testid="lyrics-source-credentials">
    <h3 class="text-lg font-semibold text-gray-900 dark:text-white pb-2 border-b border-gray-200 dark:border-border-dark">Source Credentials</h3>
    <p class="text-sm text-text-secondary">
      Credentials are stored encrypted and never sent back to the interface: only the mask is shown.
      The probe reports whether the source answers, is missing its credential, or is unavailable.
    </p>

    <div
      v-for="source in sources"
      :key="source.providerId"
      class="rounded-lg border border-gray-200 dark:border-border-dark p-4 space-y-3"
      :data-testid="`lyrics-credential-${source.providerId}`"
    >
      <div class="flex items-center justify-between gap-3">
        <div>
          <div class="font-medium text-gray-900 dark:text-white">{{ source.label }}</div>
          <div class="text-xs text-text-secondary">{{ source.hint }}</div>
        </div>
        <span
          class="text-xs px-2 py-1 rounded-full"
          :class="source.requiresCredential
            ? 'bg-amber-100 text-amber-800 dark:bg-amber-900/30 dark:text-amber-300'
            : 'bg-gray-100 text-gray-600 dark:bg-white/5 dark:text-gray-400'"
        >
          {{ source.requiresCredential ? 'Required' : 'Optional' }}
        </span>
      </div>

      <div class="flex items-center gap-2 text-sm">
        <span class="material-symbols-outlined text-[18px]" :class="statusIconClass(source.providerId)">
          {{ statusIcon(source.providerId) }}
        </span>
        <span class="text-text-secondary" :data-testid="`credential-status-${source.providerId}`">
          {{ statusLabel(source.providerId) }}
        </span>
      </div>

      <div class="flex flex-col sm:flex-row gap-2">
        <input
          :id="`credential-input-${source.providerId}`"
          v-model="drafts[source.providerId]"
          type="password"
          autocomplete="off"
          spellcheck="false"
          :placeholder="source.requiresCredential ? 'Paste credential' : 'Paste optional token'"
          :data-testid="`credential-input-${source.providerId}`"
          class="flex-1 px-3 py-2 bg-white dark:bg-surface-dark border border-gray-300 dark:border-gray-600 rounded-lg text-gray-900 dark:text-white text-sm"
          @change="save(source.providerId)"
        />
        <button
          type="button"
          :disabled="busy[source.providerId] !== undefined || statuses[source.providerId]?.source !== 'settings'"
          :data-testid="`clear-credential-${source.providerId}`"
          class="px-3 py-2 bg-white dark:bg-surface-dark border border-gray-200 dark:border-border-dark text-gray-700 dark:text-gray-300 rounded-lg text-sm font-medium disabled:opacity-50 disabled:cursor-not-allowed"
          @click="clear(source.providerId)"
        >
          Clear
        </button>
        <button
          type="button"
          :disabled="busy[source.providerId] !== undefined && busy[source.providerId] !== 'save'"
          :data-testid="`test-source-${source.providerId}`"
          class="px-3 py-2 bg-white dark:bg-surface-dark border border-gray-200 dark:border-border-dark text-gray-700 dark:text-gray-300 rounded-lg text-sm font-medium disabled:opacity-50 disabled:cursor-not-allowed"
          @click="test(source.providerId)"
        >
          Test source
        </button>
      </div>

      <p
        v-if="errors[source.providerId]"
        class="text-sm text-red-600 dark:text-red-400"
        role="alert"
        :data-testid="`credential-error-${source.providerId}`"
      >
        {{ errors[source.providerId] }}
      </p>

      <p
        v-if="probes[source.providerId]"
        class="text-sm"
        :class="probeClass(probes[source.providerId]!.status)"
        :data-testid="`probe-status-${source.providerId}`"
      >
        {{ probeLabel(probes[source.providerId]!) }}
      </p>
    </div>
  </section>
</template>

<script setup lang="ts">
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
  return error instanceof Error ? error.message : String(error)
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
  if (!status) return 'text-gray-400'
  return status.configured ? 'text-emerald-500' : 'text-amber-500'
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
  if (status === 'ok') return 'text-emerald-600 dark:text-emerald-400'
  if (status === 'missing_credential') return 'text-amber-600 dark:text-amber-400'
  return 'text-red-600 dark:text-red-400'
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
    errors.value[providerId] = 'A credential cannot contain spaces or line breaks.'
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
