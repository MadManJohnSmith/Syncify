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
    size?: 'xs' | 'sm' | 'md'
    label?: string
    showPercent?: boolean
    trackTestid?: string
    fillTestid?: string
  }>(),
  {
    value: 0,
    indeterminate: false,
    tone: 'accent',
    size: 'md',
    label: undefined,
    showPercent: false,
    trackTestid: undefined,
    fillTestid: undefined,
  },
)

const clampedRawValue = computed(() => {
  const numeric = Number.isFinite(props.value) ? props.value : 0
  return Math.min(100, Math.max(0, numeric))
})

const clampedValue = computed(() => Math.round(clampedRawValue.value))
</script>

<template>
  <span class="progress-wrap">
    <span
      class="progress-track"
      :class="[`is-${size}`, `is-${tone}`]"
      role="progressbar"
      aria-valuemin="0"
      aria-valuemax="100"
      :aria-valuenow="indeterminate ? undefined : clampedValue"
      :aria-label="label"
      :data-testid="trackTestid"
    >
      <span
        class="progress-fill"
        :class="{ 'is-indeterminate': indeterminate }"
        :style="indeterminate ? undefined : { width: `${clampedRawValue}%` }"
        :data-testid="fillTestid"
      />
    </span>
    <span v-if="showPercent && !indeterminate" class="progress-percent">
      {{ clampedValue }}%
    </span>
  </span>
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
  display: block;
  flex: 1;
  min-width: 0;
  height: var(--progress-track-h);
  border-radius: 9999px;
  background: var(--surface-lowest);
  overflow: hidden;
  --progress-color: var(--accent);
}

.progress-track.is-xs {
  height: 4px;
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
  display: block;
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

@media (forced-colors: active) {
  .progress-track {
    border: 1px solid ButtonBorder;
    background: Canvas;
  }

  .progress-fill,
  .progress-fill.is-indeterminate {
    forced-color-adjust: none;
    background: Highlight;
  }
}
</style>
