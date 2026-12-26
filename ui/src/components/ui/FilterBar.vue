<script setup lang="ts">
/**
 * The app's filter card (06 · Downloads in Stitch), styled by
 * styles/filters.css: a tray of pills (icon + count) on the left and the
 * filter field plus any selects from the `controls` slot on the right. Every
 * view with filters uses this card, or its classes when it needs more.
 *
 * Single choice by default (a tablist moved with ← →). With `multiple`, the
 * pills are independent toggles (aria-pressed) and the model is an array.
 *
 * C-54: secondary selects go in the `more` slot, behind a "Filters (n)"
 * popover; `moreCount` is how many of them are in use.
 */
import { computed, nextTick, onBeforeUnmount, ref, watch } from 'vue'
import AppIcon from './AppIcon.vue'
import PopoverPanel from './PopoverPanel.vue'
import { ICONS, type IconName } from '@/design/icons'

export interface FilterOption {
  value: string
  label: string
  icon?: IconName
  /** Optional count, shown as "Label (1,234)". */
  count?: number | null
  disabled?: boolean
  /** Tooltip, for example why the pill is disabled. */
  title?: string
  /** data-testid of the pill, so views keep their tests. */
  testid?: string
}

const props = withDefaults(
  defineProps<{
    options?: FilterOption[]
    /** Accessible name of the pill group. */
    label: string
    multiple?: boolean
    searchable?: boolean
    searchPlaceholder?: string
    /** Accessible name of the field when the placeholder is short. */
    searchLabel?: string
    /** Width of the field; the standard is 12rem (Stitch w-48). */
    searchWidth?: string
    searchTestid?: string
    /** Filters of the `more` slot that differ from their default. */
    moreCount?: number
    /** Side of the trigger the popover lines up with. */
    moreAlign?: 'left' | 'right'
  }>(),
  {
    options: () => [],
    multiple: false,
    searchable: false,
    searchPlaceholder: 'Filter…',
    searchWidth: '12rem',
    searchTestid: undefined,
    moreCount: 0,
    moreAlign: 'right',
  },
)

const emit = defineEmits<{ 'clear-more': [] }>()

const moreOpen = ref(false)
const moreRoot = ref<HTMLElement | null>(null)
const moreTrigger = ref<HTMLButtonElement | null>(null)

function onOutsidePointer(event: Event) {
  if (!moreRoot.value?.contains(event.target as Node)) moreOpen.value = false
}

// The popover hangs from one edge of its button, so near a window edge it
// would be cut off: slide it back inside.
const VIEWPORT_GUTTER_PX = 8
const moreShift = ref(0)

async function keepMoreInViewport() {
  moreShift.value = 0
  await nextTick()
  const panel = moreRoot.value?.querySelector<HTMLElement>('.popover-panel')
  if (!panel) return
  const { left, right } = panel.getBoundingClientRect()
  const overflow = right - (document.documentElement.clientWidth - VIEWPORT_GUTTER_PX)
  // The left edge wins when the window is narrower than the popover.
  moreShift.value = Math.max(VIEWPORT_GUTTER_PX - left, Math.min(0, -overflow))
}

function stopWatchingMore() {
  document.removeEventListener('pointerdown', onOutsidePointer)
  window.removeEventListener('resize', keepMoreInViewport)
}

watch(moreOpen, async (open) => {
  if (open) {
    document.addEventListener('pointerdown', onOutsidePointer)
    window.addEventListener('resize', keepMoreInViewport)
    await keepMoreInViewport()
    moreRoot.value?.querySelector<HTMLElement>('.popover-body select, .popover-body input')?.focus()
  } else {
    stopWatchingMore()
    // Closing with the keyboard leaves focus on the body; give it back.
    if (document.activeElement === document.body || moreRoot.value?.contains(document.activeElement)) {
      moreTrigger.value?.focus()
    }
  }
})

onBeforeUnmount(stopWatchingMore)

const selected = defineModel<string | string[]>({ default: '' })
const query = defineModel<string>('query', { default: '' })

const fmt = new Intl.NumberFormat('en-US')
const labelled = computed(() =>
  props.options.map((o) => ({
    ...o,
    text: o.count === undefined || o.count === null ? o.label : `${o.label} (${fmt.format(o.count)})`,
  })),
)

function isOn(value: string): boolean {
  return Array.isArray(selected.value) ? selected.value.includes(value) : selected.value === value
}

function choose(value: string) {
  if (!props.multiple) {
    selected.value = value
    return
  }
  const current = Array.isArray(selected.value) ? selected.value : []
  selected.value = current.includes(value) ? current.filter((v) => v !== value) : [...current, value]
}

function onKey(event: KeyboardEvent, index: number) {
  if (props.multiple) return
  if (event.key !== 'ArrowRight' && event.key !== 'ArrowLeft') return
  const enabled = labelled.value.filter((o) => !o.disabled)
  if (!enabled.length) return
  const current = enabled.findIndex((o) => o.value === labelled.value[index].value)
  const step = event.key === 'ArrowRight' ? 1 : -1
  const next = enabled[(current + step + enabled.length) % enabled.length]
  selected.value = next.value
  const group = (event.currentTarget as HTMLElement).parentElement
  const target = Array.from(group?.querySelectorAll<HTMLElement>('[data-filter-value]') ?? [])
    .find((el) => el.dataset.filterValue === next.value)
  target?.focus()
  event.preventDefault()
}

function tabIndexFor(value: string, index: number): number | undefined {
  if (props.multiple) return undefined
  const anyOn = labelled.value.some((o) => isOn(o.value))
  return isOn(value) || (!anyOn && index === 0) ? 0 : -1
}
</script>

<template>
  <section class="filter-card" data-testid="filter-bar">
    <div class="filter-card__group">
      <div
        v-if="labelled.length"
        class="filter-tray"
        :role="multiple ? 'group' : 'tablist'"
        :aria-label="label"
      >
        <button
          v-for="(o, i) in labelled"
          :key="o.value"
          type="button"
          :role="multiple ? undefined : 'tab'"
          :data-filter-value="o.value"
          :data-testid="o.testid"
          :aria-selected="multiple ? undefined : isOn(o.value)"
          :aria-pressed="multiple ? isOn(o.value) : undefined"
          :tabindex="tabIndexFor(o.value, i)"
          :disabled="o.disabled"
          :title="o.title"
          class="filter-pill"
          @click="choose(o.value)"
          @keydown="onKey($event, i)"
        >
          <AppIcon v-if="o.icon" :name="o.icon" size="xs" />
          <span>{{ o.text }}</span>
        </button>
      </div>
      <slot name="pills" />
    </div>
    <div v-if="searchable || $slots.more || $slots.controls || $slots.trailing" class="filter-card__group">
      <div v-if="searchable" class="filter-search" :style="{ width: searchWidth }">
        <AppIcon :name="ICONS.library.filter" size="xs" class="filter-search__icon" />
        <input
          v-model="query"
          type="search"
          class="filter-field"
          :aria-label="searchLabel ?? searchPlaceholder"
          :placeholder="searchPlaceholder"
          :data-testid="searchTestid"
        />
        <button v-if="query" type="button" class="filter-search__clear" aria-label="Clear the filter text" @click="query = ''">
          <AppIcon :name="ICONS.nav.close" size="xs" />
        </button>
      </div>
      <div v-if="$slots.more" ref="moreRoot" class="filter-more">
        <button
          ref="moreTrigger"
          type="button"
          class="filter-chip target-min"
          data-testid="filter-more"
          aria-haspopup="dialog"
          :aria-expanded="moreOpen"
          :data-active="moreCount"
          @click="moreOpen = !moreOpen"
        >
          <AppIcon :name="ICONS.library.filter" size="xs" />
          <span>{{ moreCount ? `Filters (${moreCount})` : 'Filters' }}</span>
        </button>
        <PopoverPanel v-model:open="moreOpen" title="Filters" side="bottom" :align="moreAlign" close-label="Close filters" :shift="moreShift">
          <div class="filter-more__fields">
            <slot name="more" />
          </div>
          <template #footer>
            <button
              type="button"
              class="btn btn--compact btn--secondary"
              data-testid="filter-more-clear"
              :disabled="!moreCount"
              @click="emit('clear-more')"
            >Clear filters</button>
          </template>
        </PopoverPanel>
      </div>
      <slot name="controls" />
      <slot name="trailing" />
    </div>
  </section>
</template>

<style scoped>
.filter-more { position: relative; }
.filter-more__fields { display: flex; flex-direction: column; gap: var(--space-3); }
.filter-more__fields :deep(label) { display: flex; flex-direction: column; gap: var(--space-1); }
.filter-more__fields :deep(.filter-field) { max-width: none; width: 100%; }
</style>
