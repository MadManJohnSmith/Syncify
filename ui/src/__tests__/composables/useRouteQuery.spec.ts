import { describe, it, expect, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { defineComponent, h, KeepAlive } from 'vue'
import { createRouter, createMemoryHistory, RouterView } from 'vue-router'
import { useRouteQuery, readRouteQueryValue } from '@/composables/useRouteQuery'

function makeRouter(initialPath: string, retainedComponent: ReturnType<typeof defineComponent>) {
  const OtherView = defineComponent({
    name: 'OtherView',
    render: () => h('div', { 'data-testid': 'other-view' }, 'other'),
  })

  const router = createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: '/target', component: retainedComponent },
      { path: '/other', component: OtherView },
    ],
  })

  const Host = defineComponent({
    render: () =>
      h(RouterView, null, {
        default: ({ Component }: { Component: unknown }) =>
          Component ? h(KeepAlive, { include: ['RetainedTarget'] }, [h(Component as never)]) : null,
      }),
  })

  return { router, Host, initialPath }
}

describe('useRouteQuery', () => {
  it('reads first string from string or array query values safely', () => {
    expect(readRouteQueryValue(undefined, 'tab')).toBeNull()
    expect(readRouteQueryValue(null, 'tab')).toBeNull()
    expect(readRouteQueryValue({}, 'tab')).toBeNull()
    expect(readRouteQueryValue({ tab: '' }, 'tab')).toBeNull()
    expect(readRouteQueryValue({ tab: 'quality' }, 'tab')).toBe('quality')
    expect(readRouteQueryValue({ tab: ['quality', 'general'] }, 'tab')).toBe('quality')
    expect(readRouteQueryValue({ tab: [null, 'general'] }, 'tab')).toBeNull()
  })

  it('does not throw when mounted without a router context', async () => {
    const handler = vi.fn()
    const Standalone = defineComponent({
      setup() {
        useRouteQuery('service', handler)
        return () => h('div', 'standalone')
      },
    })

    const wrapper = mount(Standalone)
    await flushPromises()

    expect(handler).not.toHaveBeenCalled()
    wrapper.unmount()
  })

  it('runs once on mount, skips initial KeepAlive activation, suppresses while inactive, and runs on reactivation and same-view updates', async () => {
    const calls: string[] = []
    const Retained = defineComponent({
      name: 'RetainedTarget',
      setup() {
        useRouteQuery('filter', (value) => {
          calls.push(value)
        })
        return () => h('div', { 'data-testid': 'target-view' }, 'target')
      },
    })

    const { router, Host } = makeRouter('/target?filter=failed', Retained)
    await router.push('/target?filter=failed')
    await router.isReady()

    const wrapper = mount(Host, { global: { plugins: [router] } })
    await flushPromises()

    // Initial mount fires once; the immediate KeepAlive activation is skipped.
    expect(calls).toEqual(['failed'])

    // Same-view query update while active fires immediately.
    await router.push('/target?filter=active')
    await flushPromises()
    expect(calls).toEqual(['failed', 'active'])

    // Unrelated query parameter change does not re-fire the handler.
    await router.push('/target?filter=active&page=2')
    await flushPromises()
    expect(calls).toEqual(['failed', 'active'])

    // Navigating away deactivates the cached view; query updates on unrelated
    // routes must be suppressed.
    await router.push('/other?filter=ignored')
    await flushPromises()
    await router.push('/other?filter=still-ignored')
    await flushPromises()
    expect(calls).toEqual(['failed', 'active'])

    // Returning to the cached view reactivates it and runs the handler once.
    await router.push('/target?filter=failed')
    await flushPromises()
    expect(calls).toEqual(['failed', 'active', 'failed'])

    wrapper.unmount()
  })

  it('supports one-shot consumption with router.replace while preserving other params', async () => {
    const handled: string[] = []
    const Retained = defineComponent({
      name: 'RetainedTarget',
      setup() {
        useRouteQuery(
          'create',
          (value) => {
            if (value !== '1') return false
            handled.push(value)
            return true
          },
          { consume: true },
        )
        return () => h('div', 'target')
      },
    })

    const { router, Host } = makeRouter('/target?create=1&keep=yes', Retained)
    await router.push('/target?create=1&keep=yes')
    await router.isReady()

    const wrapper = mount(Host, { global: { plugins: [router] } })
    await flushPromises()

    expect(handled).toEqual(['1'])
    expect(router.currentRoute.value.query).toEqual({ keep: 'yes' })

    // Invalid value returns false and is not consumed.
    await router.push('/target?create=0&keep=yes')
    await flushPromises()
    expect(handled).toEqual(['1'])
    expect(router.currentRoute.value.query).toEqual({ create: '0', keep: 'yes' })

    // Same-view valid value triggers again and consumes only `create`.
    await router.push('/target?create=1&keep=yes')
    await flushPromises()
    expect(handled).toEqual(['1', '1'])
    expect(router.currentRoute.value.query).toEqual({ keep: 'yes' })

    wrapper.unmount()
  })

  it('does not strip a newer query parameter when an async consumer resolves late', async () => {
    const deferred: { resolve: ((val: boolean) => void) | null } = { resolve: null }
    const handled: string[] = []

    const Retained = defineComponent({
      name: 'RetainedTarget',
      setup() {
        useRouteQuery(
          'service',
          (value) => {
            handled.push(value)
            if (value === 'spotify') {
              return new Promise<boolean>((resolve) => {
                deferred.resolve = resolve
              })
            }
            return true
          },
          { consume: true },
        )
        return () => h('div', 'target')
      },
    })

    const { router, Host } = makeRouter('/target?service=spotify', Retained)
    await router.push('/target?service=spotify')
    await router.isReady()

    const wrapper = mount(Host, { global: { plugins: [router] } })
    await flushPromises()

    // While spotify is still pending, navigate to a different service.
    await router.push('/target?service=tidal')
    await flushPromises()
    expect(handled).toEqual(['spotify', 'tidal'])
    expect(router.currentRoute.value.query.service).toBeUndefined()

    // Resolving the stale spotify promise must not throw or corrupt the route.
    deferred.resolve?.(true)
    await flushPromises()
    expect(router.currentRoute.value.query.service).toBeUndefined()

    wrapper.unmount()
  })

  it('supports binding multiple keys together', async () => {
    const received: Array<Record<'tab' | 'category', string | null>> = []
    const Retained = defineComponent({
      name: 'RetainedTarget',
      setup() {
        useRouteQuery(['tab', 'category'] as const, (values) => {
          received.push(values)
        })
        return () => h('div', 'target')
      },
    })

    const { router, Host } = makeRouter('/target?category=sync', Retained)
    await router.push('/target?category=sync')
    await router.isReady()

    const wrapper = mount(Host, { global: { plugins: [router] } })
    await flushPromises()

    expect(received).toEqual([{ tab: null, category: 'sync' }])

    await router.push('/target?tab=quality')
    await flushPromises()
    expect(received).toEqual([
      { tab: null, category: 'sync' },
      { tab: 'quality', category: null },
    ])

    wrapper.unmount()
  })
})
