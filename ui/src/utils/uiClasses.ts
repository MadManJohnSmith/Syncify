/**
 * Clases de botón y de campo que ya usa Biblioteca, en un solo sitio para que
 * las demás pestañas no inventen las suyas. Tailwind las encuentra aquí porque
 * `src/` entero está en su `content`.
 */

/** Botones: la receta vive en styles/buttons.css; estos nombres la aplican. */
export const primaryButton = 'btn btn--primary'
export const secondaryButton = 'btn btn--secondary'
export const dangerButton = 'btn btn--danger'

/** Variantes compactas (32px) para barras, cabeceras y tarjetas. */
export const compactPrimaryButton = 'btn btn--compact btn--primary'
export const compactSecondaryButton = 'btn btn--compact btn--secondary'
export const compactDangerButton = 'btn btn--compact btn--danger'

/** Píldora de filtro: la receta estándar vive en styles/filters.css (06 · Downloads). */
export const filterPill = 'filter-pill'
export const filterPillOn = 'is-on'
export const filterPillOff = ''
