/**
 * Centralized design-system configuration for Syncify.
 *
 * Numeric dimensions and visual colors live in CSS tokens (`styles/tokens.css`
 * and `styles/main.css`) so runtime theme and density changes cascade without
 * rebuilding. This module holds the shared TypeScript defaults and policies
 * consumed by `components/ui/*` and `ToastNotifications.vue`.
 */

export const DESIGN_SYSTEM_DEFAULT_THEME = 'syncify' as const

export const DENSITY_MODES = ['cozy', 'compact'] as const
export type DensityMode = (typeof DENSITY_MODES)[number]
export const DESIGN_SYSTEM_DEFAULT_DENSITY: DensityMode = 'cozy'

/** `--target-touch` de tokens.css, para las alturas que calcula la virtualización. */
export const TOUCH_TARGET_PX = 44

/** `--density-row-height` de tokens.css en modo Compact (C-64, X-74). */
export const COMPACT_TRACK_ROW_HEIGHT_PX = 38

export const DENSITY_ROW_HEIGHTS = {
  track: { cozy: 56, compact: COMPACT_TRACK_ROW_HEIGHT_PX },
  trackGroup: { cozy: 52, compact: COMPACT_TRACK_ROW_HEIGHT_PX },
  album: { cozy: 76, compact: 58 },
  artist: { cozy: 76, compact: 58 },
  artistTrack: { cozy: 64, compact: COMPACT_TRACK_ROW_HEIGHT_PX },
  playlistTrack: { cozy: 52, compact: COMPACT_TRACK_ROW_HEIGHT_PX },
  lyricsTrack: { cozy: 64, compact: COMPACT_TRACK_ROW_HEIGHT_PX },
  metadataTrack: { cozy: 64, compact: COMPACT_TRACK_ROW_HEIGHT_PX },
  download: { cozy: 44, compact: COMPACT_TRACK_ROW_HEIGHT_PX },
  queueTrack: { cozy: 56, compact: COMPACT_TRACK_ROW_HEIGHT_PX },
} as const

export const MODAL_SIZES = {
  sm: 'var(--modal-w-sm)',
  md: 'var(--modal-w-md)',
  lg: 'var(--modal-w-lg)',
  xl: 'var(--modal-w-xl)',
} as const

export type ModalSize = keyof typeof MODAL_SIZES
export type ModalPlacement = 'center' | 'top' | 'right'

export const MODAL_DEFAULTS = {
  size: 'md' as ModalSize,
  placement: 'center' as ModalPlacement,
  persistent: false,
  hideClose: false,
  hideHeader: false,
  flushBody: false,
  closeLabel: 'Close modal',
  closeTestid: 'modal-close',
  role: 'dialog' as 'dialog' | 'alertdialog',
  layer: 'modal' as 'modal' | 'dialog',
} as const

export const TOAST_POLICY = {
  maxVisible: 3,
  longTextThreshold: 140,
  copiedFeedbackMs: 1600,
} as const

export const OVERLAY_LAYERS = {
  popover: 'var(--z-popover)',
  modal: 'var(--z-modal)',
  toast: 'var(--z-toast)',
  dialog: 'var(--z-dialog)',
} as const

export const WORKSPACE_LAYOUT = {
  railWidth: 'var(--split-rail-w)',
  inspectorWidth: 'var(--split-inspector-w)',
  drawerWidth: 'var(--drawer-w)',
  popoverWidth: 'var(--popover-w)',
  contentMax: 'var(--content-max)',
} as const
