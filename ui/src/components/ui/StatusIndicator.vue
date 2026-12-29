<script lang="ts">
import { ICONS, type IconName } from '@/design/icons'

export type StatusTone = 'ok' | 'warn' | 'error' | 'info' | 'neutral'

export const STATUS_TONE_ICONS: Record<StatusTone, IconName> = {
  ok: ICONS.status.success,
  warn: ICONS.status.warning,
  error: ICONS.status.error,
  info: ICONS.status.info,
  neutral: ICONS.status.offline,
}
</script>

<script setup lang="ts">
/**
 * Shared accessible status indicator pairing semantic tones with distinct
 * Material Symbols shapes (`ICONS.status`) and explicit text or `role="img"`
 * labels (WCAG 2.2 SC 1.4.1 & SC 1.3.1).
 */
import { computed } from 'vue'
import AppIcon from './AppIcon.vue'
import type { IconSize } from '@/design/icons'

const props = withDefaults(
  defineProps<{
    tone?: StatusTone
    label: string
    showLabel?: boolean
    size?: IconSize
    icon?: IconName
  }>(),
  {
    tone: 'neutral',
    showLabel: true,
    size: 'xs',
    icon: undefined,
  },
)

const resolvedIcon = computed<IconName>(() => props.icon ?? STATUS_TONE_ICONS[props.tone])
</script>

<template>
  <span
    class="status-indicator"
    :class="`status-indicator--${tone}`"
    :data-status-tone="tone"
    :role="showLabel ? undefined : 'img'"
    :aria-label="showLabel ? undefined : label"
    :title="showLabel ? undefined : label"
  >
    <AppIcon :name="resolvedIcon" :size="size" class="status-indicator__icon" />
    <span v-if="showLabel" class="status-indicator__label">{{ label }}</span>
  </span>
</template>

<style scoped>
.status-indicator {
  display: inline-flex;
  align-items: center;
  gap: var(--space-1);
  color: var(--status-fg);
  font-size: 11px;
  font-weight: 600;
  line-height: 16px;
  white-space: nowrap;
}
.status-indicator--ok { --status-fg: var(--ok); }
.status-indicator--warn { --status-fg: var(--warn); }
.status-indicator--error { --status-fg: var(--error); }
.status-indicator--info { --status-fg: var(--info); }
.status-indicator--neutral { --status-fg: var(--text-2); }
.status-indicator__icon {
  color: currentColor;
}
@media (forced-colors: active) {
  .status-indicator {
    color: CanvasText;
  }
}
</style>
