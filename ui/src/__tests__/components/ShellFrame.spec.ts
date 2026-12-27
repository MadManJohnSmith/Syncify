// Marco Tinta (Stitch «Estructura Base»): navegación agrupada, miga de pan y
// cabecera. Comprueba lo que el usuario ve y usa, no el marcado exacto.
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { mount, flushPromises } from '@vue/test-utils'
import { createMemoryHistory, createRouter } from 'vue-router'
import App from '@/App.vue'
import AppHeader from '@/components/shell/AppHeader.vue'
import AppSidebar from '@/components/shell/AppSidebar.vue'
import { NAV_GROUPS, breadcrumbFor, isItemActive, locate } from '@/components/shell/navigation'
import { resetMocks } from '../setup'
import { resetDensityForTests } from '@/composables/useDensity'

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
  beforeEach(() => {
    resetMocks()
    resetDensityForTests()
  })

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

  it('switches spacing density between cozy and compact from the header toggle', async () => {
    const { wrapper } = await mountHeader('/dashboard')
    expect(document.documentElement.dataset.density).toBe('cozy')
    await wrapper.find('[data-testid="density-compact"]').trigger('click')
    expect(document.documentElement.dataset.density).toBe('compact')
    expect(document.documentElement.classList.contains('density-compact')).toBe(true)
    await wrapper.find('[data-testid="density-cozy"]').trigger('click')
    expect(document.documentElement.dataset.density).toBe('cozy')
    expect(document.documentElement.classList.contains('density-compact')).toBe(false)
  })

  it('exposes accessible name and expanded state on the notification bell', async () => {
    const { wrapper } = await mountHeader('/dashboard')
    const bell = wrapper.find('.notification-bell-btn')
    expect(bell.attributes('aria-label')).toBe('Notifications')
    expect(bell.attributes('aria-expanded')).toBe('false')
    await bell.trigger('click')
    expect(bell.attributes('aria-expanded')).toBe('true')
  })
})

describe('App skip link and keyboard focus transfer', () => {
  beforeEach(() => {
    resetMocks()
    resetDensityForTests()
  })

  it('renders a skip link as the first shell child and moves focus to #page-content without routing', async () => {
    const router = makeRouter()
    await router.push('/dashboard')
    await router.isReady()
    const wrapper = mount(App, {
      attachTo: document.body,
      global: {
        plugins: [router],
        stubs: {
          SplashScreen: true,
          StatusBar: true,
          AppHeader: true,
          AppSidebar: true,
          ToastNotifications: true,
          CommandPalette: true,
          KeyboardShortcuts: true,
          SearchView: true,
          OnboardingWizard: true,
        },
      },
    })
    await flushPromises()

    const shellRoot = wrapper.find('div.h-screen')
    const firstChild = shellRoot.element.firstElementChild
    expect(firstChild?.getAttribute('data-testid')).toBe('skip-to-main')

    const skipLink = wrapper.find('[data-testid="skip-to-main"]')
    expect(skipLink.attributes('href')).toBe('#page-content')
    expect(skipLink.text()).toBe('Skip to main content')
    expect(skipLink.classes()).toContain('sr-only')
    expect(skipLink.classes()).toContain('focus:not-sr-only')
    expect(skipLink.classes()).toContain('focus:z-50')

    const pageContent = wrapper.find('#page-content')
    expect(pageContent.attributes('tabindex')).toBe('-1')

    await skipLink.trigger('click')
    expect(document.activeElement).toBe(pageContent.element)
    expect(router.currentRoute.value.fullPath).toBe('/dashboard')

    ;(skipLink.element as HTMLElement).focus()
    expect(document.activeElement).toBe(skipLink.element)
    await skipLink.trigger('keydown.enter')
    expect(document.activeElement).toBe(pageContent.element)
    expect(router.currentRoute.value.fullPath).toBe('/dashboard')

    wrapper.unmount()
  })
})

describe('App global contextmenu policy', () => {
  beforeEach(() => {
    resetMocks()
    resetDensityForTests()
  })

  it('prevents native context menu on non-editable targets and allows it on text inputs', async () => {
    const router = makeRouter()
    await router.push('/dashboard')
    await router.isReady()
    const wrapper = mount(App, {
      attachTo: document.body,
      global: {
        plugins: [router],
        stubs: {
          SplashScreen: true,
          StatusBar: true,
          AppHeader: true,
          AppSidebar: true,
          ToastNotifications: true,
          CommandPalette: true,
          KeyboardShortcuts: true,
          SearchView: true,
          OnboardingWizard: true,
        },
      },
    })
    await flushPromises()

    const divEvent = new MouseEvent('contextmenu', { bubbles: true, cancelable: true })
    wrapper.element.dispatchEvent(divEvent)
    expect(divEvent.defaultPrevented).toBe(true)

    const input = document.createElement('input')
    input.type = 'text'
    document.body.appendChild(input)
    const inputEvent = new MouseEvent('contextmenu', { bubbles: true, cancelable: true })
    input.dispatchEvent(inputEvent)
    expect(inputEvent.defaultPrevented).toBe(false)

    const textarea = document.createElement('textarea')
    document.body.appendChild(textarea)
    const textareaEvent = new MouseEvent('contextmenu', { bubbles: true, cancelable: true })
    textarea.dispatchEvent(textareaEvent)
    expect(textareaEvent.defaultPrevented).toBe(false)

    input.remove()
    textarea.remove()
    wrapper.unmount()
  })
})

describe('App Escape on a narrow window', () => {
  it('closing the drawer consumes the key, so no other panel closes with it', async () => {
    resetMocks()
    // jsdom has no matchMedia: the app treats that as a wide desktop.
    vi.stubGlobal('matchMedia', () => ({ matches: true }))
    const router = makeRouter()
    await router.push('/dashboard')
    await router.isReady()
    const wrapper = mount(App, {
      attachTo: document.body,
      global: {
        plugins: [router],
        stubs: {
          SplashScreen: true, StatusBar: true, AppHeader: true, AppSidebar: true,
          ToastNotifications: true, CommandPalette: true, KeyboardShortcuts: true,
          SearchView: true, OnboardingWizard: true,
        },
      },
    })
    await flushPromises()
    const view = wrapper.vm as unknown as { sidebarOpenOnMobile: boolean }
    view.sidebarOpenOnMobile = true
    await flushPromises()

    const escape = new KeyboardEvent('keydown', { key: 'Escape', cancelable: true, bubbles: true })
    document.dispatchEvent(escape)

    expect(escape.defaultPrevented).toBe(true)
    expect(view.sidebarOpenOnMobile).toBe(false)
    wrapper.unmount()
    vi.unstubAllGlobals()
  })
})

describe('AppSidebar', () => {
  beforeEach(() => {
    resetMocks()
    resetDensityForTests()
  })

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
    expect(sidebar.find('a[title="Downloads"]').attributes('aria-label')).toBe('Downloads')
    for (const group of NAV_GROUPS) {
      for (const item of group.items) {
        expect(sidebar.find(`a[href="${item.to}"]`).attributes('aria-label')).toBe(item.label)
      }
    }
    await sidebar.find('[data-testid="nav-drawer-toggle"]').trigger('click')
    expect(wrapper.emitted('toggle')).toHaveLength(1)
  })
})

describe('remediated controls preserve visible focus indicators', () => {
  const REMEDIATED_FILES = [
    'components/CommandPalette.vue',
    'components/StatusBar.vue',
    'views/DashboardView.vue',
    'views/SearchView.vue',
    'views/AccountsView.vue',
  ]

  it.each(REMEDIATED_FILES)('%s has no bare focus:outline-none without a visible replacement', (relPath) => {
    const source = readFileSync(resolve(__dirname, '../..', relPath), 'utf8')
    const classAttrs = [...source.matchAll(/\bclass="([^"]*)"/g)].map((m) => m[1])
    const bareOutlineNone = classAttrs.filter((cls) => {
      const tokens = cls.split(/\s+/)
      if (!tokens.includes('focus:outline-none')) return false
      return !tokens.some((t) => /^(?:focus|focus-visible):(?:ring|border|outline-(?!none))/.test(t))
    })
    expect(bareOutlineNone).toEqual([])
  })
})
