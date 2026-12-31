<script setup lang="ts">
/**
 * Contextual bulk-selection bar shown while one or more rows are selected.
 * Sits cleanly in the current surface palette using centralized tokens.
 */
import { computed, onUnmounted, watch } from 'vue'
import AppBadge from './AppBadge.vue'
import { useLiveAnnouncer } from '@/composables/useLiveAnnouncer'

defineOptions({ inheritAttrs: false })

const props = withDefaults(
  defineProps<{
    count: number
    label?: string
    clearLabel?: string
    regionLabel?: string
    testid?: string
    showCountBadge?: boolean
  }>(),
  {
    label: undefined,
    clearLabel: 'Clear',
    regionLabel: 'Selection actions',
    testid: 'selection-bar',
    showCountBadge: true,
  },
)

const emit = defineEmits<{ clear: [] }>()

const summary = computed(() => props.label || `${props.count} selected`)
const { announcePolite, announcePoliteDebounced, cancelDebouncedAnnouncement } = useLiveAnnouncer()
const announceKey = `selection-bar:${props.testid}`

watch(
  [() => props.count, summary],
  ([nextCount, nextSummary], prev) => {
    const prevCount = prev?.[0] ?? 0
    if (nextCount > 0) {
      if (prevCount === 0) {
        cancelDebouncedAnnouncement(announceKey)
        announcePolite(nextSummary)
      } else {
        announcePoliteDebounced(announceKey, nextSummary)
      }
    } else if (prevCount > 0) {
      cancelDebouncedAnnouncement(announceKey)
      announcePolite('Selection cleared')
    }
  },
  { immediate: true },
)

onUnmounted(() => {
  cancelDebouncedAnnouncement(announceKey)
})
</script>

<template>
  <Transition name="selection-slide">
    <div
      v-if="count > 0"
      v-bind="$attrs"
      class="selection-bar"
      role="region"
      :aria-label="regionLabel"
      :data-testid="testid"
    >
      <div class="selection-bar__info">
        <AppBadge v-if="showCountBadge" tone="accent">{{ count }}</AppBadge>
        <span class="selection-bar__label">{{ summary }}</span>
        <slot name="meta" />
      </div>
      <div class="selection-bar__actions">
        <slot name="actions" />
        <button
          type="button"
          class="btn btn--ghost btn--compact target-min"
          @click="emit('clear')"
        >
          {{ clearLabel }}
        </button>
      </div>
    </div>
  </Transition>
</template>

<style scoped>
.selection-bar {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-3);
  padding: var(--space-2) var(--space-3-5);
  border-radius: var(--selection-bar-radius);
  border: 1px solid var(--border-strong);
  background: var(--surface-2);
  color: var(--text-1);
  box-shadow: var(--shadow-pop);
}

.selection-bar__info {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  min-width: 0;
}

.selection-bar__label {
  font-size: 12px;
  font-weight: 600;
  color: var(--text-1);
  white-space: nowrap;
}

.selection-bar__actions {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-2);
}

.selection-slide-enter-active,
.selection-slide-leave-active {
  transition: opacity var(--motion-fast) var(--motion-ease),
    transform var(--motion-fast) var(--motion-ease);
}

.selection-slide-enter-from,
.selection-slide-leave-to {
  opacity: 0;
  transform: translateY(8px);
}

@media (prefers-reduced-motion: reduce) {
  .selection-slide-enter-active,
  .selection-slide-leave-active {
    transition: none;
  }
}
</style>
