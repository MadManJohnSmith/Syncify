<template>
  <section
    v-if="groups.length > 0"
    class="download-failure-groups px-8 py-3 shrink-0 border-t border-gray-200 dark:border-border-dark"
    data-testid="failure-causes"
    aria-label="Failed downloads by reason"
  >
    <div class="flex flex-wrap items-center gap-2">
      <h2 class="text-[11px] font-bold uppercase tracking-wider text-text-secondary mr-1">Problems</h2>
      <button
        v-for="group in groups"
        :key="group.cause"
        type="button"
        :data-testid="`cause-${group.cause}`"
        :aria-pressed="activeCause === group.cause"
        :class="[filterPill, activeCause === group.cause ? filterPillOn : filterPillOff, 'text-amber-600 dark:text-amber-400']"
        @click="$emit('select', group.cause)"
      >
        <span class="material-symbols-outlined text-[15px]" aria-hidden="true">{{ CAUSE_ICON[group.cause] }}</span>
        {{ group.label }}
        <strong class="font-bold tabular-nums">{{ group.count.toLocaleString() }}</strong>
      </button>
      <span class="flex-1"></span>
      <button
        v-if="!activeGroup && networkGroup"
        type="button"
        data-testid="retry-cause"
        :class="compactSecondaryButton"
        :disabled="busy"
        @click="$emit('retry', networkGroup.classes)"
      >
        Retry network failures ({{ networkGroup.count.toLocaleString() }})
      </button>
      <button
        type="button"
        data-testid="retry-all-failed"
        :class="compactSecondaryButton"
        :disabled="busy"
        @click="$emit('retry-all')"
      >
        <span class="material-symbols-outlined text-[16px]" aria-hidden="true">refresh</span>
        Retry all failed
      </button>
    </div>

    <!-- Qué pasó y qué hacer con el grupo elegido. -->
    <div
      v-if="activeGroup"
      class="mt-3 flex flex-wrap items-center gap-x-6 gap-y-2 rounded-xl border border-gray-200 dark:border-border-dark bg-white dark:bg-surface-dark px-4 py-3 text-xs"
      data-testid="cause-detail"
    >
      <div class="min-w-[260px] flex-1">
        <h3 class="text-sm font-semibold text-gray-900 dark:text-white">
          {{ activeGroup.label }} · {{ activeGroup.count.toLocaleString() }} track{{ activeGroup.count === 1 ? '' : 's' }}
        </h3>
        <p class="mt-1 text-gray-700 dark:text-gray-300" data-testid="cause-what">{{ guide.what }}</p>
        <p class="text-text-secondary" data-testid="cause-todo">{{ guide.todo }}</p>
      </div>
      <div class="flex flex-wrap items-center gap-2">
        <template v-for="(action, index) in guide.actions" :key="action">
          <button
            v-if="action === 'retry'"
            type="button"
            data-testid="retry-cause"
            :class="index === 0 ? compactPrimaryButton : compactSecondaryButton"
            :disabled="busy"
            @click="$emit('retry', activeGroup.classes)"
          >
            Retry these ({{ activeGroup.count.toLocaleString() }})
          </button>
          <button
            v-else
            type="button"
            :data-testid="`cause-action-${action}`"
            :class="index === 0 ? compactPrimaryButton : compactSecondaryButton"
            @click="$emit('action', action, activeGroup.cause)"
          >
            {{ GROUP_ACTION_LABEL[action] }}
          </button>
        </template>
      </div>
    </div>
  </section>
</template>

<script setup lang="ts">
import { computed } from 'vue'
import { CAUSE_GUIDE, type FailureAction, type FailureCause, type FailureCauseCount } from '@/utils/downloadFailure'
import { compactPrimaryButton, compactSecondaryButton, filterPill, filterPillOff, filterPillOn } from '@/utils/uiClasses'

/**
 * Los fallos agrupados por motivo, con el texto humano del grupo elegido y la
 * acción que corresponde: reintentar, revisar las coincidencias, reconectar la
 * cuenta o cambiar la calidad. El reintento actúa sobre toda la cola (las
 * clases del grupo), no solo sobre las filas cargadas.
 */
const props = defineProps<{
  groups: FailureCauseCount[]
  activeCause: FailureCause | null
  busy?: boolean
}>()

defineEmits<{
  (e: 'select', cause: FailureCause): void
  (e: 'retry', classes: string[]): void
  (e: 'retry-all'): void
  (e: 'action', action: FailureAction, cause: FailureCause): void
}>()

const CAUSE_ICON: Record<FailureCause, string> = {
  auth: 'lock',
  account: 'manage_accounts',
  identity: 'rule',
  quality: 'high_quality',
  no_source: 'search_off',
  network: 'wifi_off',
  timeout: 'timer_off',
  verification: 'gpp_maybe',
  disk: 'folder_off',
  other: 'error',
}

const GROUP_ACTION_LABEL: Record<Exclude<FailureAction, 'retry'>, string> = {
  accounts: 'Open Accounts',
  search: 'Search library',
  settings: 'Download settings',
  review: 'Review matches',
}

const activeGroup = computed(() => props.groups.find((group) => group.cause === props.activeCause) ?? null)
const networkGroup = computed(() => props.groups.find((group) => group.cause === 'network') ?? null)
const guide = computed(() => CAUSE_GUIDE[props.activeCause ?? 'other'])
</script>
