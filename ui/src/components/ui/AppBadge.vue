<script setup lang="ts">
/**
 * Small rounded badge for counts and states ("28,315 Tracks", "4 Pending",
 * "Online"). One look across screens; the tone carries the meaning, an
 * optional icon or dot never carries it alone.
 */
import AppIcon from './AppIcon.vue'
import type { IconName } from '@/design/icons'

withDefaults(
  defineProps<{
    tone?: 'neutral' | 'accent' | 'ok' | 'warn' | 'error' | 'info' | 'gold'
    icon?: IconName | null
    /** A pulsing dot for live states such as "File Logging Active". */
    live?: boolean
  }>(),
  { tone: 'neutral', icon: null, live: false },
)
</script>

<template>
  <span class="app-badge" :class="`app-badge--${tone}`">
    <span v-if="live" class="app-badge__dot" aria-hidden="true" />
    <AppIcon v-if="icon" :name="icon" size="xs" />
    <slot />
  </span>
</template>

<style scoped>
.app-badge {
  display: inline-flex;
  align-items: center;
  gap: var(--space-1);
  padding: 2px var(--space-2);
  border-radius: 9999px;
  border: 1px solid var(--badge-border);
  background: var(--badge-bg);
  color: var(--badge-fg);
  font-size: 11px;
  font-weight: 600;
  line-height: 16px;
  white-space: nowrap;
  font-variant-numeric: tabular-nums;
}
.app-badge--neutral { --badge-bg: var(--surface-2); --badge-border: var(--border); --badge-fg: var(--text-2); }
.app-badge--accent { --badge-bg: var(--accent-tint); --badge-border: color-mix(in srgb, var(--accent) 40%, transparent); --badge-fg: var(--accent-ink); }
.app-badge--ok { --badge-bg: color-mix(in srgb, var(--ok) 15%, transparent); --badge-border: color-mix(in srgb, var(--ok) 30%, transparent); --badge-fg: var(--ok); }
.app-badge--warn { --badge-bg: color-mix(in srgb, var(--warn) 15%, transparent); --badge-border: color-mix(in srgb, var(--warn) 30%, transparent); --badge-fg: var(--warn); }
.app-badge--error { --badge-bg: color-mix(in srgb, var(--error) 15%, transparent); --badge-border: color-mix(in srgb, var(--error) 30%, transparent); --badge-fg: var(--error); }
.app-badge--info { --badge-bg: color-mix(in srgb, var(--info) 15%, transparent); --badge-border: color-mix(in srgb, var(--info) 30%, transparent); --badge-fg: var(--info); }
.app-badge--gold { --badge-bg: color-mix(in srgb, var(--quality-gold) 15%, transparent); --badge-border: color-mix(in srgb, var(--quality-gold) 36%, transparent); --badge-fg: var(--quality-gold); }
.app-badge__dot {
  width: 6px;
  height: 6px;
  border-radius: 9999px;
  background: currentColor;
  animation: app-badge-pulse 2s ease-in-out infinite;
}
@keyframes app-badge-pulse { 50% { opacity: 0.4; } }
@media (prefers-reduced-motion: reduce) { .app-badge__dot { animation: none; } }
</style>
