import { describe, it, expect, beforeEach, afterEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { createRouter, createMemoryHistory, RouterView, type Router, type RouteRecordRaw } from 'vue-router'
import { defineComponent, h, KeepAlive } from 'vue'
import { routes } from '@/main'
import { KEEP_ALIVE_INCLUDE, KEEP_ALIVE_MAX } from '@/keepAliveViews'
import { routeTitleFor } from '@/components/shell/navigation'
import { APP_TITLE, formatDocumentTitle, installRouteTitleSync } from '@/router/routeTitles'
import { resetLiveAnnouncer, useLiveAnnouncer } from '@/composables/useLiveAnnouncer'
import { mockInvoke, resetMocks } from '../setup'

const PRODUCTION_ROUTES: Array<{ path: string; samplePath: string; expectedTitle: string }> = [
  { path: '/dashboard', samplePath: '/dashboard', expectedTitle: 'Dashboard' },
  { path: '/library', samplePath: '/library', expectedTitle: 'Library' },
  { path: '/reviews', samplePath: '/reviews', expectedTitle: 'Reviews' },
  { path: '/library/albums', samplePath: '/library/albums', expectedTitle: 'Albums - Library' },
  { path: '/library/artists', samplePath: '/library/artists', expectedTitle: 'Artists - Library' },
  { path: '/library/duplicates', samplePath: '/library/duplicates', expectedTitle: 'Duplicates - Library' },
  { path: '/favorites', samplePath: '/favorites', expectedTitle: 'Favorites' },
  { path: '/playlists', samplePath: '/playlists', expectedTitle: 'Playlists' },
  { path: '/downloads', samplePath: '/downloads', expectedTitle: 'Downloads' },
  { path: '/accounts', samplePath: '/accounts', expectedTitle: 'Accounts' },
  { path: '/settings', samplePath: '/settings', expectedTitle: 'Settings' },
  { path: '/logs', samplePath: '/logs', expectedTitle: 'Logs' },
  { path: '/metadata', samplePath: '/metadata', expectedTitle: 'Metadata' },
  { path: '/lyrics', samplePath: '/lyrics', expectedTitle: 'Lyrics' },
  { path: '/migration', samplePath: '/migration', expectedTitle: 'Migrate' },
  { path: '/album/:id', samplePath: '/album/42', expectedTitle: 'Album' },
  { path: '/artist/:id', samplePath: '/artist/99', expectedTitle: 'Artist' },
]

function createStubRoutes(): RouteRecordRaw[] {
  const Stub = defineComponent({
    name: 'RouteStub',
    render() {
      return h('div')
    },
  })
  return routes.map((r): RouteRecordRaw => {
    if ('redirect' in r && r.redirect !== undefined) {
      return { path: r.path, redirect: r.redirect }
    }
    return {
      path: r.path,
      name: r.name,
      meta: r.meta,
      component: Stub,
    }
  })
}

function createDeferred<T>() {
  let resolve!: (value: T) => void
  const promise = new Promise<T>((res) => {
    resolve = res
  })
  return { promise, resolve }
}

describe('Centralized route titles and live announcements', () => {
  beforeEach(() => {
    resetMocks()
    resetLiveAnnouncer()
    document.title = APP_TITLE
  })

  afterEach(() => {
    document.body.innerHTML = ''
    document.title = APP_TITLE
  })

  it('formats document titles with Syncify suffix and falls back to Syncify', () => {
    expect(formatDocumentTitle('Settings')).toBe('Settings - Syncify')
    expect(formatDocumentTitle('  Albums - Library  ')).toBe('Albums - Library - Syncify')
    expect(formatDocumentTitle('')).toBe('Syncify')
    expect(formatDocumentTitle('   ')).toBe('Syncify')
    expect(formatDocumentTitle(null)).toBe('Syncify')
    expect(formatDocumentTitle(undefined)).toBe('Syncify')
  })

  it('sets a unique "<View Title> - Syncify" document.title across all 17 user-facing routes', async () => {
    const router = createRouter({
      history: createMemoryHistory(),
      routes: createStubRoutes(),
    })
    installRouteTitleSync(router)

    const observedTitles = new Set<string>()

    for (const entry of PRODUCTION_ROUTES) {
      expect(routeTitleFor(entry.path)).toBe(entry.expectedTitle)
      await router.push(entry.samplePath)
      const expected = `${entry.expectedTitle} - Syncify`
      expect(document.title).toBe(expected)
      observedTitles.add(document.title)
    }

    expect(observedTitles.size).toBe(17)
  })

  it('falls back to "Syncify" when navigating to a route without meta.title', async () => {
    const Stub = defineComponent({ render: () => h('div') })
    const router = createRouter({
      history: createMemoryHistory(),
      routes: [
        { path: '/untitled', name: 'Untitled', component: Stub },
      ],
    })
    installRouteTitleSync(router)

    document.title = 'Stale Title - Syncify'
    await router.push('/untitled')
    expect(document.title).toBe('Syncify')
  })

  it('updates document.title cleanly for redirects (/, /queue, catch-all)', async () => {
    const router = createRouter({
      history: createMemoryHistory(),
      routes: createStubRoutes(),
    })
    installRouteTitleSync(router)

    await router.push('/')
    expect(router.currentRoute.value.path).toBe('/dashboard')
    expect(document.title).toBe('Dashboard - Syncify')

    await router.push('/queue')
    expect(router.currentRoute.value.path).toBe('/downloads')
    expect(document.title).toBe('Downloads - Syncify')

    await router.push('/does/not/exist')
    expect(router.currentRoute.value.path).toBe('/dashboard')
    expect(document.title).toBe('Dashboard - Syncify')
  })

  it('skips initial load announcement and politely announces subsequent transitions without disturbing assertive alerts', async () => {
    const router = createRouter({
      history: createMemoryHistory(),
      routes: createStubRoutes(),
    })
    installRouteTitleSync(router)

    const { politeMessage, assertiveMessage, announceAssertive } = useLiveAnnouncer()

    // Initial load should stay silent.
    await router.push('/dashboard')
    await flushPromises()
    expect(politeMessage.value).toBe('')

    // Existing assertive alert must not be cleared by polite route announcements.
    announceAssertive('Connection failed')
    expect(assertiveMessage.value).toBe('Connection failed')

    await router.push('/library/albums')
    await flushPromises()
    expect(politeMessage.value).toBe('Albums - Library')
    expect(assertiveMessage.value).toBe('Connection failed')

    await router.push('/settings')
    await flushPromises()
    expect(politeMessage.value).toBe('Settings')
  })

  it('collapses rapid consecutive redirects into a single polite announcement', async () => {
    const router = createRouter({
      history: createMemoryHistory(),
      routes: createStubRoutes(),
    })
    installRouteTitleSync(router)

    const { politeMessage } = useLiveAnnouncer()
    await router.push('/dashboard')
    await flushPromises()

    const p1 = router.push('/library')
    const p2 = router.push('/favorites')
    await Promise.allSettled([p1, p2])
    await flushPromises()

    expect(router.currentRoute.value.path).toBe('/favorites')
    expect(document.title).toBe('Favorites - Syncify')
    expect(politeMessage.value).toBe('Favorites')
  })

  it('restores document.title when revisiting all 6 <KeepAlive> cached hub views without remounting them', async () => {
    const mountCounts: Record<string, number> = {}
    const makeCachedStub = (name: string) =>
      defineComponent({
        name,
        mounted() {
          mountCounts[name] = (mountCounts[name] ?? 0) + 1
        },
        render() {
          return h('div', { 'data-view': name }, name)
        },
      })

    const stubByPath: Record<string, ReturnType<typeof makeCachedStub>> = {
      '/dashboard': makeCachedStub('DashboardView'),
      '/library': makeCachedStub('LibraryView'),
      '/library/albums': makeCachedStub('LibraryAlbumsView'),
      '/library/artists': makeCachedStub('LibraryArtistsView'),
      '/downloads': makeCachedStub('DownloadsView'),
      '/settings': makeCachedStub('SettingsView'),
    }

    const keepAliveRoutes: RouteRecordRaw[] = routes
      .filter((r) => !('redirect' in r && r.redirect !== undefined) && r.path in stubByPath)
      .map((r) => ({
        path: r.path,
        name: r.name,
        meta: r.meta,
        component: stubByPath[r.path],
      }))

    const router: Router = createRouter({
      history: createMemoryHistory(),
      routes: keepAliveRoutes,
    })
    installRouteTitleSync(router)

    const Host = defineComponent({
      render() {
        return h(RouterView, null, {
          default: ({ Component }: { Component: unknown }) =>
            Component
              ? h(KeepAlive, { include: KEEP_ALIVE_INCLUDE, max: KEEP_ALIVE_MAX }, () => h(Component as object))
              : null,
        })
      },
    })

    await router.push('/dashboard')
    await router.isReady()
    const wrapper = mount(Host, { global: { plugins: [router] } })
    await flushPromises()
    expect(document.title).toBe('Dashboard - Syncify')

    const sequence: Array<[string, string]> = [
      ['/library', 'Library - Syncify'],
      ['/library/albums', 'Albums - Library - Syncify'],
      ['/library/artists', 'Artists - Library - Syncify'],
      ['/downloads', 'Downloads - Syncify'],
      ['/settings', 'Settings - Syncify'],
      // Revisit every cached hub view
      ['/dashboard', 'Dashboard - Syncify'],
      ['/library', 'Library - Syncify'],
      ['/library/albums', 'Albums - Library - Syncify'],
      ['/library/artists', 'Artists - Library - Syncify'],
      ['/downloads', 'Downloads - Syncify'],
      ['/settings', 'Settings - Syncify'],
    ]

    for (const [path, expectedTitle] of sequence) {
      await router.push(path)
      await flushPromises()
      expect(document.title).toBe(expectedTitle)
    }

    for (const viewName of KEEP_ALIVE_INCLUDE) {
      expect(mountCounts[viewName]).toBe(1)
    }

    wrapper.unmount()
  })

  it('refines document.title asynchronously for AlbumDetailView and ArtistDetailView without stale overwrites', async () => {
    let albumDeferred = createDeferred<unknown>()
    const artistDeferred = createDeferred<unknown>()

    mockInvoke((cmd: string) => {
      if (cmd === 'get_album') return albumDeferred.promise
      if (cmd === 'get_artist') return artistDeferred.promise
      if (cmd === 'get_album_edition_settings') return null
      if (cmd === 'get_full_album_tracklist') return null
      if (cmd === 'get_full_artist_discography') return { releases: [], error: null, truncated: false }
      return undefined
    })

    const router = createRouter({
      history: createMemoryHistory(),
      routes,
    })
    installRouteTitleSync(router)

    await router.push('/album/77')
    await router.isReady()
    const wrapper = mount(RouterView, { global: { plugins: [router] } })
    await flushPromises()
    expect(document.title).toBe('Album - Syncify')

    albumDeferred.resolve({
      id: 77,
      title: 'Dark Side of the Moon',
      artist_name: 'Pink Floyd',
      track_count: 1,
      total_duration_ms: 180000,
      tracks: [],
    })
    await flushPromises()
    expect(document.title).toBe('Dark Side of the Moon - Album - Syncify')

    // ArtistDetailView sets fallback first, then refines on resolve.
    await router.push('/artist/12')
    await flushPromises()
    expect(document.title).toBe('Artist - Syncify')

    artistDeferred.resolve({
      id: 12,
      name: 'Pink Floyd',
      album_count: 1,
      tracks_total: 1,
      albums: [],
      top_tracks: [],
      appearances: [],
    })
    await flushPromises()
    expect(document.title).toBe('Pink Floyd - Artist - Syncify')

    // Stale async response after navigating away must never overwrite the new route title.
    albumDeferred = createDeferred<unknown>()
    await router.push('/album/88')
    await flushPromises()
    expect(document.title).toBe('Album - Syncify')

    await router.push('/favorites')
    await flushPromises()
    expect(document.title).toBe('Favorites - Syncify')

    albumDeferred.resolve({
      id: 88,
      title: 'Late Resolved Album',
      artist_name: 'Someone',
      track_count: 0,
      total_duration_ms: 0,
      tracks: [],
    })
    await flushPromises()
    expect(document.title).toBe('Favorites - Syncify')

    wrapper.unmount()
  }, 15_000)
})
