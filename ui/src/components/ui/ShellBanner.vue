<script setup lang="ts">
/**
 * Shared inline banner for screen-level notices (offline state, migration
 * status, warnings, errors, or helpful context) built strictly on theme tokens.
 */
import { computed } from 'vue'
import AppIcon from './AppIcon.vue'
import { ICONS, type IconName } from '@/design/icons'

const props = withDefaults(
  defineProps<{
    tone?: 'info' | 'ok' | 'warn' | 'error' | 'accent'
    icon?: IconName
    title?: string
    dismissible?: boolean
    dismissLabel?: string
  }>(),
  {
    tone: 'info',
    icon: undefined,
    title: undefined,
    dismissible: false,
    dismissLabel: 'Dismiss',
  },
)

const emit = defineEmits<{ dismiss: [] }>()

const resolvedIcon = computed<IconName>(() => {
  if (props.icon) return props.icon
  if (props.tone === 'ok') return ICONS.status.success
  if (props.tone === 'warn') return ICONS.status.warning
  if (props.tone === 'error') return ICONS.status.error
  return ICONS.status.info
})

const role = computed(() => (props.tone === 'error' ? 'alert' : 'status'))
</script>

<template>
  <div class="shell-banner" :class="`is-${tone}`" :role="role">
    <span class="shell-banner__icon" aria-hidden="true">
      <AppIcon :name="resolvedIcon" size="md" />
    </span>
    <div class="shell-banner__content">
      <p v-if="title" class="shell-banner__title">{{ title }}</p>
      <div class="shell-banner__body">
        <slot />
      </div>
    </div>
    <div v-if="$slots.actions || dismissible" class="shell-banner__actions">
      <slot name="actions" />
      <button
        v-if="dismissible"
        type="button"
        class="shell-banner__dismiss target-min"
        :aria-label="dismissLabel"
        @click="emit('dismiss')"
      >
        <AppIcon :name="ICONS.nav.close" size="sm" />
      </button>
    </div>
  </div>
</template>

<style scoped>
.shell-banner {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-3);
  padding: var(--space-2-5) var(--space-3-5);
  border-radius: var(--radius-md);
  border: 1px solid color-mix(in srgb, var(--banner-tone) 32%, transparent);
  background: color-mix(in srgb, var(--banner-tone) 12%, transparent);
  color: var(--text-1);
  --banner-tone: var(--info);
}

.shell-banner.is-ok {
  --banner-tone: var(--ok);
}

.shell-banner.is-warn {
  --banner-tone: var(--warn);
}

.shell-banner.is-error {
  --banner-tone: var(--error);
}

.shell-banner.is-accent {
  --banner-tone: var(--accent);
}

.shell-banner__icon {
  flex-shrink: 0;
  display: inline-flex;
  color: var(--banner-tone);
}

.shell-banner__content {
  flex: 1;
  min-width: 0;
}

.shell-banner__title {
  font-size: 13px;
  font-weight: 600;
  line-height: 1.35;
  color: var(--text-1);
}

.shell-banner__body {
  font-size: 12px;
  line-height: 1.45;
  color: var(--text-2);
}

.shell-banner__actions {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-2);
}

.shell-banner__dismiss {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: var(--target-min);
  height: var(--target-min);
  border-radius: var(--radius-md);
  color: var(--text-2);
}

.shell-banner__dismiss:hover {
  background: var(--surface-2);
  color: var(--text-1);
}

.shell-banner__dismiss:focus-visible {
  outline: none;
  box-shadow: var(--focus-ring);
}
</style>
