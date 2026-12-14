// Marco Tinta (Stitch «Estructura Base»): navegación agrupada, miga de pan y
// cabecera. Comprueba lo que el usuario ve y usa, no el marcado exacto.
import { describe, it, expect, beforeEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { createMemoryHistory, createRouter } from 'vue-router'
import AppHeader from '@/components/shell/AppHeader.vue'
import AppSidebar from '@/components/shell/AppSidebar.vue'
import { NAV_GROUPS, breadcrumbFor, isItemActive, locate } from '@/components/shell/navigation'
import { resetMocks } from '../setup'

const Blank = { template: '<div />' }

function makeRouter() {
  return createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: '/', redirect: '/dashboard' },
      { path: '/:pathMatch(.*)*', component: Blank },
    ],
  })
}

describe('navigation map', () => {
  it('keeps every sidebar destination in exactly one group', () => {
    const targets = NAV_GROUPS.flatMap((group) => group.items.map((item) => item.to))
    expect(new Set(targets).size).toBe(targets.length)
    expect(NAV_GROUPS.map((group) => group.label ?? null)).toEqual([null, 'Collection', 'Sync & Transfer', 'Enrichment'])
  })

  it('marks Library active on its sub-pages and on album or artist detail', () => {
    const library = locate('/library')!.item
    expect(isItemActive(library, '/library/albums')).toBe(true)
    expect(isItemActive(library, '/album/12')).toBe(true)
    expect(isItemActive(library, '/playlists')).toBe(false)
  })

  it('builds the breadcrumb from the group, the section and the sub-page', () => {
    expect(breadcrumbFor('/dashboard')).toEqual([{ label: 'Dashboard' }])
    expect(breadcrumbFor('/downloads')).toEqual([{ label: 'Sync & Transfer' }, { label: 'Downloads' }])
    expect(breadcrumbFor('/library/albums')).toEqual([
      { label: 'Collection' },
      { label: 'Library', to: '/library' },
      { label: 'Albums' },
    ])
    expect(breadcrumbFor('/settings')).toEqual([{ label: 'Settings' }])
    expect(breadcrumbFor('/nowhere')).toEqual([])
  })
})

describe('AppHeader', () => {
  beforeEach(() => resetMocks())

  async function mountHeader(path: string, overlay = false) {
    const router = makeRouter()
    await router.push(path)
    await router.isReady()
    const wrapper = mount(AppHeader, {
      props: { overlay, navOpen: false },
      global: { plugins: [router] },
    })
    await flushPromises()
    return { wrapper, router }
  }

  it('shows where you are and marks the current page', async () => {
    const { wrapper } = await mountHeader('/library/artists')
    const crumb = wrapper.find('[data-testid="header-breadcrumb"]')
    expect(crumb.text()).toMatch(/Collection.*Library.*Artists/s)
    expect(crumb.find('[aria-current="page"]').text()).toBe('Artists')
  })

  it('asks the app to open search from the search field', async () => {
    const { wrapper } = await mountHeader('/dashboard')
    await wrapper.find('[data-testid="header-search"]').trigger('click')
    expect(wrapper.emitted('open-search')).toHaveLength(1)
  })

  it('only shows the menu button when the sidebar is an overlay', async () => {
    const desktop = await mountHeader('/dashboard')
    expect(desktop.wrapper.find('[data-testid="nav-drawer-toggle"]').exists()).toBe(false)
    const narrow = await mountHeader('/dashboard', true)
    await narrow.wrapper.find('[data-testid="nav-drawer-toggle"]').trigger('click')
    expect(narrow.wrapper.emitted('toggle-nav')).toHaveLength(1)
  })

  it('disables back and forward when there is no history to move through', async () => {
    const { wrapper } = await mountHeader('/dashboard')
    expect(wrapper.find('[data-testid="header-nav-back"]').attributes('disabled')).toBeDefined()
    expect(wrapper.find('[data-testid="header-nav-forward"]').attributes('disabled')).toBeDefined()
  })
})

describe('AppSidebar', () => {
  beforeEach(() => resetMocks())

  async function mountSidebar(routePath: string, collapsed = false) {
    const router = makeRouter()
    await router.push(routePath)
    await router.isReady()
    const wrapper = mount(AppSidebar, {
      props: { collapsed, overlay: false, routePath, track: null },
      global: { plugins: [router] },
    })
    await flushPromises()
    return wrapper
  }

  it('marks only the current section as the page', async () => {
    const wrapper = await mountSidebar('/album/3')
    const current = wrapper.findAll('[aria-current="page"]')
    expect(current).toHaveLength(1)
    expect(current[0].attributes('href')).toBe('/library')
  })

  it('collapses to icons with each label kept as a tooltip', async () => {
    const wrapper = await mountSidebar('/dashboard', true)
    const sidebar = wrapper.find('[data-testid="nav-drawer"]')
    expect(sidebar.attributes('data-collapsed')).toBe('true')
    expect(sidebar.find('nav').text()).not.toContain('Collection')
    expect(sidebar.find('a[title="Downloads"]').exists()).toBe(true)
    await sidebar.find('[data-testid="nav-drawer-toggle"]').trigger('click')
    expect(wrapper.emitted('toggle')).toHaveLength(1)
  })
})
