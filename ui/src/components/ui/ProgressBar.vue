<script setup lang="ts">
/**
 * Shared linear progress bar for downloads, sync jobs, and task panels.
 * Uses CSS tokens from `styles/tokens.css` and `styles/main.css` so track
 * height, motion, and tone cascade from a single place across every theme.
 */
import { computed } from 'vue'

const props = withDefaults(
  defineProps<{
    value?: number
    indeterminate?: boolean
    tone?: 'accent' | 'ok' | 'warn' | 'error' | 'info'
    size?: 'sm' | 'md'
    label?: string
    showPercent?: boolean
  }>(),
  {
    value: 0,
    indeterminate: false,
    tone: 'accent',
    size: 'md',
    label: undefined,
    showPercent: false,
  },
)

const clampedValue = computed(() => {
  const numeric = Number.isFinite(props.value) ? props.value : 0
  return Math.min(100, Math.max(0, Math.round(numeric)))
})
</script>

<template>
  <div class="progress-wrap">
    <div
      class="progress-track"
      :class="[`is-${size}`, `is-${tone}`]"
      role="progressbar"
      aria-valuemin="0"
      aria-valuemax="100"
      :aria-valuenow="indeterminate ? undefined : clampedValue"
      :aria-label="label"
    >
      <div
        class="progress-fill"
        :class="{ 'is-indeterminate': indeterminate }"
        :style="indeterminate ? undefined : { width: `${clampedValue}%` }"
      />
    </div>
    <span v-if="showPercent && !indeterminate" class="progress-percent">
      {{ clampedValue }}%
    </span>
  </div>
</template>

<style scoped>
.progress-wrap {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  width: 100%;
}

.progress-track {
  position: relative;
  flex: 1;
  min-width: 0;
  height: var(--progress-track-h);
  border-radius: 9999px;
  background: var(--surface-lowest);
  overflow: hidden;
  --progress-color: var(--accent);
}

.progress-track.is-sm {
  height: var(--progress-track-h-sm);
}

.progress-track.is-ok {
  --progress-color: var(--ok);
}

.progress-track.is-warn {
  --progress-color: var(--warn);
}

.progress-track.is-error {
  --progress-color: var(--error);
}

.progress-track.is-info {
  --progress-color: var(--info);
}

.progress-fill {
  height: 100%;
  border-radius: 9999px;
  background: var(--progress-color);
  transition: width var(--motion-progress) var(--motion-ease);
}

.progress-fill.is-indeterminate {
  width: 35%;
  animation: progress-slide 1.2s var(--motion-ease) infinite;
}

.progress-percent {
  flex-shrink: 0;
  font-size: 11px;
  font-weight: 600;
  line-height: 14px;
  color: var(--text-2);
  font-variant-numeric: tabular-nums;
}

@keyframes progress-slide {
  0% {
    transform: translateX(-100%);
  }
  100% {
    transform: translateX(300%);
  }
}

@media (prefers-reduced-motion: reduce) {
  .progress-fill {
    transition: none;
  }
  .progress-fill.is-indeterminate {
    width: 100%;
    opacity: 0.6;
    animation: none;
  }
}
</style>
