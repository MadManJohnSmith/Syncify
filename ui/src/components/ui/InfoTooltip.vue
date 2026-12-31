<script setup lang="ts">
/**
 * Accessible "?" help button wrapper over `AppTooltip`.
 * Uses a native focusable `<button type="button">` with a 32px/44px touch
 * target (`target-min`) compensated with negative margin so inline label rows
 * keep their compact height.
 */
import AppTooltip from './AppTooltip.vue'

withDefaults(
  defineProps<{
    /** Help text rendered inside the tooltip. */
    text: string
    /** Accessible name for the "?" button (e.g. "Help: ReplayGain mode"). */
    label: string
    /** Optional explicit id for `aria-describedby` wiring to a sibling control. */
    id?: string
    /** Prefix used when auto-generating an id. */
    idPrefix?: string
    /** Preferred side relative to the "?" button. */
    placement?: 'top' | 'bottom'
    /** Width utility class(es) for the tooltip surface. */
    widthClass?: string
  }>(),
  {
    id: undefined,
    idPrefix: 'info-tip',
    placement: 'top',
    widthClass: 'w-64',
  },
)
</script>

<template>
  <AppTooltip
    :id="id"
    :id-prefix="idPrefix"
    :text="text"
    :placement="placement"
    :width-class="widthClass"
  >
    <template #default="{ tooltipId, isOpen, open, triggerEvents }">
      <button
        type="button"
        class="inline-flex items-center justify-center target-min -my-2 -mx-2 rounded-full focus-visible:focus-ring cursor-help"
        :aria-label="label"
        :aria-describedby="tooltipId"
        v-on="triggerEvents"
        @click="open"
      >
        <span
          aria-hidden="true"
          :class="[
            'inline-flex items-center justify-center w-4 h-4 rounded-full text-[10px] font-bold transition-colors',
            isOpen
              ? 'bg-accent-soft text-accent-ink'
              : 'bg-elevated text-ink-2 hover:bg-accent-soft hover:text-accent-ink',
          ]"
        >?</span>
      </button>
    </template>
  </AppTooltip>
</template>
