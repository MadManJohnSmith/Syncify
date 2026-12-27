import { onActivated, onDeactivated, onMounted, onUnmounted, watch } from 'vue'
import {
  useRoute,
  useRouter,
  type LocationQuery,
  type LocationQueryRaw,
  type RouteLocationNormalizedLoaded,
  type Router,
} from 'vue-router'

export interface UseRouteQueryOptions {
  /**
   * When true, removes the matched query key(s) via `router.replace` after the
   * handler finishes (unless the handler explicitly returns `false`).
   */
  consume?: boolean
  /** Optional route override (defaults to `useRoute()`). */
  route?: RouteLocationNormalizedLoaded | null
  /** Optional router override (defaults to `useRouter()`). */
  router?: Router | null
}

export type RouteQueryHandlerResult = boolean | void | Promise<boolean | void>

/**
 * Safely reads a single string query parameter from Vue Router's `LocationQuery`.
 * Returns `null` when the query, key, or value is missing or empty.
 */
export function readRouteQueryValue(
  query: LocationQuery | Record<string, unknown> | null | undefined,
  key: string,
): string | null {
  const raw = query?.[key]
  const value = Array.isArray(raw) ? raw[0] : raw
  return typeof value === 'string' && value.length > 0 ? value : null
}

/**
 * Binds one or more route query parameters to a handler across initial mount,
 * `<KeepAlive>` reactivation, and same-view query changes while suppressing
 * updates when a cached view is inactive.
 *
 * Uses optional-chaining guards so views mounted without Vue Router in unit
 * tests do not throw.
 */
export function useRouteQuery(
  key: string,
  handler: (value: string) => RouteQueryHandlerResult,
  options?: UseRouteQueryOptions,
): void
export function useRouteQuery<K extends string>(
  keys: readonly K[],
  handler: (values: Record<K, string | null>) => RouteQueryHandlerResult,
  options?: UseRouteQueryOptions,
): void
export function useRouteQuery(
  keyOrKeys: string | readonly string[],
  handler:
    | ((value: string) => RouteQueryHandlerResult)
    | ((values: Record<string, string | null>) => RouteQueryHandlerResult),
  options: UseRouteQueryOptions = {},
): void {
  const route = options.route !== undefined ? options.route : useRoute()
  const router = options.router !== undefined ? options.router : useRouter()
  const consume = options.consume === true
  const isSingle = typeof keyOrKeys === 'string'
  const keys = isSingle ? [keyOrKeys] : [...keyOrKeys]

  let active = false
  let firstActivation = true
  let activeRouteKey: string | undefined

  function currentRouteKey(): string | undefined {
    const matched = route?.matched
    if (Array.isArray(matched) && matched.length > 0) {
      return matched[matched.length - 1]?.path
    }
    return route?.path
  }

  function isOnBoundRoute(): boolean {
    return activeRouteKey === undefined || currentRouteKey() === activeRouteKey
  }

  function readSnapshot(): (string | null)[] {
    return keys.map((key) => readRouteQueryValue(route?.query, key))
  }

  function hasAnyValue(snapshot: readonly (string | null)[]): boolean {
    return snapshot.some((value) => value !== null)
  }

  function snapshotsEqual(
    a: readonly (string | null)[],
    b: readonly (string | null)[] | undefined,
  ): boolean {
    if (!b || a.length !== b.length) return false
    return a.every((value, index) => value === b[index])
  }

  async function consumeKeys(expectedSnapshot: readonly (string | null)[]): Promise<void> {
    if (!consume || !active || !isOnBoundRoute() || !route?.query || !router?.replace) return
    // Guard against stale async handlers stripping a newer query value.
    const currentSnapshot = readSnapshot()
    if (!snapshotsEqual(currentSnapshot, expectedSnapshot)) return

    const rest: LocationQueryRaw = { ...route.query }
    let changed = false
    for (let i = 0; i < keys.length; i++) {
      if (expectedSnapshot[i] !== null && keys[i] in rest) {
        delete rest[keys[i]]
        changed = true
      }
    }
    if (!changed) return
    await router.replace({ query: rest })
  }

  async function run(snapshot: readonly (string | null)[]): Promise<void> {
    if (!active || !isOnBoundRoute() || !hasAnyValue(snapshot)) return

    let result: boolean | void
    if (isSingle) {
      const singleValue = snapshot[0]
      if (singleValue === null) return
      result = await (handler as (value: string) => RouteQueryHandlerResult)(singleValue)
    } else {
      const record: Record<string, string | null> = {}
      for (let i = 0; i < keys.length; i++) {
        record[keys[i]] = snapshot[i]
      }
      result = await (
        handler as (values: Record<string, string | null>) => RouteQueryHandlerResult
      )(record)
    }

    if (consume && result !== false) {
      await consumeKeys(snapshot)
    }
  }

  onMounted(() => {
    active = true
    activeRouteKey = currentRouteKey()
    void run(readSnapshot())
  })

  onActivated(() => {
    active = true
    activeRouteKey = currentRouteKey()
    if (firstActivation) {
      firstActivation = false
      return
    }
    void run(readSnapshot())
  })

  onDeactivated(() => {
    active = false
  })

  onUnmounted(() => {
    active = false
  })

  watch(
    () => readSnapshot(),
    (nextSnapshot, prevSnapshot) => {
      if (!active || !isOnBoundRoute()) return
      if (snapshotsEqual(nextSnapshot, prevSnapshot)) return
      if (!hasAnyValue(nextSnapshot)) return
      void run(nextSnapshot)
    },
  )
}
