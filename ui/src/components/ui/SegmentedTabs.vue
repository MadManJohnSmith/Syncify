<script setup lang="ts">
/**
 * Accessible segmented tab strip (pill tray or underline tabs) with roving
 * tabindex and ArrowLeft/ArrowRight/Home/End keyboard navigation.
 */
import { computed } from 'vue'
import AppIcon from './AppIcon.vue'
import type { IconName } from '@/design/icons'

export interface SegmentedTabItem {
  value: string
  label: string
  icon?: IconName
  count?: number | null
  disabled?: boolean
  testid?: string
}

const props = withDefaults(
  defineProps<{
    items: SegmentedTabItem[]
    label: string
    variant?: 'pill' | 'underline'
  }>(),
  {
    variant: 'pill',
  },
)

const model = defineModel<string>({ required: true })

const numberFmt = new Intl.NumberFormat('en-US')

const formattedItems = computed(() =>
  props.items.map((item) => ({
    ...item,
    displayCount:
      item.count === undefined || item.count === null
        ? null
        : numberFmt.format(item.count),
  })),
)

function tabIndexFor(item: SegmentedTabItem): number {
  if (item.disabled) return -1
  const selectedEnabled = props.items.find(
    (entry) => entry.value === model.value && !entry.disabled,
  )
  if (selectedEnabled) return item.value === selectedEnabled.value ? 0 : -1
  const firstEnabled = props.items.find((entry) => !entry.disabled)
  return firstEnabled && item.value === firstEnabled.value ? 0 : -1
}

function selectValue(value: string, event?: KeyboardEvent) {
  model.value = value
  const container = (event?.currentTarget as HTMLElement | null)?.parentElement
  const target = Array.from(
    container?.querySelectorAll<HTMLElement>('[data-tab-value]') ?? [],
  ).find((el) => el.dataset.tabValue === value)
  target?.focus()
}

function onKeydown(event: KeyboardEvent, index: number) {
  const enabled = props.items.filter((item) => !item.disabled)
  if (!enabled.length) return
  const current = props.items[index]
  const currentPos = Math.max(
    0,
    enabled.findIndex((item) => item.value === current?.value),
  )

  let nextItem: SegmentedTabItem | undefined
  if (event.key === 'ArrowRight') {
    nextItem = enabled[(currentPos + 1) % enabled.length]
  } else if (event.key === 'ArrowLeft') {
    nextItem = enabled[(currentPos - 1 + enabled.length) % enabled.length]
  } else if (event.key === 'Home') {
    nextItem = enabled[0]
  } else if (event.key === 'End') {
    nextItem = enabled[enabled.length - 1]
  } else {
    return
  }

  event.preventDefault()
  selectValue(nextItem.value, event)
}
</script>

<template>
  <div
    class="segmented-tabs"
    :class="`is-${variant}`"
    role="tablist"
    :aria-label="label"
  >
    <button
      v-for="(item, index) in formattedItems"
      :key="item.value"
      type="button"
      role="tab"
      class="segmented-tab target-min"
      :data-tab-value="item.value"
      :data-testid="item.testid"
      :aria-selected="model === item.value"
      :tabindex="tabIndexFor(item)"
      :disabled="item.disabled"
      @click="model = item.value"
      @keydown="onKeydown($event, index)"
    >
      <AppIcon v-if="item.icon" :name="item.icon" size="xs" />
      <span>{{ item.label }}</span>
      <span v-if="item.displayCount !== null" class="segmented-tab__count">
        {{ item.displayCount }}
      </span>
    </button>
  </div>
</template>

<style scoped>
.segmented-tabs.is-pill {
  display: inline-flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-1);
  padding: var(--space-1);
  border-radius: 9999px;
  background: var(--surface-lowest);
  border: 1px solid var(--border);
}

.segmented-tabs.is-underline {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-1);
  border-bottom: 1px solid var(--border);
}

.segmented-tab {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: var(--space-1);
  min-height: var(--target-min);
  padding: var(--space-1) var(--space-3-5);
  font-size: 12px;
  font-weight: 600;
  line-height: 16px;
  color: var(--text-2);
  white-space: nowrap;
  cursor: pointer;
  transition: color var(--motion-fast) var(--motion-ease),
    background-color var(--motion-fast) var(--motion-ease),
    border-color var(--motion-fast) var(--motion-ease);
}

.segmented-tabs.is-pill .segmented-tab {
  border-radius: 9999px;
  border: 1px solid transparent;
}

.segmented-tabs.is-pill .segmented-tab:hover:not(:disabled) {
  color: var(--text-1);
  background: var(--surface-2);
}

.segmented-tabs.is-pill .segmented-tab[aria-selected='true'] {
  background: var(--accent);
  border-color: var(--accent);
  color: var(--on-accent);
  box-shadow: var(--shadow-elev-1);
}

.segmented-tabs.is-underline .segmented-tab {
  margin-bottom: -1px;
  border-bottom: 2px solid transparent;
}

.segmented-tabs.is-underline .segmented-tab:hover:not(:disabled) {
  color: var(--text-1);
}

.segmented-tabs.is-underline .segmented-tab[aria-selected='true'] {
  color: var(--accent);
  border-bottom-color: var(--accent);
}

.segmented-tab:disabled {
  opacity: 0.45;
  cursor: not-allowed;
}

.segmented-tab:focus-visible {
  outline: none;
  box-shadow: var(--focus-ring);
}

.segmented-tab__count {
  font-size: 11px;
  font-variant-numeric: tabular-nums;
}
</style>
