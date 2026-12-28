import { describe, it, expect, beforeEach, afterEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { createRouter, createMemoryHistory } from 'vue-router'
import { defineComponent, h, KeepAlive, ref } from 'vue'
import { usePageTitle } from '@/composables/usePageTitle'
import { installRouteTitleSync } from '@/router/routeTitles'

describe('usePageTitle', () => {
  beforeEach(() => {
    document.title = 'Syncify'
  })

  afterEach(() => {
    document.title = 'Syncify'
  })

  it('reactively updates document.title and preserves fallback when source is empty', async () => {
    const title = ref<string | null>(null)
    const Detail = defineComponent({
      setup() {
        usePageTitle(() => title.value)
        return () => h('div')
      },
    })

    const router = createRouter({
      history: createMemoryHistory(),
      routes: [{ path: '/album/:id', name: 'AlbumDetail', component: Detail, meta: { title: 'Album' } }],
    })
    installRouteTitleSync(router)

    await router.push('/album/1')
    await router.isReady()

    const wrapper = mount(
      defineComponent({ render: () => h(Detail) }),
      { global: { plugins: [router] } },
    )
    expect(document.title).toBe('Album - Syncify')

    title.value = '   '
    await flushPromises()
    expect(document.title).toBe('Album - Syncify')

    title.value = 'Kind of Blue - Album'
    await flushPromises()
    expect(document.title).toBe('Kind of Blue - Album - Syncify')

    wrapper.unmount()
  })

  it('ignores writes after unmount', async () => {
    const title = ref<string | null>(null)
    const Detail = defineComponent({
      setup() {
        usePageTitle(title)
        return () => h('div')
      },
    })

    const router = createRouter({
      history: createMemoryHistory(),
      routes: [{ path: '/album/:id', name: 'AlbumDetail', component: Detail, meta: { title: 'Album' } }],
    })
    installRouteTitleSync(router)

    await router.push('/album/1')
    await router.isReady()

    const wrapper = mount(Detail, { global: { plugins: [router] } })
    wrapper.unmount()

    document.title = 'Settings - Syncify'
    title.value = 'Stale Album - Album'
    await flushPromises()
    expect(document.title).toBe('Settings - Syncify')
  })

  it('ignores writes while deactivated in KeepAlive and reapplies on reactivation', async () => {
    const title = ref<string>('First Tab')
    const CachedView = defineComponent({
      name: 'CachedView',
      setup() {
        usePageTitle(title)
        return () => h('div', 'cached')
      },
    })
    const OtherView = defineComponent({
      name: 'OtherView',
      render: () => h('div', 'other'),
    })

    const router = createRouter({
      history: createMemoryHistory(),
      routes: [
        { path: '/cached', name: 'Cached', component: CachedView, meta: { title: 'Cached' } },
        { path: '/other', name: 'Other', component: OtherView, meta: { title: 'Other' } },
      ],
    })
    installRouteTitleSync(router)

    const active = ref<'cached' | 'other'>('cached')
    const Host = defineComponent({
      setup() {
        return () => h(KeepAlive, null, {
          default: () => h(active.value === 'cached' ? CachedView : OtherView),
        })
      },
    })

    await router.push('/cached')
    await router.isReady()
    const wrapper = mount(Host, { global: { plugins: [router] } })
    await flushPromises()
    expect(document.title).toBe('First Tab - Syncify')

    // Deactivate CachedView and navigate to /other.
    active.value = 'other'
    await router.push('/other')
    await flushPromises()
    expect(document.title).toBe('Other - Syncify')

    // Mutate title ref while deactivated — must be ignored.
    title.value = 'Updated While Hidden'
    await flushPromises()
    expect(document.title).toBe('Other - Syncify')

    // Reactivate CachedView on /cached — reapplies latest title.
    await router.push('/cached')
    active.value = 'cached'
    await flushPromises()
    expect(document.title).toBe('Updated While Hidden - Syncify')

    wrapper.unmount()
  })

  it('ignores stale writes after navigating to another route even before unmount', async () => {
    const title = ref<string | null>(null)
    const Detail = defineComponent({
      setup() {
        usePageTitle(title)
        return () => h('div')
      },
    })
    const Other = defineComponent({ render: () => h('div') })

    const router = createRouter({
      history: createMemoryHistory(),
      routes: [
        { path: '/album/:id', name: 'AlbumDetail', component: Detail, meta: { title: 'Album' } },
        { path: '/settings', name: 'Settings', component: Other, meta: { title: 'Settings' } },
      ],
    })
    installRouteTitleSync(router)

    await router.push('/album/1')
    await router.isReady()
    const wrapper = mount(Detail, { global: { plugins: [router] } })

    // Navigate away while Detail is still mounted (simulating out-in transition).
    await router.push('/settings')
    await flushPromises()
    expect(document.title).toBe('Settings - Syncify')

    title.value = 'Late Album - Album'
    await flushPromises()
    expect(document.title).toBe('Settings - Syncify')

    wrapper.unmount()
  })

  it('allows updates when a detail component is reused across param changes (/album/1 -> /album/2)', async () => {
    const title = ref<string | null>(null)
    const Detail = defineComponent({
      setup() {
        usePageTitle(title)
        return () => h('div')
      },
    })

    const router = createRouter({
      history: createMemoryHistory(),
      routes: [
        { path: '/album/:id', name: 'AlbumDetail', component: Detail, meta: { title: 'Album' } },
      ],
    })
    installRouteTitleSync(router)

    await router.push('/album/1')
    await router.isReady()
    const wrapper = mount(Detail, { global: { plugins: [router] } })

    title.value = 'Album One - Album'
    await flushPromises()
    expect(document.title).toBe('Album One - Album - Syncify')

    await router.push('/album/2')
    await flushPromises()
    expect(document.title).toBe('Album - Syncify')

    title.value = 'Album Two - Album'
    await flushPromises()
    expect(document.title).toBe('Album Two - Album - Syncify')

    wrapper.unmount()
  })
})
