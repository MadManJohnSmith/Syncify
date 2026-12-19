// Registro único de pantallas del sistema de diseño Syncify Default (Stitch).
// Lo comparten `ui/eslint.config.js` y `ui/src/__tests__/styles/designTokens.spec.ts`.
//
// `CURRENT_SCREENS`: componentes y vistas ya migrados; deben pasar
// `syncify/design-scale` sin `dark:*`, paletas crudas de Tailwind, alias legacy
// ni colores hex/rgb en `<template>`.
//
// `LEGACY_VIEWS`: vistas aún pendientes de migración (cuarentena Option A).
// Cada lote que migra una pantalla la mueve a `CURRENT_SCREENS` y baja
// `MAX_LEGACY_VIEWS` en el mismo PR hasta llegar a 0.

export const CURRENT_SCREENS = [
  'src/components/**/*.vue',
  'src/views/AccountsView.vue',
  'src/views/AlbumDetailView.vue',
  'src/views/ArtistDetailView.vue',
  'src/views/DashboardView.vue',
  'src/views/DownloadsView.vue',
  'src/views/FavoritesView.vue',
  'src/views/IdentityReviewsView.vue',
  'src/views/LibraryAlbumsView.vue',
  'src/views/LibraryArtistsView.vue',
  'src/views/LibraryDuplicatesView.vue',
  'src/views/LibraryView.vue',
  'src/views/LogsView.vue',
  'src/views/LyricsView.vue',
  'src/views/MetadataView.vue',
  'src/views/MigrationView.vue',
  'src/views/PlaylistView.vue',
  'src/views/SearchView.vue',
  'src/views/SettingsView.vue',
  'src/views/settings/**/*.vue',
]

export const LEGACY_VIEWS = []

export const MAX_LEGACY_VIEWS = 0
