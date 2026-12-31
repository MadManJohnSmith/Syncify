<script setup lang="ts" generic="T extends object = Record<string, unknown>">
/**
 * Accessible HTML data table primitive enforcing WCAG 2.2 SC 1.3.1
 * (Info and Relationships):
 *  - Renders a required native `<caption>` (visually hidden with `sr-only` by
 *    default, or visible when `captionVisible` is true).
 *  - Renders every column header in `<thead>` as `<th scope="col">`.
 *  - Renders the primary identifying cell of each row as `<th scope="row">`
 *    while preserving native `display: table / table-row / table-cell`
 *    semantics and existing typography.
 */
import { computed, onBeforeUnmount, ref, watch, watchEffect } from 'vue'
import {
  findNearestScrollContainer,
  useElementHeightClearance,
  useScrollClearanceContext,
} from '@/composables/useScrollClearance'

export interface DataTableColumn<Row extends object = Record<string, unknown>> {
  key: string
  label: string
  align?: 'left' | 'center' | 'right'
  headerClass?: string
  cellClass?: string | ((row: Row, index: number) => string)
  cellTestid?: string
}

const props = withDefaults(
  defineProps<{
    /** Required accessible name rendered inside a native `<caption>`. */
    caption: string
    /** When true, renders the `<caption>` visibly instead of `sr-only`. */
    captionVisible?: boolean
    /** Classes applied to the `<caption>` when `captionVisible` is true. */
    captionClass?: string
    /** Typed column definitions rendered as `<th scope="col">` in `<thead>`. */
    columns: DataTableColumn<T>[]
    /** Optional data rows rendered automatically with `<th scope="row">` for `primaryColumn`. */
    rows?: T[]
    /** Key extractor for `rows` mode. */
    rowKey?: (row: T, index: number) => string | number
    /** Column key rendered as `<th scope="row">` in `rows` mode (defaults to first column). */
    primaryColumn?: string
    /** Sticky header (`sticky top-0`) on `<thead>`. */
    stickyHeader?: boolean
    /** Classes applied to `<thead>`. */
    theadClass?: string
    /** Classes applied to the header `<tr>`. */
    headerRowClass?: string
    /** Shared classes applied to every `<th scope="col">` in `<thead>`. */
    headerCellClass?: string
    /** Classes applied to `<tbody>`. */
    tbodyClass?: string
    /** Classes applied to each body `<tr>` in `rows` mode. */
    rowClass?: string | ((row: T, index: number) => string | string[])
    /** Additional HTML attributes (e.g. `data-testid`) applied to each body `<tr>` in `rows` mode. */
    rowAttrs?: (row: T, index: number) => Record<string, unknown>
  }>(),
  {
    captionVisible: false,
    captionClass: 'text-left text-xs font-semibold text-ink-2 pb-2',
    rows: undefined,
    rowKey: undefined,
    primaryColumn: undefined,
    stickyHeader: false,
    theadClass: undefined,
    headerRowClass: undefined,
    headerCellClass: undefined,
    tbodyClass: undefined,
    rowClass: undefined,
    rowAttrs: undefined,
  },
)

const emit = defineEmits<{
  'row-click': [row: T, index: number, event: MouseEvent]
}>()

const tableRef = ref<HTMLTableElement | null>(null)
const theadRef = ref<HTMLTableSectionElement | null>(null)
const scrollClearanceContext = useScrollClearanceContext()
const stickyClearanceId = Symbol('data-table-sticky-header')
const stickyHeaderClearance = useElementHeightClearance(theadRef, {
  active: () => props.stickyHeader,
  fallbackHeightPx: 44,
})

let boundScrollContainer: HTMLElement | null = null

function clearAncestorClearance() {
  if (boundScrollContainer) {
    boundScrollContainer.style.removeProperty('--scroll-clearance-top')
    boundScrollContainer = null
  }
}

watch(
  [() => props.stickyHeader, stickyHeaderClearance, tableRef],
  ([isSticky, clearance, tableEl]) => {
    if (scrollClearanceContext) {
      if (isSticky && clearance !== '0px') {
        scrollClearanceContext.registerTopClearance(stickyClearanceId, clearance)
      } else {
        scrollClearanceContext.unregisterTopClearance(stickyClearanceId)
      }
      return
    }

    if (!isSticky || clearance === '0px') {
      clearAncestorClearance()
      return
    }

    const container = findNearestScrollContainer(tableEl)
    if (boundScrollContainer && boundScrollContainer !== container) {
      clearAncestorClearance()
    }
    if (container) {
      container.style.setProperty('--scroll-clearance-top', clearance)
      boundScrollContainer = container
    }
  },
  { immediate: true, flush: 'post' },
)

onBeforeUnmount(() => {
  if (scrollClearanceContext) {
    scrollClearanceContext.unregisterTopClearance(stickyClearanceId)
  }
  clearAncestorClearance()
})

watchEffect(() => {
  if (import.meta.env.DEV && !props.caption.trim()) {
    console.warn('[DataTable] `caption` prop must be a non-empty string for WCAG 1.3.1 compliance.')
  }
})

const effectivePrimaryColumn = computed(() => props.primaryColumn ?? props.columns[0]?.key ?? '')

function alignClass(align?: 'left' | 'center' | 'right'): string {
  if (align === 'center') return 'text-center'
  if (align === 'right') return 'text-right'
  if (align === 'left') return 'text-left'
  return ''
}

function resolveRowKey(row: T, index: number): string | number {
  return props.rowKey ? props.rowKey(row, index) : index
}

function resolveRowClass(row: T, index: number): string | string[] | undefined {
  if (!props.rowClass) return undefined
  return typeof props.rowClass === 'function' ? props.rowClass(row, index) : props.rowClass
}

function resolveCellClass(col: DataTableColumn<T>, row: T, index: number): string {
  if (!col.cellClass) return ''
  return typeof col.cellClass === 'function' ? col.cellClass(row, index) : col.cellClass
}

const FONT_WEIGHT_RE = /\bfont-(?:thin|extralight|light|normal|medium|semibold|bold|extrabold|black)\b/
const TEXT_ALIGN_RE = /\btext-(?:left|center|right|justify|start|end)\b/

function rowHeaderClasses(col: DataTableColumn<T>, row: T, index: number): string[] {
  const custom = resolveCellClass(col, row, index)
  const classes: string[] = []
  if (!TEXT_ALIGN_RE.test(custom)) {
    classes.push(alignClass(col.align) || 'text-left')
  }
  if (!FONT_WEIGHT_RE.test(custom)) {
    classes.push('font-normal')
  }
  if (custom) {
    classes.push(custom)
  }
  return classes
}

function cellClasses(col: DataTableColumn<T>, row: T, index: number): string[] {
  const custom = resolveCellClass(col, row, index)
  const classes: string[] = []
  if (!TEXT_ALIGN_RE.test(custom) && col.align) {
    classes.push(alignClass(col.align))
  }
  if (custom) {
    classes.push(custom)
  }
  return classes
}

function fallbackCellValue(row: T, key: string): unknown {
  return (row as Record<string, unknown>)[key]
}
</script>

<template>
  <table ref="tableRef" class="w-full">
    <caption :class="captionVisible ? captionClass : 'sr-only'">
      {{ caption }}
    </caption>
    <thead ref="theadRef" :class="[theadClass, stickyHeader ? 'sticky top-0' : '']">
      <tr :class="headerRowClass">
        <th
          v-for="col in columns"
          :key="col.key"
          scope="col"
          :class="[headerCellClass, alignClass(col.align), col.headerClass]"
        >
          <slot :name="`header-${col.key}`" :column="col">
            {{ col.label }}
          </slot>
        </th>
      </tr>
    </thead>
    <tbody :class="tbodyClass">
      <template v-if="rows !== undefined">
        <tr
          v-for="(row, index) in rows"
          :key="resolveRowKey(row, index)"
          v-bind="rowAttrs ? rowAttrs(row, index) : undefined"
          :class="resolveRowClass(row, index)"
          @click="emit('row-click', row, index, $event)"
        >
          <slot name="row" :row="row" :index="index" :primary-column="effectivePrimaryColumn">
            <template v-for="col in columns" :key="col.key">
              <th
                v-if="col.key === effectivePrimaryColumn"
                scope="row"
                :class="rowHeaderClasses(col, row, index)"
                :data-testid="col.cellTestid"
              >
                <slot :name="`cell-${col.key}`" :row="row" :column="col" :index="index">
                  {{ fallbackCellValue(row, col.key) }}
                </slot>
              </th>
              <td
                v-else
                :class="cellClasses(col, row, index)"
                :data-testid="col.cellTestid"
              >
                <slot :name="`cell-${col.key}`" :row="row" :column="col" :index="index">
                  {{ fallbackCellValue(row, col.key) }}
                </slot>
              </td>
            </template>
          </slot>
        </tr>
      </template>
      <slot v-else :primary-column="effectivePrimaryColumn" />
    </tbody>
  </table>
</template>
