<script setup lang="ts">
import { computed, onErrorCaptured, ref, watch, type ComponentPublicInstance } from 'vue'
import { useRoute, useRouter, type RouteLocationNormalizedLoaded } from 'vue-router'
import ErrorMessage from '@/components/ui/ErrorMessage.vue'
import {
  clearRouteLoadError,
  reportViewBoundaryError,
  routeLoadError,
  type CapturedViewError,
} from '@/utils/runtimeErrorCapture'

const props = withDefaults(
  defineProps<{
    /**
     * Keeps the default slot mounted while an error is displayed so parent
     * `<router-view>` + `<KeepAlive>` instances stay alive and healthy cached
     * hubs are not evicted when one view crashes.
     */
    keepSlotMounted?: boolean
  }>(),
  { keepSlotMounted: false },
)

const route = useRoute()
const router = useRouter()

const localError = ref<CapturedViewError | null>(null)
const routeResetVersions = ref<Record<string, number>>({})
const lastFailedBucket = ref<string | null>(null)

const activeError = computed<CapturedViewError | null>(() => localError.value ?? routeLoadError.value)
const hasError = computed(() => activeError.value !== null)

function bucketForRoute(targetRoute?: Pick<RouteLocationNormalizedLoaded, 'name' | 'path'> | null): string {
  if (!targetRoute) return '__default__'
  return String(targetRoute.name ?? targetRoute.path ?? '__default__')
}

function getRouteKey(targetRoute?: Pick<RouteLocationNormalizedLoaded, 'name' | 'path'> | null): string | undefined {
  const bucket = bucketForRoute(targetRoute)
  const version = routeResetVersions.value[bucket] ?? 0
  return version > 0 ? `${bucket}:${version}` : undefined
}

function bumpRouteVersion(bucket: string): void {
  const next = (routeResetVersions.value[bucket] ?? 0) + 1
  routeResetVersions.value = {
    ...routeResetVersions.value,
    [bucket]: next,
  }
}

function componentNameOf(instance: ComponentPublicInstance | null): string | undefined {
  const options = instance?.$options as { name?: string; __name?: string } | undefined
  return options?.name ?? options?.__name
}

/**
 * Errors that leave the view without a usable render. Vue passes a description
 * in development and `…/error-reference/#runtime-<code>` in production.
 */
const FATAL_ERROR_INFO = new Set([
  'setup function', 'render function', 'async component loader', 'component update',
  '0', '1', '13', '15',
])

function leavesViewBroken(info: string): boolean {
  return FATAL_ERROR_INFO.has(info.replace(/^.*#runtime-/, ''))
}

onErrorCaptured((err, instance, info) => {
  // A failed click handler, watcher or hook leaves the view working: let it
  // reach app.config.errorHandler, which logs it and shows a toast.
  if (!leavesViewBroken(info)) return

  const currentBucket = bucketForRoute(route)
  bumpRouteVersion(currentBucket)
  lastFailedBucket.value = currentBucket

  localError.value = reportViewBoundaryError(err, {
    routePath: route?.fullPath || route?.path || '/',
    info,
    componentName: componentNameOf(instance),
  })

  // Stop propagation so Vue does not forward the already-handled error to
  // app.config.errorHandler or crash the outer desktop shell.
  return false
})

watch(
  () => route?.fullPath,
  (nextPath, prevPath) => {
    if (nextPath !== prevPath) {
      localError.value = null
      clearRouteLoadError()
    }
  },
)

const isDashboardRoute = computed(() => {
  const errPath = activeError.value?.routePath || route?.path || ''
  return errPath === '/dashboard' || errPath.startsWith('/dashboard?')
})

const fallbackTitle = computed(() => {
  if (activeError.value?.kind === 'route-load') {
    return 'Could not load this view'
  }
  return 'This view ran into a problem'
})

const fallbackMessage = computed(() => {
  const err = activeError.value
  if (!err) return ''
  if (err.kind === 'route-load') {
    return `${err.routeTitle} could not be loaded. Check your installation or try loading it again.`
  }
  return `${err.routeTitle} could not finish rendering. Your playback and other sections are unaffected.`
})

const retryLabel = computed(() =>
  activeError.value?.kind === 'route-load' ? 'Retry' : 'Reload view',
)

const secondaryLabel = computed(() =>
  isDashboardRoute.value ? 'Reload app' : 'Go to Dashboard',
)

function handleRetry(): void {
  const current = activeError.value
  if (!current) return

  if (current.kind === 'route-load') {
    const target = current.targetLocation ?? current.routePath
    clearRouteLoadError()
    localError.value = null
    if (router && target) {
      void router.push(target).catch(() => undefined)
    }
    return
  }

  // If the failed bucket was already bumped on capture, remounting with
  // localError = null mounts the fresh key. If somehow no bucket was bumped,
  // bump the current route bucket now.
  const bucket = lastFailedBucket.value ?? bucketForRoute(route)
  if ((routeResetVersions.value[bucket] ?? 0) === 0) {
    bumpRouteVersion(bucket)
  }
  localError.value = null
  clearRouteLoadError()
}

function handleSecondary(): void {
  if (isDashboardRoute.value) {
    localError.value = null
    clearRouteLoadError()
    try {
      window.location.reload()
    } catch {
      // Ignore reload errors in non-browser test environments.
    }
    return
  }

  if (router) {
    // Let the route.fullPath watcher clear localError once navigation leaves
    // the crashed route, avoiding an intermediate remount of the broken view.
    clearRouteLoadError()
    void router.push('/dashboard').catch(() => undefined)
    return
  }

  localError.value = null
  clearRouteLoadError()
}

defineExpose({
  hasError,
  activeError,
  routeResetVersions,
  getRouteKey,
  handleRetry,
  handleSecondary,
})
</script>

<template>
  <div
    v-if="activeError"
    class="view-error-boundary"
    data-testid="view-error-boundary"
  >
    <ErrorMessage
      variant="block"
      :title="fallbackTitle"
      :message="fallbackMessage"
      :detail="activeError.detail"
      :retry-label="retryLabel"
      retry-testid="view-error-reload"
      :secondary-label="secondaryLabel"
      secondary-testid="view-error-secondary"
      @retry="handleRetry"
      @secondary="handleSecondary"
    />
  </div>
  <slot
    v-if="!activeError || props.keepSlotMounted"
    :has-error="hasError"
    :get-route-key="getRouteKey"
  />
</template>

<style scoped>
.view-error-boundary {
  display: flex;
  align-items: center;
  justify-content: center;
  width: 100%;
  height: 100%;
  overflow-y: auto;
  padding: var(--space-6, 24px);
}
</style>
