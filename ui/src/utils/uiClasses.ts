/**
 * Clases de botón y de campo que ya usa Biblioteca, en un solo sitio para que
 * las demás pestañas no inventen las suyas. Tailwind las encuentra aquí porque
 * `src/` entero está en su `content`.
 */

export const primaryButton =
  'px-5 py-2.5 bg-primary hover:bg-primary-hover text-on-accent rounded-xl text-sm font-medium shadow-lg shadow-primary/20 transition-all cursor-pointer flex items-center gap-2 disabled:opacity-50 disabled:cursor-not-allowed'

export const secondaryButton =
  'px-5 py-2.5 bg-white dark:bg-surface-dark border border-gray-200 dark:border-border-dark hover:bg-gray-50 dark:hover:bg-surface-highlight text-gray-700 dark:text-gray-300 rounded-xl text-sm font-medium transition-all cursor-pointer flex items-center gap-2 disabled:opacity-50 disabled:cursor-not-allowed'

export const dangerButton =
  'px-5 py-2.5 bg-white dark:bg-surface-dark border border-error/40 hover:bg-error/10 text-error rounded-xl text-sm font-medium transition-all cursor-pointer flex items-center gap-2 disabled:opacity-50 disabled:cursor-not-allowed'

/** Variantes compactas para barras de herramientas (misma familia, menos alto). */
export const compactPrimaryButton = primaryButton.replace('px-5 py-2.5', 'px-3.5 py-2')
export const compactSecondaryButton = secondaryButton.replace('px-5 py-2.5', 'px-3.5 py-2')
export const compactDangerButton = dangerButton.replace('px-5 py-2.5', 'px-3.5 py-2')

/** Píldora de filtro de Biblioteca (`filter-pill`). */
export const filterPill =
  'filter-pill px-3 py-1.5 rounded-full text-xs font-semibold flex items-center gap-2 whitespace-nowrap transition-all cursor-pointer'
export const filterPillOn = 'bg-primary/15 border border-primary/40 text-primary font-bold shadow-xs'
export const filterPillOff =
  'bg-white dark:bg-surface-dark border border-gray-200 dark:border-border-dark text-text-secondary hover:text-ink hover:border-gray-300 dark:hover:border-gray-600'

/** Campo de búsqueda y selector de Biblioteca. */
export const searchInput =
  'w-full pl-10 pr-10 py-2 bg-white dark:bg-surface-dark border border-gray-200 dark:border-border-dark rounded-xl text-sm text-ink focus:outline-none focus:ring-2 focus:ring-primary focus:border-transparent transition-all hover:border-gray-300 dark:hover:border-gray-600'
export const selectField =
  'py-2 px-3 bg-white dark:bg-surface-dark border border-gray-200 dark:border-border-dark rounded-xl text-sm text-ink focus:outline-none focus:ring-2 focus:ring-primary focus:border-transparent cursor-pointer max-w-[200px]'
