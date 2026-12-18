/**
 * Registro único de iconos (Material Symbols Outlined), tomado del
 * «Unified Iconography Manual» de Stitch (proyecto Syncify).
 *
 * - `ICONS` da a cada uso semántico de la app su símbolo: las pantallas piden
 *   `ICONS.status.error`, no `'error'`, y cambiar un icono es cambiar una línea.
 * - `ICON_SIZES` es la escala de 5 pasos de tokens.css (--icon-size-*).
 * - Peso 300 por defecto; activo/seleccionado = relleno y peso 400 (`AppIcon active`).
 */

export const ICON_SIZES = {
  /** 14px: migas, densidad, cerrar pequeño, iconos de píldora y de filtro. */
  xs: 'var(--icon-size-xs)',
  /** 16px: navegación lateral, botones en línea. */
  sm: 'var(--icon-size-sm)',
  /** 18px: acciones de cabecera, búsqueda, marca. */
  md: 'var(--icon-size-md)',
  /** 20px: cabeceras de página, avisos, saltar pista. */
  lg: 'var(--icon-size-lg)',
  /** 28px: transporte principal del escenario de reproducción. */
  xl: 'var(--icon-size-xl)',
} as const

export type IconSize = keyof typeof ICON_SIZES

export const ICONS = {
  nav: {
    dashboard: 'dashboard',
    library: 'library_music',
    playlists: 'queue_music',
    favorites: 'favorite',
    reviews: 'rate_review',
    downloads: 'download',
    migrate: 'swap_horiz',
    accounts: 'manage_accounts',
    metadata: 'sell',
    lyrics: 'lyrics',
    logs: 'terminal',
    settings: 'settings',
    collapseSidebar: 'dock_to_left',
    inspector: 'dock_to_right',
    notifications: 'notifications',
    notificationsActive: 'notifications_active',
    notificationsEmpty: 'notifications_off',
    back: 'chevron_left',
    forward: 'chevron_right',
    breadcrumb: 'chevron_right',
    wizardBack: 'arrow_back',
    next: 'arrow_forward',
    sortDescending: 'arrow_downward',
    dropdown: 'arrow_drop_down',
    expand: 'expand_more',
    less: 'expand_less',
    collapse: 'keyboard_arrow_down',
    openPlayer: 'open_in_full',
    external: 'open_in_new',
    fullscreen: 'fullscreen',
    help: 'help',
    close: 'close',
    rowMenu: 'more_vert',
    moreMenu: 'more_horiz',
  },
  media: {
    play: 'play_arrow',
    playLine: 'play_circle',
    pause: 'pause',
    previous: 'skip_previous',
    next: 'skip_next',
    shuffle: 'shuffle',
    repeat: 'repeat',
    volume: 'volume_up',
    equalizer: 'equalizer',
    album: 'album',
    track: 'music_note',
    booklet: 'menu_book',
    pdf: 'picture_as_pdf',
    zoom: 'zoom_in',
    artist: 'person',
    image: 'image',
  },
  library: {
    addToPlaylist: 'playlist_add',
    playQueue: 'playlist_play',
    removeFromQueue: 'playlist_remove',
    queue: 'queue',
    listView: 'view_list',
    gridView: 'grid_view',
    sort: 'sort',
    filter: 'filter_list',
    clearFilter: 'filter_list_off',
    search: 'search',
    noResults: 'search_off',
    findMatch: 'manage_search',
    smart: 'auto_awesome',
    autoFix: 'auto_fix_high',
    animatedCover: 'motion_photos_on',
    savedFilters: 'bookmarks',
    pin: 'push_pin',
    dragHandle: 'drag_indicator',
    tag: 'label',
  },
  sync: {
    sync: 'sync',
    twoWay: 'sync_alt',
    conflict: 'sync_problem',
    synced: 'cloud_done',
    offline: 'cloud_off',
    downloading: 'downloading',
    downloaded: 'download_done',
    importFile: 'upload_file',
    export: 'ios_share',
    route: 'cable',
    hub: 'hub',
    sourceTree: 'account_tree',
    linked: 'link',
    unlinked: 'link_off',
    retry: 'refresh',
  },
  status: {
    check: 'check',
    success: 'check_circle',
    ready: 'task_alt',
    verified: 'verified_user',
    error: 'error',
    warningOutline: 'error_outline',
    warning: 'warning',
    blocked: 'gpp_bad',
    info: 'info',
    offline: 'wifi_off',
    loading: 'progress_activity',
    rateLimited: 'hourglass_top',
    waiting: 'hourglass_empty',
    scheduled: 'schedule',
    duration: 'timer',
    history: 'history',
    debug: 'bug_report',
    trace: 'troubleshoot',
  },
  action: {
    add: 'add',
    remove: 'remove',
    delete: 'delete',
    clearAll: 'delete_sweep',
    clean: 'cleaning_services',
    copy: 'content_copy',
    newFolder: 'create_new_folder',
    tune: 'tune',
    tools: 'build',
    rules: 'rule',
    followLine: 'my_location',
    fast: 'bolt',
    save: 'save',
    undo: 'undo',
    cloudDownload: 'cloud_download',
    priority: 'priority_high',
    edit: 'edit',
    feedback: 'chat',
    download: 'download_for_offline',
    hide: 'visibility_off',
    print: 'print',
  },
  system: {
    fingerprint: 'fingerprint',
    storage: 'hard_drive',
    key: 'key',
    engine: 'memory',
    endpoints: 'dns',
    quality: 'analytics',
    coverage: 'assessment',
    batches: 'layers',
    workspace: 'workspaces',
    components: 'widgets',
    tab: 'tab',
    window: 'web_asset',
    drawerOpen: 'menu_open',
    logFile: 'description',
  },
  /** Categorías de Settings (barra lateral de la pantalla). */
  settings: {
    shortcuts: 'keyboard',
    general: 'tune',
    appearance: 'palette',
    services: 'hub',
    quality: 'high_quality',
    metadata: 'tag',
    lyrics: 'lyrics',
    processing: 'graphic_eq',
    folders: 'folder_open',
    sync: 'sync',
    backup: 'backup',
    advanced: 'terminal',
  },
} as const

type Leaves<T> = T extends string ? T : { [K in keyof T]: Leaves<T[K]> }[keyof T]

/** Cualquier símbolo del registro: lo que acepta `AppIcon`. */
export type IconName = Leaves<typeof ICONS>

/** Lista plana y sin repetidos (la galería y los tests la usan). */
export const ICON_NAMES: readonly IconName[] = Array.from(
  new Set(
    Object.values(ICONS).flatMap((group) => Object.values(group) as IconName[]),
  ),
)
