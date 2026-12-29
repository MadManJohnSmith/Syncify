import { START_LOCATION, type Router } from 'vue-router'
import { useLiveAnnouncer } from '@/composables/useLiveAnnouncer'

declare module 'vue-router' {
  interface RouteMeta {
    title?: string
    libraryTab?: 'albums' | 'artists' | 'duplicates'
  }
}

export const APP_TITLE = 'Syncify'

export function formatDocumentTitle(title?: string | null): string {
  const trimmed = title?.trim()
  return trimmed ? `${trimmed} - ${APP_TITLE}` : APP_TITLE
}

/**
 * Registers a single `router.afterEach` hook that synchronously updates
 * `document.title` and politely announces client-side route transitions via
 * `useLiveAnnouncer` (skipping initial boot and collapsing rapid redirects).
 */
export function installRouteTitleSync(router: Router): () => void {
  const { announcePolite } = useLiveAnnouncer()
  let announceSeq = 0

  return router.afterEach((to, from, failure) => {
    if (failure) return

    const pageTitle = typeof to.meta?.title === 'string' ? to.meta.title.trim() : ''
    if (typeof document !== 'undefined') {
      document.title = formatDocumentTitle(pageTitle)
    }

    const isInitialNavigation = from === START_LOCATION || from.matched.length === 0
    if (isInitialNavigation || !pageTitle || to.fullPath === from.fullPath) {
      return
    }

    const seq = ++announceSeq
    queueMicrotask(() => {
      if (seq === announceSeq) {
        announcePolite(pageTitle)
      }
    })
  })
}
