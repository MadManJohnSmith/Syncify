<script setup lang="ts">
/**
 * Shared confirmation (States & Modals "Confirmación destructiva / no
 * destructiva"). A destructive one shows the red tile and a solid red button
 * and can't be closed from the backdrop; an optional checkbox covers
 * "Don't ask again".
 */
import { computed } from 'vue'
import BaseModal from './BaseModal.vue'
import AppIcon from './AppIcon.vue'
import { ICONS, type IconName } from '@/design/icons'

const props = withDefaults(
  defineProps<{
    title: string
    titleId?: string
    message?: string
    confirmLabel?: string
    cancelLabel?: string
    tone?: 'default' | 'danger' | 'warning'
    icon?: IconName
    checkboxLabel?: string
    busy?: boolean
    /** An alert: one button, no Cancel. */
    hideCancel?: boolean
    layer?: 'modal' | 'dialog'
  }>(),
  { confirmLabel: 'Confirm', cancelLabel: 'Cancel', tone: 'default', busy: false, hideCancel: false, layer: 'modal' },
)

const open = defineModel<boolean>('open', { default: false })
const checked = defineModel<boolean>('checked', { default: false })
const emit = defineEmits<{ confirm: []; cancel: [] }>()

const iconName = computed<IconName>(() => {
  if (props.icon) return props.icon
  if (props.tone === 'danger') return ICONS.action.delete
  if (props.tone === 'warning') return ICONS.status.warning
  return ICONS.status.info
})

const focusCancel = computed(() => (props.tone === 'danger' || props.tone === 'warning') && !props.hideCancel)

function cancel() {
  open.value = false
  emit('cancel')
}
</script>

<template>
  <BaseModal
    v-model:open="open"
    :title="title"
    :title-id="titleId"
    size="sm"
    role="alertdialog"
    :layer="layer"
    :persistent="busy"
    :static-backdrop="tone === 'danger'"
    hide-close
    @close="emit('cancel')"
  >
    <template #icon>
      <span class="confirm-tile" :class="`is-${tone}`"><AppIcon :name="iconName" size="md" /></span>
    </template>
    <p v-if="message" class="confirm-message select-text">{{ message }}</p>
    <slot />
    <label v-if="checkboxLabel" class="confirm-check">
      <input v-model="checked" type="checkbox" />
      <span>{{ checkboxLabel }}</span>
    </label>
    <template #footer>
      <!-- X-69: danger and warning dialogs open on Cancel, so a stray Enter is safe. -->
      <button v-if="!hideCancel" type="button" class="confirm-button dialog-cancel" :disabled="busy" :data-autofocus="focusCancel ? '' : undefined" @click="cancel">{{ cancelLabel }}</button>
      <button
        type="button"
        class="confirm-button dialog-confirm"
        :class="tone === 'danger' ? 'is-danger' : 'is-primary'"
        :disabled="busy"
        :data-autofocus="focusCancel ? undefined : ''"
        @click="emit('confirm')"
      >{{ confirmLabel }}</button>
    </template>
  </BaseModal>
</template>

<style scoped>
.confirm-tile {
  flex-shrink: 0;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 36px;
  height: 36px;
  border-radius: var(--radius-md);
  border: 1px solid color-mix(in srgb, var(--accent) 30%, transparent);
  background: var(--accent-tint);
  color: var(--accent-ink);
}
.confirm-tile.is-danger {
  border-color: color-mix(in srgb, var(--error) 30%, transparent);
  background: color-mix(in srgb, var(--error) 15%, transparent);
  color: var(--error);
}
.confirm-tile.is-warning {
  border-color: color-mix(in srgb, var(--warn) 30%, transparent);
  background: color-mix(in srgb, var(--warn) 15%, transparent);
  color: var(--warn);
}
.confirm-message { font-size: 12px; line-height: 1.5; color: var(--text-2); white-space: pre-line; }
.confirm-check { display: flex; align-items: center; gap: var(--space-2); min-height: var(--target-min); margin-top: var(--space-2); font-size: 12px; color: var(--text-2); }
.confirm-check input { accent-color: var(--accent); }
.confirm-button {
  min-height: var(--target-min);
  padding: 0 var(--space-3-5);
  border-radius: var(--radius-md);
  border: 1px solid var(--border);
  background: var(--surface-lowest);
  font-size: 12px;
  font-weight: 500;
  color: var(--text-1);
}
.confirm-button:hover:not(:disabled) { background: var(--surface-2); }
.confirm-button:disabled { cursor: not-allowed; opacity: 0.6; }
.confirm-button.is-primary { background: var(--accent); border-color: var(--accent); color: var(--on-accent); }
.confirm-button.is-primary:hover:not(:disabled) { background: var(--accent-hover); }
.confirm-button.is-danger { background: var(--danger-solid); border-color: var(--danger-solid); color: var(--on-danger); }
.confirm-button.is-danger:hover:not(:disabled) { background: var(--danger-solid-hover); }
.confirm-button:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }
</style>
