/**
 * C-52: the grid/list choice of a tab, remembered between visits, and the
 * column count a virtualized card grid needs to chunk its items into rows.
 */
import { onBeforeUnmount, watch, type Ref } from 'vue'
import { usePersistedState } from './useAsyncState'

export type ViewMode = 'list' | 'grid'

/** Columns assumed until the container can be measured. */
const UNMEASURED_COLUMNS = 4

export function useViewMode(scope: string): Ref<ViewMode> {
  const mode = usePersistedState<ViewMode>(`view-mode:${scope}`, 'list')
  if (mode.value !== 'grid') mode.value = 'list'
  return mode
}

/** Keeps `columns` at 1 in list mode and at what fits the container in grid mode. */
export function useGridColumns(
  container: Ref<HTMLElement | null>,
  mode: Ref<ViewMode>,
  columns: Ref<number>,
  minCardWidth: number,
): void {
  let observer: ResizeObserver | null = null

  function measure() {
    if (mode.value !== 'grid') {
      columns.value = 1
      return
    }
    const width = container.value?.clientWidth ?? 0
    columns.value = width > 0 ? Math.max(1, Math.floor(width / minCardWidth)) : UNMEASURED_COLUMNS
  }

  watch(
    [container, mode],
    () => {
      observer?.disconnect()
      observer = null
      if (container.value && typeof ResizeObserver !== 'undefined') {
        // A KeepAlive-hidden view measures 0: keep the last real count.
        observer = new ResizeObserver(() => {
          if (container.value?.clientWidth) measure()
        })
        observer.observe(container.value)
      }
      measure()
    },
    { immediate: true, flush: 'post' },
  )

  onBeforeUnmount(() => observer?.disconnect())
}

export function chunkRows<T>(items: readonly T[], size: number): T[][] {
  const rows: T[][] = []
  for (let start = 0; start < items.length; start += size) rows.push(items.slice(start, start + size))
  return rows
}
