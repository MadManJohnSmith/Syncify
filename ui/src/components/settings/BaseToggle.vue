<template>
  <!--
    Role "switch" on a real <button>: the browser gives Enter/Space activation
    and the assistive name for free, which a click-only <div> did not.
  -->
  <button
    type="button"
    role="switch"
    :aria-checked="checked"
    :aria-label="accessibleName"
    :aria-describedby="tooltip ? tooltipId : undefined"
    :disabled="disabled"
    :data-testid="testId"
    :class="[
      'group/toggle w-full min-h-8 flex items-center justify-between py-1 text-left rounded-lg focus-visible:focus-ring cursor-pointer disabled:opacity-60 disabled:cursor-not-allowed'
    ]"
    @click="!disabled && $emit('click')"
  >
    <span class="pr-8 pointer-events-none">
      <span class="inline-flex items-center gap-2 text-sm font-medium text-ink">
        <span>{{ title }}</span>
        <span
          v-if="tooltip"
          class="relative group/toggle-tip inline-flex items-center pointer-events-auto"
        >
          <span
            class="inline-flex items-center justify-center w-4 h-4 rounded-full bg-elevated text-ink-2 group-hover/toggle-tip:bg-accent-soft group-hover/toggle-tip:text-accent-ink text-[10px] font-bold cursor-help transition-colors"
          >?</span>
          <span
            :id="tooltipId"
            role="tooltip"
            class="absolute left-1/2 -translate-x-1/2 bottom-full mb-2 hidden group-hover/toggle-tip:block group-focus-visible/toggle:block z-40 w-64 p-2 text-xs font-normal normal-case text-ink bg-surface border border-line rounded-lg shadow-xl pointer-events-none"
          >
            {{ tooltip }}
          </span>
        </span>
      </span>
      <span v-if="subtitle" class="block text-xs text-ink-2 mt-0.5">{{ subtitle }}</span>
    </span>
    <span
      aria-hidden="true"
      class="relative inline-block w-10 h-5 align-middle select-none transition duration-200 ease-in pointer-events-none shrink-0"
    >
      <span
        :class="[
          'base-toggle__thumb absolute block w-5 h-5 rounded-full border-4 transition-all duration-200 ease-in',
          checked ? 'right-0 bg-on-accent border-accent is-checked' : 'left-0 bg-surface border-line-strong'
        ]"
      />
      <span
        :class="[
          'base-toggle__track block overflow-hidden h-5 rounded-full transition-colors duration-200 ease-in',
          checked ? 'bg-accent is-checked' : 'bg-elevated'
        ]"
      />
    </span>
  </button>
</template>
<script setup lang="ts">
import { computed } from 'vue'
import { nextTooltipId } from './tooltipId'

const props = withDefaults(
  defineProps<{
    title: string
    subtitle?: string
    tooltip?: string
    checked: boolean
    disabled?: boolean
    testId?: string
  }>(),
  {
    subtitle: '',
    tooltip: '',
    disabled: false,
    testId: 'settings-toggle',
  }
)

defineEmits(['click'])

const tooltipId = nextTooltipId('toggle-tip')

// The visual switch carries no text of its own, so the whole row is folded into
// the accessible name; otherwise a screen reader announces only "switch".
const accessibleName = computed(() =>
  props.subtitle ? `${props.title}. ${props.subtitle}` : props.title
)
</script>
<style scoped>
@media (forced-colors: active) {
  .base-toggle__track {
    border: 1px solid ButtonText;
    background-color: Canvas;
  }

  .base-toggle__track.is-checked {
    border-color: Highlight;
    background-color: Highlight;
  }

  .base-toggle__thumb {
    border-color: ButtonText;
    background-color: ButtonText;
  }

  .base-toggle__thumb.is-checked {
    border-color: Highlight;
    background-color: HighlightText;
  }
}
</style>