/**
 * Mapa de navegación del marco (Stitch «Estructura Base», sistema Tinta).
 *
 * Una sola fuente para la barra lateral agrupada, la barra inferior del modo
 * estrecho y la miga de pan de la cabecera: el título de cada sección es la
 * etiqueta de la barra lateral (decisión de diseño «titles match sidebar»).
 */

import { ICONS, type IconName } from '@/design/icons'

export interface NavItem {
  to: string
  label: string
  icon: IconName
  /** Canonical keyboard shortcut for this view (e.g. 'Ctrl+1', 'Ctrl+,'). */
  shortcut: string
  /** Prefijos de ruta que cuentan como esta sección (p. ej. /album/:id en Library). */
  prefixes?: string[]
  testid?: string
  /** Optional guided-tour anchor name. */
  tour?: string
}

export interface NavGroup {
  id: string
  /** `null` para el bloque sin encabezado (Dashboard). */
  label: string | null
  items: NavItem[]
}

export const NAV_GROUPS: NavGroup[] = [
  {
    id: 'overview',
    label: null,
    items: [{ to: '/dashboard', label: 'Dashboard', icon: ICONS.nav.dashboard, shortcut: 'Ctrl+1' }],
  },
  {
    id: 'collection',
    label: 'Collection',
    items: [
      { to: '/library', label: 'Library', icon: ICONS.nav.library, shortcut: 'Ctrl+2', prefixes: ['/library/', '/album/', '/artist/'], tour: 'library' },
      { to: '/playlists', label: 'Playlists', icon: ICONS.nav.playlists, shortcut: 'Ctrl+3' },
      { to: '/favorites', label: 'Favorites', icon: ICONS.nav.favorites, shortcut: 'Ctrl+4', testid: 'nav-sidebar-favorites' },
      { to: '/reviews', label: 'Reviews', icon: ICONS.nav.reviews, shortcut: 'Ctrl+5', testid: 'nav-sidebar-reviews' },
    ],
  },
  {
    id: 'transfer',
    label: 'Sync & Transfer',
    items: [
      { to: '/downloads', label: 'Downloads', icon: ICONS.nav.downloads, shortcut: 'Ctrl+6', tour: 'downloads' },
      { to: '/migration', label: 'Migrate', icon: ICONS.nav.migrate, shortcut: 'Ctrl+7' },
      { to: '/accounts', label: 'Accounts', icon: ICONS.nav.accounts, shortcut: 'Ctrl+8', tour: 'accounts' },
    ],
  },
  {
    id: 'enrichment',
    label: 'Enrichment',
    items: [
      { to: '/metadata', label: 'Metadata', icon: ICONS.nav.metadata, shortcut: 'Ctrl+9' },
      { to: '/lyrics', label: 'Lyrics', icon: ICONS.nav.lyrics, shortcut: 'Ctrl+0' },
    ],
  },
]

/** Destinos de la barra de estado: no están en la barra lateral del diseño. */
export const UTILITY_ITEMS: NavItem[] = [
  { to: '/logs', label: 'Logs', icon: ICONS.nav.logs, shortcut: 'Ctrl+Shift+L', testid: 'nav-status-logs' },
  { to: '/settings', label: 'Settings', icon: ICONS.nav.settings, shortcut: 'Ctrl+,', testid: 'nav-sidebar-settings', tour: 'settings' },
]

/** Single canonical list of all top-level views for CommandPalette and KeyboardShortcuts. */
export const ALL_NAV_ITEMS: readonly NavItem[] = [
  ...NAV_GROUPS.flatMap((g) => g.items),
  ...UTILITY_ITEMS,
]

/** Pestañas de la barra inferior en ventanas estrechas; «More» abre el menú completo. */
export const MOBILE_TABS: NavItem[] = ['/dashboard', '/library', '/playlists', '/downloads'].map(
  (to) => NAV_GROUPS.flatMap((g) => g.items).find((i) => i.to === to)!,
)

export function isItemActive(item: NavItem, path: string): boolean {
  if (path === item.to) return true
  return (item.prefixes ?? []).some((prefix) => path.startsWith(prefix))
}

export interface NavLocation {
  group: NavGroup | null
  item: NavItem
}

export function locate(path: string): NavLocation | null {
  for (const group of NAV_GROUPS) {
    const item = group.items.find((i) => isItemActive(i, path))
    if (item) return { group, item }
  }
  const utility = UTILITY_ITEMS.find((i) => isItemActive(i, path))
  return utility ? { group: null, item: utility } : null
}

/** Sub-página dentro de una sección, para el último tramo de la miga de pan. */
const SUBPAGES: Array<[RegExp, string]> = [
  [/^\/library$/, 'Tracks'],
  [/^\/library\/albums/, 'Albums'],
  [/^\/library\/artists/, 'Artists'],
  [/^\/library\/duplicates/, 'Duplicates'],
  [/^\/album\//, 'Album'],
  [/^\/artist\//, 'Artist'],
]

export interface Crumb {
  label: string
  to?: string
}

/** Grupo › sección › sub-página (los tramos que existan). */
export function breadcrumbFor(path: string): Crumb[] {
  const where = locate(path)
  if (!where) return []
  const crumbs: Crumb[] = []
  if (where.group?.label) crumbs.push({ label: where.group.label })
  const sub = SUBPAGES.find(([re]) => re.test(path))?.[1]
  crumbs.push(sub ? { label: where.item.label, to: where.item.to } : { label: where.item.label })
  if (sub) crumbs.push({ label: sub })
  return crumbs
}

/**
 * Canonical view title for a route path, derived from NAV_GROUPS, UTILITY_ITEMS,
 * and SUBPAGES so document.title stays aligned with the sidebar and breadcrumbs.
 */
export function routeTitleFor(path: string): string {
  const where = locate(path)
  if (!where) return ''
  if (path === where.item.to) return where.item.label
  const sub = SUBPAGES.find(([re]) => re.test(path))?.[1]
  if (sub) {
    return path.startsWith(`${where.item.to}/`) ? `${sub} - ${where.item.label}` : sub
  }
  return where.item.label
}

/** La barra de progreso global pide a la barra de estado que abra «Background Processes». */
export const OPEN_BACKGROUND_PROCESSES_EVENT = 'syncify:open-background-processes'
