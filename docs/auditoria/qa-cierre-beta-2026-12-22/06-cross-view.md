# 06 · Cross-view consistency

Branch `claude/beta-close-fixes` (draft PR #938), commit `bf5e436`. Read-only pass, no code changed.
Scope: the same entity (track, album, artist, playlist, account, quality, counts, download state, explicit, service, dates, durations) across every view, and whether shared components behave the same everywhere.
Method: four parallel code sweeps (tracks; albums/artists/playlists; shared components; counts/accounts/quality/dates), then spot checks of the top items in code (C-01, C-02, C-03, C-04, C-05, C-07, C-09, C-24 confirmed line by line).

Legend. Severity: **blocker** (wrong data or a destructive mistake in normal use), **major** (visible inconsistency or broken action), **minor** (small mismatch), **polish** (cosmetic). Layer: **FE** = frontend only, **RS** = Rust (CI-only verification), **both**.
"Tracked" names an existing issue or a beta-close report number (from the beta-close thread's list) that already covers part of the item; the item stays here when it adds something that list doesn't say.

---

## A. Wrong data or wrong action

### C-01 · Album and Artist detail heart always starts empty; clicking it removes an existing favorite — blocker · both
- Where: `ui/src/views/AlbumDetailView.vue:202,278-284`; `ui/src/views/ArtistDetailView.vue:290,532-541`; `src-tauri/src/commands/library.rs` LibraryAlbumDetail / LibraryArtistDetail (no `is_favorite`); `favorites.rs` toggle uses `CASE WHEN is_favorite = 0 THEN 1 ELSE 0`.
- Evidence: `const isFavorite = ref(false)` is never set from the loaded album/artist, and neither payload carries `is_favorite`. On an album that is already a favorite the heart reads "Add to favorites" and the toggle un-favorites it. Failures only go to console.error.
- Fix: return `albums.is_favorite` / `artists.is_favorite` from get_album / get_artist, set `isFavorite` on load, toast on failure.

### C-02 · Library context menu: "From Qobuz/Tidal/Deezer" and "View on Spotify/Qobuz" never appear — major · FE
- Where: `LibraryView.vue:858,859,876,922,927` vs `mapToTrack` (`LibraryView.vue:2416`); services seeded lowercase in `migrations/0002_normalize_schema.sql:261-267`.
- Evidence: `contextMenu.track?.services.includes('Qobuz')` compares against `'qobuz'`, `'tidal'`…, so every check is false.
- Fix: one `hasService(track, id)` that compares canonical lowercase ids; display names only through the shared formatter (C-24).

### C-03 · A batched toast that turns into an error can still disappear — major · FE
- Where: `composables/useToast.ts:195-212` (merge branch), `374-385` (resumeToast).
- Evidence: the merge updates `type` and `timerRemaining` but not `autoDismiss`/`duration`. A success batch that receives an error keeps `autoDismiss=true`; on hover then mouse-out, `remaining = 0` → `dismissToast`. Breaks the rule "error toasts are persistent".
- Fix: in the merge branch also set `existing.duration = duration; existing.autoDismiss = duration > 0`.

### C-04 · Album detail keeps showing the previous album when you open another one — major · FE
- Where: `AlbumDetailView.vue:205` (`const albumId = Number(route.params.id)`, read once, no watch); `App.vue:112` renders `<component :is>` with no `:key`. Callers: `SearchView.vue:859-863`, `FullscreenPlayer.vue:1126`.
- Evidence: /album/1 → /album/2 reuses the instance. ArtistDetailView already does it right (computed id + `watch(route.params.id)`).
- Fix: copy the ArtistDetailView pattern and reset `album`/`isFavorite` on change.

### C-05 · Playlist header shows invented "0m · 0 MB"; every track row says "Recently" — major · both
- Where: `PlaylistView.vue:328-330` (`(selectedPlaylist as any).duration || '0m'`, `size || '0 MB'`), `1274` (`addedDate: 'Recently'`), `1129-1134` (Favorites pseudo-playlist `'0h 0m'`, `'0 GB'`), `580` (raw `last_synced_at`).
- Evidence: the Playlist type has no duration/size; `playlist_tracks.added_at` exists in the DB but is not sent.
- Fix: return `added_at`, total `duration_ms` and downloaded size from the playlist page; format with the shared helpers (C-30/C-31); show "—" when unknown.

### C-06 · "In N playlists" badge counts local playlists but its popover drops them — major · RS
- Where: `library_query.rs:579-599` (playlist_count_sql, no account join) vs `1673-1686` (get_track_detail memberships, `JOIN accounts` INNER); local playlists have `account_id NULL` (`library.rs:2344`).
- Evidence: a track only in a local playlist shows "1" and an empty popover. The beta-close thread noted this as a known limitation of #47.
- Fix: LEFT JOIN accounts/services in that branch and COALESCE the service to `local`.
- Tracked: beta report 47 (limitation noted, not fixed).

### C-07 · Library menu "New Playlist..." makes a playlist called "New Playlist" on account 1 and doesn't add the track — major · FE
- Where: `LibraryView.vue:896` (`libraryApi.createPlaylist(1, 'New Playlist'); loadPlaylists()`).
- Evidence: hardcoded account id and name, not awaited, refresh runs before create, clicked track never added.
- Fix: open the same create-playlist modal PlaylistView uses, then add `contextMenu.track.id` and refresh; use the local-playlist owner, not id 1.

### C-08 · Now-playing marker never shows in any track list — major · FE
- Where: `LibraryView.vue:1173,1178,1196` (row uses `track.isPlaying`), `2456` (`isPlaying: false` always).
- Evidence: nothing updates it; no other list (Playlist, Album, Artist, Search, Favorites) marks the current track.
- Fix: shared `useIsCurrentTrack(id)` (compare with `playerCurrent.value?.id`) used by every track row.

### C-09 · Library "Hi-Res" filter pill also returns CD-quality tracks — major · FE
- Where: `LibraryView.vue:2144` (`{ id: 'flac', label: 'Hi-Res' }`), `2572` (pushes `'hi_res', 'cd_quality'`).
- Fix: rename the pill "Lossless" (same behaviour) or add a separate Hi-Res pill that applies only `hi_res`. Keep the filter.

### C-10 · Onboarding "High Quality" means lossless; Settings "High" means 320 kbps lossy — major · FE
- Where: `OnboardingWizard.vue:536-549` (balanced = "High Quality" → `lossless`, saver = "Good Quality" → `high`) vs `SettingsQuality.vue:26,133`.
- Fix: onboarding reads labels from the shared tier table (C-11).

### C-11 · The three quality tiers carry six different names — major · FE
- Where: `utils/downloadQuality.ts:6-10` (Hi-Res / CD / 320) and `28-41` (Hi-Res Lossless / Lossless / AAC 320 kbps); `DownloadJobPanel.vue:213-218` (High (lossy)); `SettingsQuality.vue:24-26,129-134`; `QualityPresetSection.vue:19-21`; `libraryUrlState.ts:118-120` (CD Quality / Lossy); `FullscreenPlayer.vue:1256`.
- Evidence: a job picked as "320" reads "High (lossy)" in the job panel and "AAC 320 kbps" in its rows. The 'high' tier is always called AAC although Qobuz's is MP3 320 (`downloadQuality.ts:38-40`). Hi-Res is "up to 192kHz" and "96kHz+" on the same Settings page. Two normalizers disagree (`api/settings.ts:244-252` vs `api/library.ts:1295-1311`: `any`, `aac`, `mp3` map differently).
- Fix: one tier table (value, short label, long label, spec) in downloadQuality.ts and one normalizer; every view, Settings, onboarding and the split button read from it. Call the lossy tier "320 kbps (lossy)".

### C-12 · The same file's delivered quality is printed four ways; the full player turns 44.1 kHz into "44kHz" — minor · both
- Where: Library `library_query.rs:377-383` ("FLAC 24/96"); Downloads `downloadQuality.ts:72-74` ("FLAC 24-bit / 96.0kHz"); `FullscreenPlayer.vue:1199-1224` (`toFixed(0)` → "44kHz", "88kHz"; uses `sources[0]`, not the best source); `MetadataView.vue:3243` ("44,100 Hz"); duplicates `track_duplicates.rs:438-460` ("qobuz FLAC 24/96"); `CommandPalette.vue:98` (raw). Library keeps its own `getQualityBadgeStyle` (`LibraryView.vue:4310-4318`) next to `serviceBadges.ts:getQualityStyle`.
- Fix: one `formatAudioSpec({format, bitDepth, sampleRate, bitrate})` (44.1 kept); Rust returns the parts; one quality badge style.

### C-13 · Dashboard KPIs count raw tables, Library counts live tracks (issue #896 still holds, and also covers tracks and "downloaded") — major · both
- Where: `DashboardView.vue:85,94,107,759-770` → `dashboard.rs:197-216` → `library_stats` view (`migrations/0110…:226-240`, `COUNT(*)` of tracks/albums/artists/downloads). Library: `library_query.rs:1230-1238,1286-1322` (live membership); Albums `library_albums.rs:224-227`; Artists `library_artists.rs:226-251`. Snapshot `dashboard.rs:65-82` uses a third definition.
- Evidence: Dashboard "downloaded" = `COUNT(*) FROM downloads` (missing files and orphaned rows included) vs Library chip = file present and not missing. Dashboard already loads `libraryCounts` (`DashboardView.vue:1148`) and doesn't use it for the KPIs.
- Fix: KPIs from `libraryCounts` (.total/.albums/.artists/.downloaded), or move library_stats and the snapshot to the live definitions from library_query.rs.
- Tracked: #896 (albums/artists only; tracks, downloaded and the snapshot are new here).

### C-14 · "Duplicates" means three different things on Dashboard, Reviews and the Library chip — major · both
- Where: Dashboard `dashboard.rs:406-425` (`SUM(cnt-1)` by title + primary artist, no liveness, live vs studio counted); Reviews/Duplicates tab: cluster count from get_track_duplicate_clusters; Library chip `library_query.rs:855-861` (tracks in clusters ∪ identity merge groups).
- Fix: Dashboard returns `clusters.len()` from the same source; Library chip counts the cluster set (or Reviews/Duplicates also list the identity groups).

### C-15 · Dashboard "Review N" leaves out playlist conflicts that Reviews "All" counts — minor · FE
- Where: `DashboardView.vue:39,126,790-795,1123-1131` vs `IdentityReviewsView.vue:69-75,100-104`.
- Fix: one `usePendingReviews()` composable with the four sources, used in both.

### C-16 · One album's track count is computed five ways — major · RS
- Where: Albums tab `library_albums.rs:216` (live tracks); Album detail `library.rs:1143-1148,1215` (fetch_release_tracks, UPC siblings + links); Artist discography `library.rs:1046-1057` (own + links); Favorites `favorites.rs:230` / `FavoritesView.vue:786` (`al.total_tracks`, declared by the service); Dedup `services/library_dedup.rs:422-424`.
- Evidence: the same album can read 3, 12, 0 and "Tracklist not expanded" depending on the screen; Favorites' Play then says "N tracks queued" with the detail count (`FavoritesView.vue:383`).
- Fix: one SQL helper on `album_release_track_ids`/fetch_release_tracks for discography, favorites and dedup; show "N of M in library" where the live and declared counts differ.

### C-17 · An artist's album and track counts differ between the list, the detail page and Dedup — major · RS
- Where: list `library_artists.rs:238` (distinct albums of live tracks); detail `library.rs:1027-1035` (`COUNT(*) FROM album_artists`, stubs included); Dedup `library_dedup.rs:591-593,748-749` (raw `COUNT(*) FROM track_artists`). UI: `LibraryArtistsView.vue:445`, `DashboardView.vue:591`, `ArtistDetailView.vue:58,127`, `LibraryCatalogDedup.vue:182`.
- Fix: define both counts once (the artist_rows CTE) and reuse in fetch_artist and library_dedup; show stub albums as a separate "N more without tracklist".

### C-18 · Artist discography shows stub albums as "Unknown • 0 tracks" with no hint — major · both
- Where: `library.rs:1044-1063` (joins album_artists without `is_stub`); `ArtistDetailView.vue:150-168`. Favorites already labels these "Tracklist not expanded" (`FavoritesView.vue:786-787`).
- Fix: return `is_stub` and reuse the Favorites label/badge. Do not hide them: the empty-album cause is still under investigation (beta reports 42/43).

### C-19 · Album artist and year differ between the Library row, the detail page and Favorites — minor · RS
- Where: `library_albums.rs:197-214` (primary artist, LIMIT 1; year falls back to MAX track year) vs `library.rs:1186-1191` (GROUP_CONCAT of all album_artists, no order; year only from release_date) vs `favorites.rs:213`.
- Fix: one SQL fragment for album artist (primary, ordered) and year, shared by the three.

### C-20 · The Favorites playlist and the Favorites view list different track sets — major · both
- Where: `PlaylistView.vue:1360-1364` → get_favorite_tracks (`library.rs:2522-2562`, one row per favorited release) vs `FavoritesView.vue:120` → get_favorites_tracks (`favorites.rs:72-92`, one row per track). Also `CommandPalette.vue:589-596`.
- Fix: one backend source (dedupe by track id) and one count. The Playlists "Favorites" entry also shows "0 tracks" until opened (`PlaylistView.vue:93,1396-1398`): load its total with the catalog.

### C-21 · Favorites uses a looser definition than Library and shows "100+" instead of a total — minor · both
- Where: `favorites.rs:88,117` (`is_favorite = 1`, no membership/quarantine filter), `209-235` (albums include stubs); `FavoritesView.vue:199-208,525` (`${tracks.length}+`). The service column is one arbitrary source (`favorites.rs:82-89,111-119`, `s.name` not aggregated under `GROUP BY t.id`).
- Fix: a favorites count command (or `query_library_counts.favorites`) with the same quarantine mode; `GROUP_CONCAT(DISTINCT s.name)` for services. Keep favorite stubs visible.

### C-22 · Accounts cards: totals for only the newest active account, "Imported" from one table, Playlists include deleted ones — major · both
- Where: `service.rs:1362-1364,1372-1377` → `useAccountsStatus.ts:540-556` → `AccountsView.vue:189,198,205`. Compare Dashboard per-account (`DashboardView.vue:900-910`, union of four membership sources, live).
- Evidence: `(SELECT COUNT(*) FROM playlists p WHERE p.account_id = a.id)` has no `deleted_at IS NULL`. "Local Library" (`AccountsView.vue:666,3268-3276`) shows the whole library's track count as the folder's count.
- Fix: add `deleted_at IS NULL`; compute Imported from the same by_account union as query_library_counts; sum the service's accounts or say which account the card shows; Local Library uses the downloaded count.

### C-23 · Downloads header "N Tracks" counts queue rows including cancelled ones; tabs mix two sources — minor · both
- Where: `DownloadsView.vue:11,915-925` → `queue.rs:2787` (total includes cancelled); Active/Queued tabs use loaded-list length, KPI strip uses stats.
- Fix: label "items" (or count distinct track ids), drive every tab from queueStats, add a Cancelled tab or leave cancelled out of the total.

## B. Same thing, different words, names or formats

### C-24 · Service names leak raw ("Apple_music", "Connected to spotify", "qobuz") and five name maps exist — major · FE
- Where: `useAccountsStatus.ts:549` (`charAt(0).toUpperCase()` → "Apple_music", "Soundcloud") used across `AccountsView.vue:168,242,246,254,487,1225,1329`; toasts `AccountsView.vue:2607-2610,2679`; `StatusBar.vue:187,890`; `FavoritesView.vue:686,793,909`; `AccountsSummary.vue` tooltip; `LibraryAlbumsView.vue:529-535`, `LibraryArtistsView.vue:458-464`, `ArtistDetailView.vue:224-234`; `LibraryDuplicatesView.vue:290-305`; `MigrationMultiSourcePanel.vue:269-272,394`; `PlaylistView.vue:573`; `LibraryView.vue:1577,3940-3951` (map has `apple`, DB has `apple_music`); `CommandPalette.vue:97,408` ("qobuz,tidal"); `CatalogProviderResults.vue:47,61-63` ("account #N"); `EdicionesDePista.vue:109-119`; `useNotificationListener.ts:28,442,455`.
- Evidence: name maps in formatServiceName (`useGlobalTasks.ts:45`), `formatPlaylistServiceName` (`playlistCatalog.ts:107`), serviceLogos labels, SettingsServices configs, EdicionesDePista. YouTube Music and Local are in none.
- Fix: one `serviceDisplayName()` plus one `<ServiceBadges :services>` (ServiceLogo + name) used in every place listed.

### C-25 · Brand colours come from three sources and raw ids miss the badge map (Apple Music rows grey) — minor · FE
- Where: `utils/serviceBadges.ts:7-19` (keys `'apple music'`/`'apple'`; `'apple_music'` → `bg-gray-500`); `SettingsServices.vue:340-370` (hex, likely dead since ServiceCard renders ServiceLogo); `tokens.css:96-98` (`--provider-*`); `PlaylistView.vue:2497-2507` (own getServiceColor).
- Fix: getServiceStyle on the `--provider-*` tokens keyed by canonical id; drop the other two maps.
- Tracked: beta report 50 (brand palettes) — this is the plumbing it needs.

### C-26 · Account labels formatted ad hoc in seven places with four fallbacks — minor · FE
- Where: canonical `useAccountsStatus.ts:233 formatAccountLabel`. Ad hoc: `DashboardView.vue:905`, `LibraryAlbumsView.vue:278`, `LibraryArtistsView.vue:251` (raw service name), `DownloadsView.vue:608`, `DownloadFavoritesModal.vue:394`, `LibraryDuplicatesView.vue:302`, `AccountsSummary.vue`, `PlaylistView.vue:1552`.
- Evidence: fallbacks read "Identity not provided", "Account 12", "Account #12", "Unknown account". LibraryArtistsView also renders its own badges instead of AccountsSummary (`449-457`).
- Fix: formatAccountLabel everywhere (optional `withService`), AccountsSummary in LibraryArtistsView.

### C-27 · Email reveal never appears when an account has both a name and an email — minor · FE
- Where: `AccountsView.vue:303,1337` pass `formatAccountLabel(account)`; `AccountEmail.vue:36` is a button only when `text === account.email`.
- Fix: render the name and `<AccountEmail :text="identity.email">` separately.

### C-28 · Connection state: four vocabularies, and the status bar counts expired accounts as online — major · FE
- Where: `AccountsView.vue:174,2241`; `DashboardView.vue:170,907,937`; `SettingsServices.vue:446-455` ("Token Expired / Re-auth Required"); `StatusBar.vue:186-195,790-792,891` (`online: s.connected`).
- Evidence: the status bar shows accounts with invalid credentials as "Connected"; the Dashboard KPI excludes them (`connected && !credentials_invalid`, `DashboardView.vue:816`).
- Fix: one `serviceConnectionState(status)` → {state, label} (Connected / Reconnect required / Not connected) for all four; status bar uses `connected && !credentials_invalid`.

### C-29 · SQLite UTC timestamps read as local time (Accounts "Last synced" off by 6 h in Mexico, or "NaN days ago" on WebKit) — major · FE
- Where: `useAccountsStatus.ts:551,581-591`; `FavoritesView.vue:287-291`; `MigrationView.vue:1033`; `PlaylistView.vue:580` (prints the raw string). Correct parsers already exist: `DashboardView.vue:742` (sqliteUtc) and `utils/statusTelemetry.ts:45` (parseSqliteUtc).
- Fix: parseSqliteUtc everywhere a DB timestamp is shown.

### C-30 · Relative times in three styles; absolute dates mix system locale and en-US — minor · FE
- Where: relative: `statusTelemetry.ts:58` ("5 min ago"), `DashboardView.vue:733-739` ("5m ago"), `useAccountsStatus.ts:581` ("Just now"). Absolute: `FavoritesView.vue:291`, `SettingsSync.vue:189`, `RepairHistoryModal.vue:242`, `FullscreenPlayer.vue:1304`, `AccountsView.vue:1704`, `useToast.ts:150` (system locale) vs `MigrationPreviewIndicator.vue:31`, `MigrationView.vue:2380` ('en-US'). `LibraryArtistsView.vue:465` prints the raw DB string.
- Fix: `utils/time.ts` with formatRelativeTime (from statusTelemetry), formatDate/formatDateTime in a fixed English locale.

### C-31 · About 15 duration formatters that disagree (3:59.6 is "4:00" in the player, "3:59" in lists; hours only in the player) — minor · FE
- Where: `SearchView.vue:362`, `LyricsView.vue:1638,3313`, `IdentityReviewsView.vue:180`, `MetadataView.vue:3219`, `ArtistDetailView.vue:548`, `LibraryDuplicatesView.vue:282`, `AlbumDetailView.vue:293,305`, `CatalogAlbumDetail.vue:179`, `CatalogProviderResults.vue:331`, `LibraryView.vue:2411`, `PlaylistView.vue:1258`, `SidebarPlayerDock.vue:160`, `StatusBar.vue:651`, `FullscreenPlayer.vue:1282,1311`, `DashboardView.vue:746`, `SeekBar.vue:55`, `downloadPhase.ts:149`.
- Fix: `formatTrackDuration(ms)` (floor, h:mm:ss, "—" when missing) and `formatTotalDuration`.

### C-32 · File sizes formatted seven ways ("1228.8 MB" in the player) — polish · FE
- Where: `DashboardView.vue:724`, `StatusBar.vue:814`, `utils/downloadRow.ts:98`, `OnboardingWizard.vue:687`, `FullscreenPlayer.vue:1293`, `MetadataView.vue:3234`, `DownloadFavoritesModal.vue:400`.
- Fix: export downloadRow's formatBytes and use it everywhere.

### C-33 · No shared pluralisation or separator: "1 tracks", "•" vs "·", "Unknown" year vs omitted — polish · FE
- Where: `AlbumDetailView.vue:62`; `ArtistDetailView.vue:58,62,165`; `FavoritesView.vue:786`; `PlaylistView.vue:93,131,182,236,326`; `CatalogAlbumDetail.vue:43`; `CatalogArtistDetail.vue:20,59`; `CatalogProviderResults.vue:164`; `LibraryCatalogDedup.vue:151,182` (vs correct pluralisation in `LibraryAlbumsView.vue:503`, `LibraryArtistsView.vue:440-442`, `DashboardView.vue:347,591`).
- Fix: `countLabel(n, 'track')` and one separator ("·").

### C-34 · "Unknown Artist/Album" placeholders in two casings; "Unknown Album" leaks into the player — polish · both
- Where: `favorites.rs:213,254`; `SearchView.vue:129,131`; `PlaylistView.vue:1271-1272`; `LibraryView.vue:2430`; `CommandPalette.vue:407`; `LyricsView.vue:1583,2363` (filters the magic string); vs "Unknown artist" in `FavoritesView.vue:683`, `DashboardView.vue:266,306,440,464`, `LibraryDuplicatesView.vue:417,491`, `LibraryAlbumsView.vue:494`. Spanish guillemets «Merge all» in `LibraryCatalogDedup.vue:165,197`.
- Fix: keep null in data, render one constant at display time; plain quotes.

### C-35 · Spanish text in the English UI — major · both
- Where: `components/EdicionesDePista.vue` (whole panel inside MetadataEditModal: "Ediciones", "Cargando…", "Sin otras apariciones", "También aparece en N álbumes · N por revisar", "Comprobada/Por revisar", "Confirmar/Descartar"); `FullscreenPlayer.vue:1232-1248` (quality tooltip "Streaming desde … calidad obtenida (stream verificado)", chip "por metadatos", service uppercased raw "APPLE_MUSIC"); Rust errors shown in toasts: `services/streaming.rs:248-256` ("No se pudo resolver ninguna fuente reproducible"), `download/qobuz.rs:473,807,819,2437` ("Tu cuenta de Qobuz está desconectada…"); `LibraryView.vue:3305` matches the Spanish sentence to pick its hint.
- Fix: translate; give the streaming error a stable code (e.g. `NoPlayableSource`) and match on the code; keep Spanish only in logs. EdicionesDePista also needs ErrorMessage/SkeletonRows/EmptyState.

### C-36 · `display_title` used only by Library and Metadata — minor · FE
- Where: `LibraryView.vue:2428`, `MetadataView.vue:1721` vs raw `title` in `SearchView.vue:128,843`, `PlaylistView.vue:1270`, `LyricsView.vue:222`, `AlbumDetailView.vue:146`, `ArtistDetailView.vue:219`, `CommandPalette.vue:405`.
- Evidence: the mini and full player show a different title depending on where playback started.
- Fix: one `trackDisplayTitle(item)` in every mapper and toPlayerTrack.

### C-37 · Only one primary artist shown, picked arbitrarily — minor · both
- Where: `library_query.rs:347-349` (`role = 'primary' LIMIT 1`, no ORDER BY); `favorites.rs:78`. Collaborators only on Artist detail (`ArtistDetailView.vue:220-227`).
- Fix: one ordered artist display string from SQL plus `formatArtists()`.

## C. Same entity, different actions

### C-38 · No central context-menu registry; four hand-built menus with different items, and most surfaces have none (right-click does nothing) — major · FE
- Where: `LibraryView.vue:805-1010`, `MetadataView.vue:1393-1414` (only 2 items), `PlaylistView.vue:895-941` (playlist), `FullscreenPlayer.vue:587-602` (queue). `App.vue:207-211` blocks the native menu. No menu on Favorites, Album/Artist detail, Library Albums/Artists, Search/catalog, playlist track rows, mini player, Downloads.
- Evidence: the queue has "Go to album/artist" which Library lacks; casing "Play Now" vs "Play now"; z-index 50 / 100 / 300; the queue computes its own position with fixed sizes instead of clampContextMenuPosition. "Add to Play Queue" and "Add to Playlist" share an icon; queueing uses three icons across views.
- Fix: `menus/{track,album,artist,playlist}Actions.ts` ({id, label, icon, when, run}) + one `<ContextMenu>` (z-popover token, measureAndClampContextMenu). Keep every existing item; sentence case.
- Tracked: beta report 49 (pending). This item adds the inventory and differences.

### C-39 · Only Library can favorite a track; Favorites can't remove one; no heart in the players — major · FE
- Where: single caller of toggleTrackFavorite `LibraryView.vue:1343-1353,3759-3780`. None in FavoritesView, PlaylistView, AlbumDetailView, ArtistDetailView, SearchView, FullscreenPlayer, SidebarPlayerDock.
- Fix: shared `TrackFavoriteButton` (optimistic, rollback, toast) in the shared row and the full player.

### C-40 · Album detail rows: can't play one track, numbers by position not track/disc number, queue uses album artist for every track — major · FE
- Where: `AlbumDetailView.vue:133-171` (`index + 1`, no click/dblclick/menu), `231-240` (`artist: album.value?.artist_name`).
- Fix: play-from-here on double-click, track_number grouped by disc_number, `t.artist_name` in toPlayerTrack, shared row and menu.

### C-41 · Artist detail rows can't be played and covers are matched by album title — major · both
- Where: `ArtistDetailView.vue:203-247,385-391,497-503` (`find(a => a.title === albumTitle)` though `albumId` exists).
- Evidence: same-title editions get the wrong cover; appearances on other artists' albums get none. A load-more error replaces the loaded rows (`v-if="tracksError"`).
- Fix: covers by albumId, play-from-here, shared menu, error as a footer under loaded rows.

### C-42 · Playlist rows look selectable but have no selection, menu or play-from-here; hover play stops after one track — major · FE
- Where: `PlaylistView.vue:673-722,1058,1371,2131-2148` (`selectedTracks` only ever reset to []).
- Fix: shared selection (rangeIds), shared menu, play-from-here through createQueryFeeder like Library.

### C-43 · Explicit/clean shown nowhere except "Yes/No" in the full player; duplicate and review payloads lack it — major · both
- Where: `api/types/library.ts:68` has `explicit`, dropped by `LibraryView.vue:2363-2456`; `FullscreenPlayer.vue:361-362`; `api/types/duplicates.ts:41-59`, `api/trackIdentityReviews.ts:19-27`, FavoriteTrackItem have no field.
- Evidence: the user's rule "always prefer explicit" drives import, download, migrate and the side-by-side duplicate compare (beta report 46), but no screen can show it.
- Fix: shared `<ExplicitBadge>` ("E") in the shared row; add explicit to DuplicateTrack, IdentityReviewCandidate, FavoriteTrackItem (Rust + TS).

### C-44 · A failed play shows a toast in Library/Playlist/Favorites but is silent in Dashboard and Search — major · FE
- Where: `DashboardView.vue:1064-1080` (`void player.play(...)`, unhandled rejection); `SearchView.vue:839-851` (console.error only); vs `LibraryView.vue:3184-3197,3296-3312`.
- Fix: shared `playWithFeedback(track)` (move surfacePlayFailure into usePlayer).

### C-45 · Search modal says "Enter to play" (not implemented), shows only 50 results and counts loaded rows; palette opens the same track in Library instead of playing — major · FE
- Where: `SearchView.vue:17-26,101-103,231,828,865-870`; `CommandPalette.vue:82,97-98,567-571`.
- Fix: arrow keys + Enter, `result.total`, load more on scroll; one shared result row and one primary action (play) with "Show in Library" as secondary.
- Tracked: beta report 26 (unified search, pending). These are concrete defects to fix inside it.

### C-46 · The same album gets different actions and labels per view — minor · FE
- Where: `LibraryAlbumsView.vue:497-536` (none); `FavoritesView.vue:796-834` (Play, Queue, Download split); `AlbumDetailView.vue:72-98` ("Play Album", no Shuffle/Queue); `ArtistDetailView.vue:150-168`, `DashboardView.vue:403-418,611-626` (none); `CatalogProviderResults.vue:166-176`, `CatalogAlbumDetail.vue:18-27` (plain Download button, not the split button).
- Fix: one AlbumActions component (Play, Shuffle, Queue, Download via QualitySplitButton, Favorite); one wording ("Play", "Shuffle", "Download").
- Tracked: beta report 54 (split buttons done except catalog album and Favorites album icon).

### C-47 · Album/Artist detail downloads appear as an unnamed "album job" / "artist job" — major · both
- Where: `AlbumDetailView.vue:220-238`, `ArtistDetailView.vue:430-447` → `enqueue.rs:146-216`, `library.rs:5889-5899` (label None) → `DownloadJobPanel.vue:201-205`. Favorites sends `kind:'album', label`.
- Fix: optional `label` on the Tracks enqueue request (or route via `target:'job'` with `filter:{albumId}` like Favorites).

### C-48 · Context-menu "Download ›" offers a different quality list than the split button, with no ceiling check — minor · FE
- Where: `LibraryView.vue:843-876` vs `QualitySplitButton` (JOB_QUALITY_OPTIONS checked against Settings ceiling). QualitySplitButton copies SplitActionButton's internals.
- Fix: same options + ceiling in the submenu, per-service entries kept as a second group; build QualitySplitButton on SplitActionButton.

### C-49 · Library grouped rows behave differently from flat rows — minor · FE
- Where: `LibraryView.vue:1534-1569` vs `1162-1357` (no dblclick play, no checkbox/actions, download badge without the 'stale' state).
- Fix: shared `<TrackDownloadBadge>` and the same row cells in both branches.

### C-50 · Album and artist names not clickable where the ids exist; "Appears on" data never shown — minor · both
- Where: `AlbumDetailView.vue:16,53`; `ArtistDetailView.vue:213-221`; `PlaylistView.vue:706-711`; `library.rs:1074-1135` returns `appearances`, dropped by `api/types/library.ts:549-560`.
- Fix: return primary artist ids from fetch_album and link; link album via albumId; add appearances to the type and an "Appears on" tab.

## D. Shared components used unevenly

### C-51 · Favorites: "Load more" buttons, filter/sort only over loaded rows, own row markup, no toggle on Tracks — major · both
- Where: `FavoritesView.vue:217,224-237,573-617,662-725,836-846,912-925`.
- Fix: useVirtualWindow auto-load like LibraryAlbumsView, text/sort sent to `get_favorites_*`, shared track row; add `duration_ms`, explicit and download status to get_favorites_tracks.
- Tracked: beta reports 14/15 (pending). New here: filter/sort run client-side on the first 100 rows only.

### C-52 · Grid/list toggle missing on most tabs and not remembered — major · FE
- Where: `FavoritesView.vue:217` (one in-memory viewMode for all tabs, hidden on Tracks); `LibraryView.vue:2005` (resets to list each visit); Library Albums/Artists/Duplicates have none; two toggle styles. `usePersistedState` (`useAsyncState.ts:71-73`) exists, unused.
- Fix: `ViewModeToggle` in components/ui with `usePersistedState('view-mode:${view}:${tab}')`; grid layouts for Albums/Artists.
- Tracked: beta report 15 (pending).

### C-53 · Error states without "Copy full message" (Library, Dashboard, Downloads, error banners, database reset alert) — major · FE
- Where: `LibraryView.vue:1019-1034`; `DashboardView.vue:65-70,311,352,487`; `DownloadsView.vue:208-212`; `ShellBanner.vue` tone=error (e.g. `FavoritesView.vue:631-633`); `SettingsGeneral.vue:186` (`alert('Failed to reset database: ' + err)`).
- Fix: ErrorMessage (variant block/inline) in each; copy action on ShellBanner when tone is error; reset failure via toast.error or ErrorMessage.

### C-54 · FilterBar can't express the "Filters" popover; only Library has it; Albums/Artists rebuild the card by hand — major · FE
- Where: `components/ui/FilterBar.vue`; `LibraryView.vue:53-180`; `DownloadsView.vue:61-97` (stated standard, all selects inline); `LibraryAlbumsView.vue:369-430`, `LibraryArtistsView.vue:342-380` (no clear button, no aria-label); `FavoritesView.vue:573-583`. Select labels "All accounts" vs "Service: all".
- Fix: optional `#more` slot on FilterBar rendering "Filters (n)" + PopoverPanel; use it in Library, Downloads, Logs, Albums, Artists; one select-label pattern.
- Tracked: beta report 7 (done for Library only).

### C-55 · Tabs re-implemented in seven places; arrow-key navigation missing in four — minor · FE
- Where: `AccountsView.vue:18-33`, `IdentityReviewsView.vue:321-333`, `FavoritesView.vue:528-543`, `ArtistDetailView.vue:119-137` (no keyboard); Settings/Migration/Dashboard each copy onKeydown; SegmentedTabs used only by Search. Count formats "(n)" vs "n".
- Fix: a view-tabs variant of SegmentedTabs used everywhere.

### C-56 · Empty states: hand-made in Library and Downloads; filtered states lack "Clear filters"; Albums/Artists detect "filtered" from text only; Favorites says "match this filter" with no filter — minor · FE
- Where: `LibraryView.vue:1037-1088`; `DownloadsEmptyState.vue`; `LibraryAlbumsView.vue:444-449`; `LibraryArtistsView.vue:406-411`; `FavoritesView.vue:654-659,747-751,869-873`; `LogsView.vue:201-206`.
- Fix: EmptyState everywhere; `hasActiveFilters` from every filter; `action-label="Clear filters"`; title by kind.
- Tracked: #895 covers Library's "library is empty" on a filter with no results; the rest is new.

### C-57 · Loading states: spinners or nothing instead of SkeletonRows — minor · FE
- Where: `AlbumDetailView.vue:24-29`, `ArtistDetailView.vue:24-29`, `SearchView.vue:70-73`, `DashboardView.vue:52-61`; Library Tracks shows an empty table header on first load (`LibraryView.vue:1019-1090`).
- Fix: SkeletonRows (a card variant for Dashboard).

### C-58 · SelectionBar unused; four selection bars with different wording — minor · FE
- Where: `LibraryView.vue:541-615` ("Clear Selection"), `MetadataView.vue:95,246` (two counters, one a count pill), `LyricsView.vue:94`, `FullscreenPlayer.vue:502-507` ("Clear selection").
- Fix: SelectionBar with each view's actions in #actions; keep every bulk action.
- Tracked: beta report 22 (verify each Library selection action, pending).

### C-59 · Destructive confirmations hand-built on BaseModal close on backdrop click — minor · FE
- Where: `AccountsView.vue:1284-1320` (delete account), `LyricsView.vue:1217-1246` (delete lyrics), `LibraryDuplicatesView.vue:655-770` (merge/undo), `LibraryView.vue:617-640` (bulk). No window.confirm remains.
- Fix: ConfirmDialog tone="danger" with the rich body in its slot.

### C-60 · PopoverPanel unused; Migration "Recent migrations" dropdown has no Escape or outside-click close — minor · FE
- Where: `MigrationView.vue:13-33`; `LyricsView.vue:98-125`; `LibraryView.vue:95-180,2018-2026`; `DownloadsView.vue:37-53`.
- Fix: move these onto PopoverPanel (or a MenuButton built on it).

### C-61 · ProgressBar used once; ~20 hand-made bars, most without role="progressbar", one divides by zero — minor · FE
- Where: only LibraryAlbumsView uses it. Hand-made: `DashboardView.vue:152,199,268`, `MetadataView.vue:278` (no zero guard), `1212`, `LyricsView.vue:678,1177`, `MigrationView.vue:115`, `DownloadsView.vue:288`, `DownloadJobPanel.vue:55`, `StatusBar.vue:91`, `SettingsMetadata.vue:370,567`.
- Fix: ProgressBar (clamps, accessible).

### C-62 · Logs header subtitle clips a 32 px button; eight header actions — minor · FE
- Where: `LogsView.vue:10-43` (subtitle max-height 16px; three badges run together with no separator).
- Fix: log-file button to #actions or FilterBar #trailing; rare worker controls under a "More" popover; PageHeader inserts "·" between badges.

### C-63 · Covers bypass TrackCover (no fallback, broken images) in Dashboard, Metadata and Lyrics; catalog fallbacks all the same colour — minor · FE
- Where: `DashboardView.vue:258,302,341-344,412-414,437,461,586-589,620-622`; `MetadataView.vue:192-196`; `LyricsView.vue:212-217`; catalog `CatalogProviderResults.vue:91,162`, `CatalogArtistDetail.vue:15,52`, `CatalogAlbumDetail.vue:30` (no item-id).
- Fix: TrackCover everywhere, with a stable item-id for catalog items.

### C-64 · No shared track row: row heights 40/44/48/50 px vs the agreed 38 px compact token — minor · FE
- Where: rows in `LibraryView.vue:1162`, `FavoritesView.vue:665`, `PlaylistView.vue:673`, `AlbumDetailView.vue:134`, `ArtistDetailView.vue:203`, `SearchView.vue:107`, `MetadataView.vue:170`, `LyricsView.vue:191`, `FullscreenPlayer.vue:523`, `DashboardView.vue:249-306`; `design/system.ts:16-26` vs `styles/tokens.css:152`.
- Fix: `components/track/TrackRow.vue` built on TrackCover, ServiceBadges, ExplicitBadge, TrackDownloadBadge, TrackFavoriteButton; one row-height value equal to the token. This is the shared base for C-08, C-39–C-43, C-49, C-51.
- Tracked: beta report 23 (compact Tracks list looks wrong).

## E. Polish

- **C-65** Header counts mix casing ("Tracks" vs "tracks"); Duplicates repeats its count in a ~120-char subtitle; eyebrows typed by hand ("Library", "Overview", "System", "Workspace") instead of from navigation.ts (sidebar group is "Collection"). `LibraryView.vue:11,16`, `LibraryAlbumsView.vue:361,363`, `LibraryArtistsView.vue:334,336`, `LibraryDuplicatesView.vue:337-345`, `DashboardView.vue:4`, `LogsView.vue:7`, `SettingsView.vue:6`, `navigation.ts:37-45`. Fix: lower-case nouns, `pageEyebrow(route)`. FE.
- **C-66** Album/Artist detail repeat the title in a top card and the hero; "Back to Library" calls router.back() from anywhere; "Try Again" vs "Try again"; artist tab and the Artists "date added" not formatted / not in URL; breadcrumb always says Library for /album and /artist. `AlbumDetailView.vue:3-19,49-53`, `ArtistDetailView.vue:3-19,51-52,289`, `LibraryArtistsView.vue:465`, `navigation.ts:37,93-99`. FE.
- **C-67** Queue rows show only title and artist ("Track #id" / "—" fallback); PlayerTrack has no duration, album id or artist id. `FullscreenPlayer.vue:550-560`, `usePlayer.ts:88-94`. Fix: add them in one shared toPlayerTrack mapper. FE.
- **C-68** Lyrics toolbar buttons use ad hoc colour pairs (`bg-info text-on-accent hover:bg-accent-hover`) and a stats strip styled as a second filter card. `LyricsView.vue:37-60,98,117`. FE.
- **C-69** Raw material-symbols spans outnumber AppIcon (Library 86 vs 9, Metadata 64 vs 5, Accounts 57 vs 1, Settings ~60 vs 0). FE.
- **C-70** `.custom-scrollbar` thumb copied ~10 times with hardcoded grey rgba. FE.

---

## Counts

| Severity | Items |
|---|---|
| Blocker | 1 |
| Major | 34 |
| Minor | 26 |
| Polish | 9 |
| Total | 70 |

Blocker C-01 · major C-02–C-11, 13, 14, 16, 17, 18, 20, 22, 24, 28, 29, 35, 38–45, 47, 51–54 · minor C-12, 15, 19, 21, 23, 25, 26, 27, 30, 31, 36, 37, 46, 48, 49, 50, 55–64 · polish C-32, 33, 34, 65–70.
By layer: Rust only C-06, 16, 17, 19; both C-01, 05, 12, 13, 14, 18, 20, 21, 22, 23, 34, 35, 37, 41, 43, 47, 50, 51; the rest frontend.

## Decisions for the user
1. **Duplicates count (C-14):** should "duplicates" mean groups (what Reviews shows) or extra tracks (what the Dashboard shows)? Suggest groups, everywhere.
2. **Album track count (C-16):** show tracks in your library, tracks on the release, or both ("8 of 12")? Suggest both on cards where they differ.
3. **"Hi-Res" pill (C-09):** rename it to "Lossless" (keeps today's results) or make it Hi-Res only and add a Lossless pill? Suggest adding a separate Lossless pill so both exist.
4. **Library page title (C-65):** the sidebar says "Library", the page says "Tracks/Albums/Artists". Keep the tab name as the title, or title "Library" with the tab below?
