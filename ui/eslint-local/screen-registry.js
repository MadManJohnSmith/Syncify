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
  'src/components/shell/**/*.vue',
  'src/components/ui/**/*.vue',
  'src/components/player/**/*.vue',
  'src/components/playlists/**/*.vue',
  'src/components/search/**/*.vue',
  'src/components/AccountEmail.vue',
  'src/components/AccountSyncProfile.vue',
  'src/components/AccountsSummary.vue',
  'src/components/CommandPalette.vue',
  'src/components/DisambiguationRepairReviewModal.vue',
  'src/components/DownloadDetailPanel.vue',
  'src/components/DownloadFailureGroups.vue',
  'src/components/DownloadFavoritesModal.vue',
  'src/components/DownloadJobPanel.vue',
  'src/components/DownloadJobStatusList.vue',
  'src/components/DownloadsEmptyState.vue',
  'src/components/EdicionesDePista.vue',
  'src/components/LibraryCatalogDedup.vue',
  'src/components/LibraryTabs.vue',
  'src/components/LocalLibrarySyncModal.vue',
  'src/components/LyricsTypeBadge.vue',
  'src/components/MetadataEditModal.vue',
  'src/components/MigrationPreviewIndicator.vue',
  'src/components/MigrationPreviewPanel.vue',
  'src/components/MigrationReviewPanel.vue',
  'src/components/MigrationTransferPanel.vue',
  'src/components/MusicBrainzMatchModal.vue',
  'src/components/PlaylistConflictModeDialog.vue',
  'src/components/PlaylistConflictReviewsDialog.vue',
  'src/components/PlaylistCover.vue',
  'src/components/PlaylistDuplicatesDialog.vue',
  'src/components/QualitySplitButton.vue',
  'src/components/RepairHistoryModal.vue',
  'src/components/ServiceConnectionModal.vue',
  'src/components/SpotifyApiConfigCard.vue',
  'src/components/StatusBar.vue',
  'src/components/StatusPill.vue',
  'src/components/TidalLoginPanel.vue',
  'src/components/TidalRepairReviewModal.vue',
  'src/components/ToastNotifications.vue',
  'src/components/TrackCover.vue',
  'src/components/UserReportsModal.vue',
  'src/components/UuidRenameRevertModal.vue',
  'src/components/settings/ServiceCard.vue',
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
]

export const LEGACY_VIEWS = [
  'src/views/SettingsView.vue',
  'src/views/settings/SettingsAdvanced.vue',
  'src/views/settings/SettingsAppearance.vue',
  'src/views/settings/SettingsBackup.vue',
  'src/views/settings/SettingsComposition.vue',
  'src/views/settings/SettingsDownloads.vue',
  'src/views/settings/SettingsGeneral.vue',
  'src/views/settings/SettingsLyrics.vue',
  'src/views/settings/SettingsLyricsCredentials.vue',
  'src/views/settings/SettingsMetadata.vue',
  'src/views/settings/SettingsProcessing.vue',
  'src/views/settings/SettingsQuality.vue',
  'src/views/settings/SettingsServices.vue',
  'src/views/settings/SettingsSync.vue',
  'src/views/settings/SliderInput.vue',
]

export const MAX_LEGACY_VIEWS = 15
