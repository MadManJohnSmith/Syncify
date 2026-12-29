import { ref, readonly, type App, type ComponentPublicInstance } from 'vue'
import type { RouteLocationNormalized, Router } from 'vue-router'
import { formatActionError } from '@/composables/useActionError'
import { redactSecretString, useLogs } from '@/composables/useLogs'
import { useToast, type ToastAction } from '@/composables/useToast'
import { routeTitleFor } from '@/components/shell/navigation'

export type CapturedViewErrorKind = 'view-render' | 'route-load'

export interface CapturedViewError {
  kind: CapturedViewErrorKind
  error: unknown
  message: string
  detail: string
  routePath: string
  routeTitle: string
  targetLocation?: string
  info?: string
  timestamp: number
}

const DEDUPE_WINDOW_MS = 1000
const MAX_SIGNATURE_ENTRIES = 64
const BENIGN_ERROR_PATTERNS: readonly RegExp[] = [
  /ResizeObserver loop limit exceeded/i,
  /ResizeObserver loop completed with undelivered notifications/i,
]
const CHUNK_LOAD_ERROR_PATTERNS: readonly RegExp[] = [
  /Failed to fetch dynamically imported module/i,
  /Importing a module script failed/i,
  /error loading dynamically imported module/i,
  /Loading chunk [\w-]+ failed/i,
  /ChunkLoadError/i,
  /Unable to preload CSS/i,
]

const routeLoadErrorState = ref<CapturedViewError | null>(null)
const handledErrorObjects = new WeakSet<object>()
const recentErrorSignatures = new Map<string, number>()

let isReporting = false

export const routeLoadError = readonly(routeLoadErrorState)

function getErrorSignature(error: unknown): string {
  if (typeof error === 'string') return `str:${error}`
  if (error instanceof Error) return `err:${error.name}:${error.message}`
  if (error && typeof error === 'object') {
    const rec = error as Record<string, unknown>
    return `obj:${String(rec.name ?? '')}:${String(rec.message ?? rec.error ?? '')}`
  }
  return `val:${String(error)}`
}

function pruneExpiredSignatures(now: number): void {
  if (recentErrorSignatures.size <= MAX_SIGNATURE_ENTRIES) return
  for (const [sig, ts] of recentErrorSignatures) {
    if (now - ts > DEDUPE_WINDOW_MS) {
      recentErrorSignatures.delete(sig)
    }
  }
}

export function markErrorHandled(error: unknown): void {
  if (error && typeof error === 'object') {
    handledErrorObjects.add(error)
  }
  const now = Date.now()
  recentErrorSignatures.set(getErrorSignature(error), now)
  pruneExpiredSignatures(now)
}

export function isErrorHandled(error: unknown): boolean {
  if (error && typeof error === 'object' && handledErrorObjects.has(error)) {
    return true
  }
  const ts = recentErrorSignatures.get(getErrorSignature(error))
  if (ts !== undefined && Date.now() - ts <= DEDUPE_WINDOW_MS) {
    return true
  }
  return false
}

export function isChunkLoadError(error: unknown): boolean {
  const message = formatActionError(error, '')
  const name = error instanceof Error ? error.name : ''
  const combined = `${name} ${message}`
  return CHUNK_LOAD_ERROR_PATTERNS.some((pattern) => pattern.test(combined))
}

function isBenignBrowserError(error: unknown): boolean {
  const message = formatActionError(error, '')
  return BENIGN_ERROR_PATTERNS.some((pattern) => pattern.test(message))
}

export function buildErrorDetail(
  error: unknown,
  context: { routePath?: string; info?: string; source?: string } = {},
): string {
  const lines: string[] = []
  if (context.source) lines.push(`Source: ${context.source}`)
  if (context.routePath) lines.push(`Route: ${context.routePath}`)
  if (context.info) lines.push(`Lifecycle: ${context.info}`)

  const summary = formatActionError(error, 'Unknown error')
  const name = error instanceof Error && error.name ? `${error.name}: ` : ''
  lines.push(`Error: ${name}${summary}`)

  if (error instanceof Error && typeof error.stack === 'string' && error.stack.trim()) {
    lines.push('')
    lines.push(error.stack.trim())
  }

  return redactSecretString(lines.join('\n'))
}

function safeAddLog(entry: {
  provider: string
  category: string
  message: string
  details?: Record<string, unknown>
}): void {
  try {
    const { addLog } = useLogs()
    addLog({
      level: 'error',
      provider: entry.provider,
      category: entry.category,
      message: redactSecretString(entry.message),
      rawCategory: 'system',
      details: entry.details,
    })
  } catch {
    // Logging must never throw secondary errors during crash recovery.
  }
}

function safeNotifyError(title: string, description: string, router?: Router): void {
  try {
    const toast = useToast()
    const actions: ToastAction[] | undefined = router
      ? [
          {
            label: 'View logs',
            route: '/logs',
            kind: 'navigate',
            handler: () => {
              void router.push('/logs').catch(() => undefined)
            },
          },
        ]
      : undefined
    toast.error(title, redactSecretString(description), actions)
  } catch {
    // Toast notifications must never throw secondary errors during crash recovery.
  }
}

function safeConsoleError(prefix: string, error: unknown): void {
  try {
    console.error(prefix, error)
  } catch {
    // Ignore console failures in restricted environments.
  }
}

function resolveRouteTitle(path: string): string {
  const title = path ? routeTitleFor(path) : ''
  return title || 'This section'
}

export function clearRouteLoadError(): void {
  routeLoadErrorState.value = null
}

export function reportViewBoundaryError(
  error: unknown,
  options: { routePath?: string; info?: string; componentName?: string } = {},
): CapturedViewError {
  const routePath = options.routePath || '/'
  const routeTitle = resolveRouteTitle(routePath)
  const message = formatActionError(error, 'An unexpected view error occurred.')
  const detail = buildErrorDetail(error, {
    routePath,
    info: options.componentName
      ? `${options.componentName}${options.info ? ` (${options.info})` : ''}`
      : options.info,
    source: 'ViewErrorBoundary',
  })

  if (!isErrorHandled(error)) {
    markErrorHandled(error)
    safeConsoleError(`[ViewErrorBoundary] Error in ${routePath}:`, error)
    safeAddLog({
      provider: 'UI',
      category: 'ViewErrorBoundary',
      message: `${routeTitle} view error (${routePath}): ${message}`,
      details: {
        routePath,
        info: options.info,
        componentName: options.componentName,
        detail,
      },
    })
  }

  return {
    kind: 'view-render',
    error,
    message,
    detail,
    routePath,
    routeTitle,
    info: options.info,
    timestamp: Date.now(),
  }
}

export function reportRouteLoadError(
  error: unknown,
  to?: Partial<RouteLocationNormalized>,
  fallbackPath?: string,
): CapturedViewError {
  const targetPath = to?.fullPath || to?.path || fallbackPath || '/'
  const normalizedPath = to?.path || fallbackPath || '/'
  const routeTitle = resolveRouteTitle(normalizedPath)
  const message = formatActionError(error, 'Could not load view resources.')
  const chunkError = isChunkLoadError(error)
  const detail = buildErrorDetail(error, {
    routePath: targetPath,
    info: chunkError ? 'dynamic import chunk failure' : 'route navigation error',
    source: 'Router',
  })

  if (!isErrorHandled(error)) {
    markErrorHandled(error)
    safeConsoleError(`[Router] Failed to load route ${targetPath}:`, error)
    safeAddLog({
      provider: 'Router',
      category: 'Navigation',
      message: `Failed to load ${routeTitle} (${targetPath}): ${message}`,
      details: {
        routePath: targetPath,
        chunkError,
        detail,
      },
    })
  }

  const captured: CapturedViewError = {
    kind: 'route-load',
    error,
    message,
    detail,
    routePath: targetPath,
    routeTitle,
    targetLocation: targetPath,
    info: chunkError ? 'chunk-load' : 'router-error',
    timestamp: Date.now(),
  }
  routeLoadErrorState.value = captured
  return captured
}

export function reportGlobalRuntimeError(
  error: unknown,
  options: {
    source: 'vue' | 'window' | 'unhandledrejection'
    router?: Router
    info?: string
    componentName?: string
  },
): boolean {
  if (isReporting) return false
  if (isBenignBrowserError(error)) return false
  if (isErrorHandled(error)) return false

  isReporting = true
  try {
    markErrorHandled(error)
    const routePath = options.router?.currentRoute?.value?.fullPath ?? ''
    const message = formatActionError(error, 'An unexpected error occurred.')
    const detail = buildErrorDetail(error, {
      routePath: routePath || undefined,
      info: options.componentName
        ? `${options.componentName}${options.info ? ` (${options.info})` : ''}`
        : options.info,
      source: options.source,
    })

    safeConsoleError(`[RuntimeError:${options.source}]`, error)
    safeAddLog({
      provider: 'UI',
      category: options.source === 'unhandledrejection' ? 'UnhandledRejection' : 'RuntimeError',
      message: `${options.source} error: ${message}`,
      details: {
        source: options.source,
        routePath: routePath || undefined,
        info: options.info,
        componentName: options.componentName,
        detail,
      },
    })

    const toastTitle =
      options.source === 'unhandledrejection'
        ? 'Background operation failed'
        : 'Unexpected application error'
    safeNotifyError(toastTitle, message, options.router)
    return true
  } finally {
    isReporting = false
  }
}

function componentNameOf(instance: ComponentPublicInstance | null): string | undefined {
  const options = instance?.$options as { name?: string; __name?: string } | undefined
  return options?.name ?? options?.__name
}

export function installGlobalErrorHandlers(app: App, router: Router): () => void {
  const previousVueHandler = app.config.errorHandler

  app.config.errorHandler = (err, instance, info) => {
    reportGlobalRuntimeError(err, {
      source: 'vue',
      router,
      info,
      componentName: componentNameOf(instance),
    })
  }

  const removeRouterError = router.onError((err, to) => {
    reportRouteLoadError(err, to, router.currentRoute?.value?.fullPath)
  })

  const onWindowError = (event: ErrorEvent): void => {
    const err = event.error ?? event.message ?? 'Unknown window error'
    reportGlobalRuntimeError(err, {
      source: 'window',
      router,
      info: event.filename ? `${event.filename}:${event.lineno}:${event.colno}` : undefined,
    })
  }

  const onUnhandledRejection = (event: PromiseRejectionEvent): void => {
    reportGlobalRuntimeError(event.reason, {
      source: 'unhandledrejection',
      router,
    })
  }

  if (typeof window !== 'undefined') {
    window.addEventListener('error', onWindowError)
    window.addEventListener('unhandledrejection', onUnhandledRejection)
  }

  return () => {
    app.config.errorHandler = previousVueHandler
    removeRouterError()
    if (typeof window !== 'undefined') {
      window.removeEventListener('error', onWindowError)
      window.removeEventListener('unhandledrejection', onUnhandledRejection)
    }
  }
}

export function resetRuntimeErrorCaptureForTests(): void {
  routeLoadErrorState.value = null
  recentErrorSignatures.clear()
  isReporting = false
}
