/**
 * Mapa de navegación del marco (Stitch «Estructura Base», sistema Tinta).
 *
 * Una sola fuente para la barra lateral agrupada, la barra inferior del modo
 * estrecho y la miga de pan de la cabecera: el título de cada sección es la
 * etiqueta de la barra lateral (decisión de diseño «titles match sidebar»).
 */

import { ICONS } from '@/design/icons'

export interface NavItem {
  to: string
  label: string
  icon: string
  /** Prefijos de ruta que cuentan como esta sección (p. ej. /album/:id en Library). */
  prefixes?: string[]
  testid?: string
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
    items: [{ to: '/dashboard', label: 'Dashboard', icon: ICONS.nav.dashboard }],
  },
  {
    id: 'collection',
    label: 'Collection',
    items: [
      { to: '/library', label: 'Library', icon: ICONS.nav.library, prefixes: ['/library/', '/album/', '/artist/'], tour: 'library' },
      { to: '/playlists', label: 'Playlists', icon: ICONS.nav.playlists },
      { to: '/favorites', label: 'Favorites', icon: ICONS.nav.favorites, testid: 'nav-sidebar-favorites' },
      { to: '/reviews', label: 'Reviews', icon: ICONS.nav.reviews, testid: 'nav-sidebar-reviews' },
    ],
  },
  {
    id: 'transfer',
    label: 'Sync & Transfer',
    items: [
      { to: '/downloads', label: 'Downloads', icon: ICONS.nav.downloads, tour: 'downloads' },
      { to: '/migration', label: 'Migrate', icon: ICONS.nav.migrate },
      { to: '/accounts', label: 'Accounts', icon: ICONS.nav.accounts, tour: 'accounts' },
    ],
  },
  {
    id: 'enrichment',
    label: 'Enrichment',
    items: [
      { to: '/metadata', label: 'Metadata', icon: ICONS.nav.metadata },
      { to: '/lyrics', label: 'Lyrics', icon: ICONS.nav.lyrics },
    ],
  },
]

/** Destinos de la barra de estado: no están en la barra lateral del diseño. */
export const UTILITY_ITEMS: NavItem[] = [
  { to: '/logs', label: 'Logs', icon: ICONS.nav.logs, testid: 'nav-status-logs' },
  { to: '/settings', label: 'Settings', icon: ICONS.nav.settings, testid: 'nav-sidebar-settings', tour: 'settings' },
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

/** La barra de progreso global pide a la barra de estado que abra «Background Processes». */
export const OPEN_BACKGROUND_PROCESSES_EVENT = 'syncify:open-background-processes'
