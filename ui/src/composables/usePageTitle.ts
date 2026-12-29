import { onActivated, onBeforeUnmount, onDeactivated, toValue, watch, type MaybeRefOrGetter } from 'vue'
import { useRoute } from 'vue-router'
import { formatDocumentTitle } from '@/router/routeTitles'

/**
 * Reactively overrides `document.title` for views whose title depends on
 * asynchronous data (e.g. album or artist detail pages).
 *
 * Guards against stale updates by capturing the owning route path and ignoring
 * writes after unmount, `<KeepAlive>` deactivation, or navigation to another route.
 */
export function usePageTitle(source: MaybeRefOrGetter<string | null | undefined>): void {
  const route = useRoute()
  let owningPath = route?.path
  const owningName = route?.name
  let isActive = true

  function isOwnedActiveRoute(): boolean {
    if (!isActive) return false
    if (owningPath === undefined) return true
    const currentPath = route?.path
    if (currentPath === owningPath) return true
    // Reused detail views (e.g. /album/1 -> /album/2) keep the same route name
    // while updating params and path.
    if (owningName != null && route?.name === owningName) {
      owningPath = currentPath
      return true
    }
    return false
  }

  function applyTitle(rawTitle: string | null | undefined): void {
    if (typeof document === 'undefined') return
    if (!isOwnedActiveRoute()) return
    const trimmed = rawTitle?.trim()
    if (!trimmed) return
    document.title = formatDocumentTitle(trimmed)
  }

  watch(
    () => toValue(source),
    (nextTitle) => {
      applyTitle(nextTitle)
    },
    { immediate: true },
  )

  onActivated(() => {
    isActive = true
    owningPath = route?.path
    applyTitle(toValue(source))
  })

  onDeactivated(() => {
    isActive = false
  })

  onBeforeUnmount(() => {
    isActive = false
  })
}
