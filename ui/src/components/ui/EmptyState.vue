<script setup lang="ts">
/**
 * Shared empty state (States & Modals 4.3/4.4).
 *
 * The difference that matters is meaning, not looks: **filtered** (there is
 * data, none of it passes) offers to clear the filter; **empty** (nothing yet)
 * offers to create or connect. Every view uses this one instead of its own.
 */
import { computed } from 'vue'
import AppIcon from './AppIcon.vue'
import { ICONS, type IconName } from '@/design/icons'

const props = withDefaults(
  defineProps<{
    title: string
    hint?: string
    kind?: 'empty' | 'filtered'
    icon?: IconName
    actionLabel?: string
    secondaryLabel?: string
    compact?: boolean
  }>(),
  { kind: 'empty', compact: false },
)

defineEmits<{ action: []; secondary: [] }>()

const iconName = computed<IconName>(() =>
  props.icon ?? (props.kind === 'filtered' ? ICONS.library.clearFilter : ICONS.nav.library),
)
</script>

<template>
  <div class="empty-state" :class="{ 'is-compact': compact }" role="status">
    <span class="empty-tile"><AppIcon :name="iconName" size="lg" /></span>
    <p class="empty-title">{{ title }}</p>
    <p v-if="hint" class="empty-hint">{{ hint }}</p>
    <div v-if="actionLabel || secondaryLabel || $slots.actions" class="empty-actions">
      <slot name="actions">
        <button v-if="actionLabel" type="button" class="empty-button is-primary" @click="$emit('action')">
          {{ actionLabel }}
        </button>
        <button v-if="secondaryLabel" type="button" class="empty-button" @click="$emit('secondary')">
          {{ secondaryLabel }}
        </button>
      </slot>
    </div>
  </div>
</template>

<style scoped>
.empty-state {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: var(--space-2-5);
  padding: var(--space-8) var(--space-4);
  text-align: center;
}
.empty-state.is-compact { gap: var(--space-2); padding: var(--space-4); }
.empty-tile {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 44px;
  height: 44px;
  border-radius: var(--radius-lg);
  border: 1px solid var(--border);
  background: var(--surface-1);
  color: var(--text-2);
}
.is-compact .empty-tile { width: 32px; height: 32px; border-radius: var(--radius-md); }
.empty-title { font-size: 13px; font-weight: 600; color: var(--text-1); }
.empty-hint { max-width: 300px; font-size: 12px; line-height: 1.45; color: var(--text-2); }
.empty-actions { display: flex; flex-wrap: wrap; justify-content: center; gap: var(--space-2); margin-top: var(--space-1); }
.empty-button {
  min-height: var(--target-min);
  padding: 0 var(--space-3);
  border-radius: var(--radius-md);
  border: 1px solid var(--border);
  background: var(--surface-lowest);
  font-size: 12px;
  font-weight: 500;
  color: var(--text-1);
}
.empty-button:hover { background: var(--surface-2); }
.empty-button.is-primary { background: var(--accent); border-color: var(--accent); color: var(--on-accent); }
.empty-button.is-primary:hover { background: var(--accent-hover); }
.empty-button:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }
</style>
