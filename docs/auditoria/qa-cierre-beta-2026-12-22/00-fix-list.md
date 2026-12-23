# 00 · Syncify quality audit: ranked fix list

Merged from the six audit reports in this folder:
`01-library.md` (L-), `02-playlists-downloads-migrate.md` (P-, D-, M-), `03-player.md` (PL-), `04-settings-accounts-reviews.md` (S-), `05-cross-cutting.md` (X-), `06-cross-view.md` (C-).
Branch audited: `claude/beta-close-fixes` (draft PR #938), commits `9c37818` (reports 01–05) and `bf5e436` (06). Report only: no code was changed.

**How to read it.** Each line is one fix. The ids in front are every report finding it covers (first id = where the detail is; read that report for evidence and line numbers). Tags: **[B]** blocker, **[M]** major, **[m]** minor, **[p]** polish. Layer: **FE** frontend, **RS** Rust (CI-only verification: Rust doesn't compile in the audit sandbox), **both**.
Fixes are grouped into work packages by the files they touch, so each package can go in one commit. Packages are ordered by how much they protect user data and trust first.

**Dropped or folded:** duplicates across reports were merged into one line (89 merges). Items already listed as pending in #938's table or the beta-close notes, or in an open issue, are kept only where a report adds something new, and say "extends …". Dropped as already covered: PL-51 (Enable AcoustID has no reader: beta report 51, hidden settings without reader, Rust PR pending). No contradictions between reports changed a fix; two reports disagreed only on severity (L-20 major vs X-01 blocker → blocker, because Ctrl+F toggles a favorite and Space breaks the sync editor; P-04 major vs C-05 → major).

## Totals after deduplication

| Severity | Fixes | Frontend | Rust | Both |
|---|---|---|---|---|
| Blocker | 10 | 4 | 1 | 5 |
| Major | 171 | 97 | 22 | 52 |
| Minor | 181 | each line says | | |
| Polish | 38 | each line says | | |
| **Total** | **400** | | | |

(419 report findings + 70 cross-view findings = 489 raw; 400 after merging 89 duplicates. A `b` suffix on an id, such as `C-11b`, means a second part of that finding listed separately.)

## Top 10

1. **Dashboard "Auto-resolve duplicates" deletes tracks for good** (L-01, S-62). Bypasses the undoable merge engine, drops memberships, plays and download rows, folds singles into albums against your matching rules.
2. **Saving in Metadata corrupts tracks** (PL-01, PL-02, PL-03). The artist becomes "Unknown Artist" app-wide and can't be saved again; the album is relinked by title only; "Edit in Modal" opens empty and erases album and key.
3. **Library sync favorites every album with the same title** (L-63). Saving one "Greatest Hits" favorites all of them, and Download favorites downloads them.
4. **Album and artist hearts start empty and un-favorite on click** (C-01, L-38).
5. **Library keyboard shortcuts work on every screen** (X-01, L-20). Ctrl+F toggles a favorite, D opens a bulk download, Space breaks the lyrics sync editor.
6. **Lyrics "Delete" removes lyrics and .lrc files with no confirmation**, including tracks hidden by the filter (X-02).
7. **Settings › Advanced writes factory values over your stored settings** (S-01).
8. **Smart playlists live under account 1**: removing that account deletes them all; with no account 1 they can't be created (P-01).
9. **Migration presets: the "done" fix only works in the UI** (M-01). Rust drops `content` and `destinations`, so applying a preset falls back to Favorites. Beta report 39 is marked done.
10. **Error toasts can vanish** (X-25, X-26, X-27, C-03). A batch can replace an error with a success, normal toasts evict persistent errors, and a batched error closes on mouse-out.

## Decisions for the user (a choice between two behaviours)

1. **Favorite toggles (L-65):** today a heart only changes Syncify; the next sync turns it back on. Push the change to the service, or keep favorites local and label them "Local favorite" (and remember local "off" across syncs)? Suggest pushing to the service where the API allows, local label otherwise.
2. **"Duplicates" count (C-14, L-02):** groups (what Reviews shows) or extra tracks (what the Dashboard shows)? Suggest groups everywhere.
3. **Album track count (C-16, L-41, L-74):** tracks in your library, tracks on the release, or both ("8 of 12")? Suggest both where they differ.
4. **Library "Hi-Res" pill (C-09, L-25):** it also returns CD-quality tracks. Rename it "Lossless" (same results) or make it Hi-Res only and add a separate Lossless pill? Suggest two pills.
5. **M3U export folders (P-15):** the save dialog lets you pick any folder but the writer only allows a few (Music, Downloads, Documents…), failing elsewhere. Treat the folder you pick in the dialog as allowed, or keep the allow-list and open the dialog inside it? Suggest allowing the picked folder (keeping the extension and system-folder checks).
6. **Library page title (C-65, X-72):** the sidebar says "Library" but the page title is "Tracks/Albums/Artists". Keep the tab name as title, or title "Library" with the tab below?

---

## 1 · Blockers

- **[B]** `L-01` `S-62` — Dashboard Auto-resolve: route through the undoable `track_duplicates` engine (moves memberships/appearances, writes `track_merges`), apply the user's matching rules (never fold single into album or live into studio), rank file and quality first, keep download rows, show a dry-run count in the confirm (L-17). `DashboardView.vue:20-30,1225-1246`; `library.rs:3925-4364`. **both**
- **[B]** `PL-01` — Metadata save: send `artistName` only when changed; Rust writes role `'primary'` and replaces only the primary row, keeping featured artists; migrate existing `'main'` rows. `MetadataView.vue:2864`; `metadata.rs:239-246`. **both**
- **[B]** `PL-02` — Metadata save: send album only when changed and non-empty; resolve by title + album artist; never invent `release_date 2024-01-01`. `metadata.rs:257-283`. **both**
- **[B]** `PL-03` `X-19` — "Edit in Modal" passes the Metadata row shape to a modal that reads Library fields: map fields, send only changed ones, put Save inside the form. `MetadataView.vue:1238-1242,1715-1735`; `MetadataEditModal.vue`. **FE**
- **[B]** `C-01` `L-38` — Album/Artist heart: return `is_favorite` from get_album/get_artist, use an idempotent set-favorite, toast on failure. `AlbumDetailView.vue:202`; `ArtistDetailView.vue:290`; `library.rs`, `favorites.rs`. **both**
- **[B]** `L-63` — Spotify/Qobuz library sync: mark only the upserted album by provider id, not `WHERE title = ? COLLATE NOCASE`. `service.rs:5327,7765`. **RS**
- **[B]** `P-01` — Smart playlists: `account_id NULL` + `local_uuid` like local playlists; migration moving existing `is_smart=1` rows; UI stops sending 1. `api/playlists.ts:705`; `playlists.rs:3486`. **both**
- **[B]** `S-01` — Advanced settings: make `useAdvancedSettings` a module singleton (or always load on mount with a loading state) so a change never sends factory values. Same pattern in `useLyricsSettings`/`useGeneralSettings`. **FE**
- **[B]** `X-01` `L-20` — Library keydown listener: attach/detach in onActivated/onDeactivated (or exit when the view isn't active), skip Ctrl/Meta/Alt, `defaultPrevented`, inputs and the sync editor. `LibraryView.vue:4334-4387,4704,4853`. **FE**
- **[B]** `X-02` — Lyrics Delete: ConfirmDialog with the count; act only on visible rows or clear the selection on filter change; report partial failures. `LyricsView.vue:2617-2630`; `lyrics.rs:1650-1690`. **FE**

## 2 · Majors, by work package

### WP-1 · Toasts and error states (`useToast.ts`, `ToastNotifications.vue`, `ErrorMessage`, `ShellBanner`)
- **[M]** `X-25` `C-03` `X-27` — Batch merge: never downgrade an error to success; copy `duration`/`autoDismiss` on merge so an error stays persistent. `useToast.ts:195-212,374-385`. FE
- **[M]** `X-26` — Persistent errors are evicted by normal toasts: exempt errors from the cap. FE
- **[M]** `X-24` — The agreed `/downloads` exception (auth errors still show) never fires. Extends beta report 12 (marked done). FE
- **[M]** `PL-26` `X-29` — Toasts and modals sit behind the full-screen player: z-index tokens. FE
- **[M]** `X-28` — Sync failures started from the tray are never shown. FE
- **[M]** `C-53` `L-07` `X-30` `L-36` — Error states without "Copy full message" in Library, Dashboard, Downloads, ShellBanner errors and the database-reset alert: use ErrorMessage; copy action on ShellBanner tone=error. FE
- **[M]** `L-08` — Dashboard: one failing source blanks the whole page; review sources that fail show "0" with the all-clear icon; `get_storage_stats` creates folders on read. Per-module errors and "—". both
- **[M]** `D-14` — Downloads Retry/Remove/Clear/Retry-all have no catch or toast; Settings Quality keeps an unsaved value on failure. FE
- **[M]** `S-31` `S-15` — Settings › Services: every account action fails silently (console only); after a cancelled login it opens the legacy "Connect New Service" modal. FE
- **[M]** `S-35` — Accounts sync error toasts: "400" in any message shows the Apple Music hint; the real error is thrown away; `success:false` with no errors shows "Synced 0 items". both
- **[M]** `P-13` — Playlists sidebar load failure shows "My Playlists (0)"; no first-load state. FE
- **[M]** `S-65` — Duplicates: one failed call shows the error plus "No duplicates" and "No merges yet"; no Retry (`Promise.allSettled`). FE
- **[M]** `M-07` — Migrate never shows a job's `error_message`. FE

### WP-2 · Spanish text in the English UI
- **[M]** `C-35` `PL-30` `PL-47` `P-15` `P-31` `D-28` `S-46` — Translate EdicionesDePista (whole panel), the full-player quality tooltip, Metadata tag errors (`tags.rs`, `metadata.rs:101`), M3U export and playlist-push errors, "No se pudo comprobar el fichero…", Accounts error text. Give the stream error a stable code (`NoPlayableSource`) and stop matching the Spanish sentence (`LibraryView.vue:3305`). Keep Spanish only in logs. both

### WP-3 · One time, date, duration and size helper set (`utils/time.ts`, `utils/format.ts`)
- **[M]** `C-29` `S-27` `M-17` `L-78` `D-03` `D-21` `P-32` — Parse every SQLite UTC timestamp with `parseSqliteUtc` (Accounts "Last synced" reads 6 h off in Mexico, Migrate history, Favorites date, retry times, job ETA, push panel, raw `last_synced_at`). FE

### WP-4 · One quality vocabulary (`utils/downloadQuality.ts`, Settings Quality, onboarding, split button)
- **[M]** `C-11` `D-19` — One tier table (value, short/long label, spec) and one normalizer; Settings, onboarding, Downloads, job panel, Library filter labels and the split button read it; the lossy tier is "320 kbps (lossy)" (not always AAC). FE
- **[M]** `C-10` — Onboarding "High Quality" means lossless while Settings "High" is 320 kbps. FE
- **[M]** `C-09` `L-25` — Library "Hi-Res" pill also returns CD quality. FE (decision 4)
- **[M]** `PL-27` — The full player shows the best streaming source's quality for a downloaded file. FE
- **[M]** `P-09` — Playlists replaces "Default · Follow Settings" with `hires`. FE
- **[M]** `L-22` — Library sort by Quality is alphabetical (MP3 above FLAC): numeric rank. RS

### WP-5 · Service names, colours, account labels, connection state
- **[M]** `C-24` `M-25` `S-51` — One `serviceDisplayName()` and `<ServiceBadges>`: "Apple_music", "Connected to spotify", raw "qobuz", "account 7". FE
- **[M]** `C-02` `L-23` — Library context-menu service items never show (capitalised vs lowercase names); fix tests to use lowercase fixtures. FE
- **[M]** `C-28` `L-11` `S-40` — One connection-state helper and vocabulary; the status bar counts expired accounts as online. FE

### WP-6 · Counts: one definition per concept (Rust SQL + Dashboard contract)
- **[M]** `C-13` `L-05` — Dashboard tracks, albums, artists and "downloaded" use raw tables; use the live definitions Library uses (Dashboard already loads `libraryCounts`). Extends #896 (adds tracks, downloaded, snapshot). both
- **[M]** `C-14` `L-02` — "Duplicates" means three things (Dashboard title+artist, Reviews clusters, Library chip clusters + identity groups). both (decision 2)
- **[M]** `C-15` `L-03` `S-54` — Pending reviews: three numbers; Dashboard leaves out playlist conflicts and opens Duplicates/Metadata instead of the Reviews inbox. One `usePendingReviews()`. FE
- **[M]** `C-16` `L-41` — One album's track count is computed five ways; Download All queues tracks Library hides. RS (decision 3)
- **[M]** `C-17` `L-42` — Artist album/track counts differ between list, detail and Dedup. RS
- **[M]** `C-18` — Artist discography shows stub albums as "Unknown • 0 tracks": label them "Tracklist not expanded" (don't hide them, the empty-album cause is under investigation). both
- **[M]** `L-48` — Album/artist row counts shrink to the matching tracks when a text filter is on. RS
- **[M]** `C-20` — The Favorites playlist and the Favorites view list different track sets (two queries). both
- **[M]** `C-22` — Accounts cards: newest active account only, Imported from one table, deleted playlists counted. both
- **[M]** `L-04` — Storage by format buckets only lowercase flac/mp3 and shows 100%. RS

### WP-7 · Library › Tracks (`LibraryView.vue`)
- **[M]** `L-21` — Favoriting a row or any finished download resets the list to 100 rows at the top. FE
- **[M]** `L-26` — Grid and Group-by show loaded rows as totals; collapsed groups never load past 100. FE
- **[M]** `L-27` — No loading state; header "0 Tracks" while loading. FE
- **[M]** `L-28` — Command-palette "jump to track" ignored after the first visit (KeepAlive). FE
- **[M]** `C-07` `L-24` `X-16` — "New Playlist..." creates "New Playlist" on account 1 without the track. FE
- **[M]** `C-08` — Now-playing marker never shows in any track list. FE
- **[M]** `X-15` — Menus act on one track when several are selected (extends beta reports 49, 57, 58). FE
- **[M]** `X-17` `P-30` — Library's playlist list goes stale and offers smart playlists. FE
- **[M]** `X-18` — Download and Add-to-Playlist submenus open only on hover. FE
- **[M]** `X-34` — Library context menu unusable by keyboard (extends 49). FE

### WP-8 · Album and artist pages (`AlbumDetailView.vue`, `ArtistDetailView.vue`, `library.rs` fetch_album/fetch_artist)
- **[M]** `C-04` `L-39` `X-35` — Album page keeps the old album when the id changes. FE
- **[M]** `C-40` `L-43` `L-47` `L-57` — Album rows: track/disc numbers, play-from-here, per-track artist in the queue, menu, heart. FE
- **[M]** `C-41` — Artist rows can't be played; covers matched by title. both
- **[M]** `L-44` — Album/artist play stops at the first bad track (no `skipFailures`). FE
- **[M]** `C-50` `L-45` `L-46` — Show the "Appears on" data the backend already sends, add Credits, link album/artist names. both
- **[M]** `C-47` — Album/artist downloads appear as unnamed "album job". both
- **[M]** `X-38` — "Back" does nothing after a direct link or reload. FE

### WP-9 · Shared track row, favorite button, explicit badge, central context menu (beta reports 49 and 23)
- **[M]** `C-38` `X-23` `X-21` — Central registry `menus/{track,album,artist,playlist}Actions.ts` + one ContextMenu; keep every existing item; add it where right-click does nothing today (Favorites, album/artist rows, Library Albums/Artists, Search, playlist tracks, mini player, Downloads). Extends 49. FE
- **[M]** `C-39` `L-64` — Only Library can favorite a track; Favorites can't remove one; no heart in the players. FE
- **[M]** `C-43` `L-49` `L-85` — Explicit shown nowhere; duplicate, review and favorites payloads lack it (needed for the explicit rule and the side-by-side compare). both
- **[M]** `C-42` `P-07` — Playlist rows: selection, menu, play-from-here; hover play stops after one track. FE
- **[M]** `C-44` — A failed play is silent in Dashboard and Search: shared `playWithFeedback`. FE

### WP-10 · Favorites (`FavoritesView.vue`, `favorites.rs`, `DownloadFavoritesModal.vue`, `download/jobs.rs`)
- **[M]** `L-65` — Toggles are local only and come back after sync. both (decision 1)
- **[M]** `L-66` `L-69` `C-21` — Removed favorites never leave; merged and quarantined rows listed. RS
- **[M]** `L-67` — The badge doesn't say where the favorite came from (read `favorites` origins, ServiceLogo). both
- **[M]** `L-68` — Stub service favorites shown under "Local". RS
- **[M]** `L-70` — "Sync favorites" always ends in "Failed: local". FE
- **[M]** `L-71` `D-15` — "Sync cloud favorites first" does nothing with Type = All; fixed source/destination lists include services that can't download. both
- **[M]** `L-72` — Download favorites downloads a different set than Favorites shows; tracks still join on the id collision fixed for albums in #887. RS
- **[M]** `L-73` `D-33` — Download favorites opens on a 5-track sample. FE
- **[M]** `C-51` `X-13` `L-76` — Load more buttons, search/sort over the first 100 only. Extends beta reports 14/15. both

### WP-11 · Playlists (`PlaylistView.vue`, `playlists.rs`)
- **[M]** `P-02` `P-03` `X-64` — Guards check `playlist.smart` (real field `is_smart`); smart playlists get hand edits that the next rules save overwrites; inline rename turns them into normal ones. both
- **[M]** `C-05` `P-04` — Invented "0m · 0 MB", "Recently" on every row, linked services and last synced never filled. both
- **[M]** `C-06` — "In N playlists" badge counts local playlists the popover drops. Extends beta report 47 (limitation noted). RS
- **[M]** `P-05` — Import URL imports all playlists (or the full library on Tidal/Deezer), with a wrong count and account. both
- **[M]** `P-06` — Shuffle plays one random track instead of queueing the shuffled list. FE
- **[M]** `P-08` — "Add Tracks" asks for internal ids; the drop target advertised in the empty state doesn't exist. FE
- **[M]** `P-14` — "Make playlist public" is never saved; double-click creates two playlists. both
- **[M]** `P-15` — M3U export fails outside a fixed folder list with a Spanish error. RS (decision 5)
- **[M]** `P-16` — Conflict dialog shows only "N vs M tracks"; no Dismiss. FE

### WP-12 · Downloads (`DownloadsView.vue`, `queue.rs`, job panel)
- **[M]** `D-01` — `requires_auth`/`not_found` rows stay under Active as Downloading. both
- **[M]** `D-02` — History loads the 250 oldest rows, then pulls up to 50,000 at once. RS
- **[M]** `D-03` — Rows with an automatic retry scheduled count as Failed and Clear failed cancels the retry. FE
- **[M]** `D-04` — Rows blocked by expired sign-in or open breaker say "Waiting for a slot". both
- **[M]** `D-05` `D-06` — Throughput overwritten per event; ETA from guesses ("0 KB/s · ETA 5h 33m"). FE
- **[M]** `D-07` — Queue report numbers are placeholders. both
- **[M]** `D-08` — Active downloads can't be cancelled per track. FE
- **[M]** `D-09` — "Cancel queued downloads" DELETEs rows. RS
- **[M]** `D-10` — "Cancel pending" has no confirm; cancelled rows can't be retried. both
- **[M]** `D-11` `D-12` `X-41` — Settings shortcuts open in-page drawers (wrong options, unvalidated paths) instead of Settings, against the agreed design. FE
- **[M]** `D-13` — Reorder snaps back across priorities. RS
- **[M]** `L-09` `D-16` `X-36` — `?filter=failed` read only on first mount. FE
- **[M]** `D-17` `C-23` — Header and tab counts don't match (cancelled/skipped counted but never listed). both
- **[M]** `D-18` — Layout at 1280 px leaves ~100 px for track and album (check on the laptop). FE

### WP-13 · Migrate (`MigrationView.vue`, migration commands)
- **[M]** `M-01` — Presets drop `content`/`destinations` in Rust (beta report 39 marked done). RS
- **[M]** `M-02` — Presets don't keep accounts, skip toggle or threshold. both
- **[M]** `M-03` `M-09` — Service→Service and history Re-run write with no preview or confirm. both
- **[M]** `M-10` `M-11` — Delete and Undo allowed on running jobs; Delete erases the journal Undo needs. both
- **[M]** `M-04` — Preview/review state shared between modes. FE
- **[M]** `M-05` — "No changes made yet" stays on screen while writing. FE
- **[M]** `M-06` `M-16` — History statuses wrong (cancelled/running as Failed; all-failed as Completed); pre-existing items count as transferred. both
- **[M]** `M-08` — A failed resume leaves "Transferring…" forever; Cancel reports success with no row changed. RS
- **[M]** `M-12` — Several destinations offered, only one can run. FE
- **[M]** `M-13` `M-14` — Multi-source: Playlists without Favorites rejected; no progress, counts or cancel. FE
- **[M]** `M-15` — 30k-track preview runs three full passes and can't be cancelled. RS

### WP-14 · Metadata (`MetadataView.vue`, `MetadataEditModal.vue`, `metadata.rs`, `tags.rs`)
- **[M]** `PL-04` — Row ⋮ edits another track; a stale menu hijacks "Fetch from MusicBrainz". FE
- **[M]** `PL-05` — "Fix Selected" always fails and reports success. both
- **[M]** `PL-06` — MusicBrainz match modal never applies; scores are fixed. both
- **[M]** `PL-07` — Default list lacks MBID; batch AcoustID can overwrite MBID and title. both
- **[M]** `PL-08` `PL-09` `PL-10` — Editor fields never loaded/saved, carried to the next track, row replaced by partial data after save. both
- **[M]** `PL-11` — Background refreshes wipe unsaved edits. FE
- **[M]** `PL-12` — Audio Info repeats a value; three fields never filled. both
- **[M]** `PL-13` `X-12` `PL-14` — Filters, sort, counts and Quality Report over loaded pages only; "Missing metadata" cut at 100. both
- **[M]** `PL-15` — "Fix Common Issues" mangles names and can apply to the whole list. FE
- **[M]** `X-09` `PL-58` `X-10` — Metadata and Lyrics filter twice and drop valid server results. FE
- **[M]** `X-11` — "No tracks in library" when a search finds nothing (extends #895). FE

### WP-15 · Lyrics (`LyricsView.vue`, lyrics commands)
- **[M]** `PL-36` — Synced view follows the playing track, not the selected one; tapping a line seeks the playing track. FE
- **[M]** `PL-37` — Format picked from a stale `lyrics_type`; view goes blank. FE
- **[M]** `PL-38` — Selection race shows another track's lyrics and can save them on the new one. FE
- **[M]** `PL-39` `PL-40` — Save keeps the old format/sync level; the sync editor drops unmarked lines. both
- **[M]** `PL-41` — A manual edit can lose to the provider version. RS
- **[M]** `PL-42` — Resume or queue tap refetches lyrics and scrolls to top. FE
- **[M]** `PL-43` — "Refresh lyrics" and "Search for lyrics now" don't force a search. both
- **[M]** `PL-44` `X-66` — Batch "Fetch Lyrics" modes rewrite the global minimum level. FE
- **[M]** `PL-45` — A selected track beyond the first 500 vanishes after save/search/import. FE
- **[M]** `PL-59` — Line/word end times dropped: no instrumental pause and the last word fills the whole gap. Overlaps the agreed "…" pause rule (beta report 45d). both

### WP-16 · Player and queue (`usePlayer.ts`, `FullscreenPlayer.vue`, `playback_*.rs`)
- **[M]** `PL-20` — Repeat one doesn't repeat while the queue has tracks. RS
- **[M]** `PL-21` — Shuffle only shuffles the first window of play-from-here. FE
- **[M]** `PL-22` — Catalog tracks show "Provider item 123456…" after auto-advance or restart. FE
- **[M]** `PL-23` `PL-24` — Previous updates the UI before loading; repeated Next skips one. both
- **[M]** `PL-25` — Window fullscreen stays on after closing the player. FE
- **[M]** `X-52` — With the sidebar collapsed there's no play/pause anywhere. FE

### WP-17 · Search (beta report 26, unified search)
- **[M]** `X-03` `C-45` `X-05` — Ctrl+F: 50 results alphabetical with a misleading count; "Enter to play" not implemented. FE
- **[M]** `X-04` — Ctrl+F can show results for an earlier query. FE
- **[M]** `X-06` — Ctrl+F ignores Library's rules (quarantine, merged). both
- **[M]** `X-07` `X-08` — Ctrl+K breaks accents; "@ Artists"/"# Tags" don't filter; picking a track doesn't focus it in Library and clears filters. FE
- **[M]** `X-14` — Migrate manual match shows stale or "No results" on failure. FE

### WP-18 · Settings (`views/settings/*`, settings composables, `tray.rs`)
- **[M]** `S-02` — Toggling a notification can remove the OS autostart entry (stale tray payload). both
- **[M]** `S-03` — Notification switches: "Updates" has no reader; master switch doesn't silence in-app errors. both
- **[M]** `S-04` `S-32` — "Enable for downloads" deactivates the account app-wide. both
- **[M]** `S-05` — Automatic sync can't be turned on; interval/startup/metered options have no controls. FE
- **[M]** `S-06` — "Current Selection" enrichment processes the entire library; errors never shown. both
- **[M]** `S-07` — Multi-value separator: no tag writer reads it. RS
- **[M]** `S-08` — Three lyrics language/sync options collapse into others. both
- **[M]** `S-09` — After Backup import, tabs show pre-restore values and the next change overwrites the restore. FE
- **[M]** `S-30` — Settings "Remove account" uses a weaker delete path than Accounts (work keeps running). both

### WP-19 · Accounts (`AccountsView.vue`, `useAccountsStatus.ts`)
- **[M]** `S-28` — "Sync all" ignores the pause toggle and syncs one account per service. both
- **[M]** `S-29` — "Reconnect" ignores the account and starts a generic login (adds a new account). both
- **[M]** `S-33` — Local Library folder list lives only in memory. both
- **[M]** `S-34` — Sync profile "Collections" saved but never read; "not available before beta" shown. both
- **[M]** `S-36` — Import Preferences: a failed load shows defaults and Save overwrites real prefs. FE
- **[M]** `S-37` — Tidal "Add another account"/"Reconnect" can't be finished or cancelled under the modal. FE
- **[M]** `S-38` — Remove/Re-sync while the account is syncing (likely). both

### WP-20 · Reviews and Duplicates (`IdentityReviewsView.vue`, `LibraryDuplicatesView.vue`, duplicate engines)
- **[M]** `S-52` — Only identity reviews resolve in the inbox; "Resolve in …" never lands on the item. FE
- **[M]** `S-53` — Inbox leaves out merge proposals and the migration review queue. both
- **[M]** `X-40` — The single Reviews inbox is skipped and its tab isn't in the URL (against the agreed design). FE
- **[M]** `S-56` — Merging into a candidate already folded hides the track (likely). RS
- **[M]** `S-63` — "Merge all" fails every time when identity and same_song proposals overlap. RS
- **[M]** `S-64` — Manual merge moves much less than a proposal merge (plays, lyrics, queued downloads stay behind). RS
- **[M]** `S-69` — Library keeps showing merged or deleted rows (likely). FE

### WP-21 · Onboarding and themes
- **[M]** `S-73` — Skip/Esc throws away every choice and never asks. FE
- **[M]** `S-74` — URL import in step 4 runs before the step-1 folder is saved (likely). FE
- **[M]** `S-79` — Default theme: `--text-2` and accent on `--surface-highest` fail AA. FE

### WP-22 · Shared components (`components/ui/*`)
- **[M]** `C-54` — FilterBar can't express the "Filters" popover (only Library has it); Albums/Artists rebuild the card by hand. Extends beta report 7. FE
- **[M]** `C-52` — Grid/list toggle missing on most tabs and not remembered. Extends beta report 15. FE
- **[M]** `X-43` — Page header doesn't wrap and the title disappears. FE

### WP-23 · Responsive (extends beta report 4)
- **[M]** `X-42` — Breakpoints use the window width, not the content width (fixes tablet and 1024 px with sidebar). FE
- **[M]** `X-44` `X-45` `X-46` `X-47` `X-48` — Playlists, Settings, Lyrics/Metadata, Downloads and detail pages unusable at 380 px. FE
- **[M]** `X-49` `X-50` — Tracks rows overflow at 380 px and clip in Compact; Albums/Artists rows too wide. Extends 9/10/23. FE
- **[M]** `X-51` `X-53` — Mobile bottom bar too tall with tiny buttons and covered by toasts; full player header takes 3–4 rows. FE

### WP-24 · Dashboard (`DashboardView.vue`, `dashboard.rs`)
- **[M]** `L-06` — Every download event triggers a full refresh (re-picks random albums, repeats the disk walk and slow counters). FE

### WP-25 · Shortcuts and focus
- **[M]** `X-32` — Space and arrows captured app-wide, also on buttons and switches. FE
- **[M]** `X-33` — Shortcut sheet incomplete and wrong. FE
- **[M]** `X-22` `PL-31` — Escape closes the player instead of the top layer. FE
- **[M]** `X-31` — Background tasks indicator stays red; "Retry Sync" doesn't retry. FE
- **[M]** `X-37` — Albums/Artists lose scroll (or look empty) when coming back from a detail page. FE
- **[M]** `X-39` — Playlists doesn't remember the open playlist or allow linking it. FE

## 3 · Minor and polish, by work package

Short form: ids — what — layer. Details in the first report named.

**WP-1 Toasts/errors:** `S-14` failed save/load leaves wrong values (FE) · `S-55` failing review queue shows "nothing pending" (FE) · `M-29` DB check errors to console, banner not dismissable, "Template" vs "Preset" (FE) · `D-35` stale rows under an error (FE) · `X-70` toasts unreachable under modals, no dedupe, group counter off by one (FE) · `X-71` noisy toasts on /downloads; backend success shown as info (FE) · `D-22` duplicate "job created" toast, concurrency toast spam (FE) · `S-41` sync completion events (FE) · `PL-16` AcoustID errors hidden (both) · `PL-48` save failures lose the backend message (FE) · [p] `X-80` toast countdown not animated, duplicated progress calc (FE)

**WP-2 Spanish:** covered above.

**WP-3 Time/format:** `C-30` three relative-time styles; locale mix (FE) · `C-31` ~15 duration formatters (FE) · `L-14` "Updated just now" never ages (FE) · `L-52` artist date added raw (FE) · `D-34` no created/completed times (FE) · [p] `C-32` seven byte formatters (FE) · [p] `C-33` `L-59` plurals and separators (FE) · [p] `C-34` "Unknown Artist/Album" casing, leaks into player (both)

**WP-4 Quality:** `C-12` delivered quality printed four ways, "44kHz" (both) · `D-20` Default rows show Hi-Res under a Lossless ceiling (FE) · `D-30` unknown quality → hires (FE) · `C-48` context Download submenu different list, no ceiling (FE) · `L-36` "From Qobuz (24/96)" sends a value the backend nulls (FE) · `S-12` per-service quality presets (FE) · [p] `C-11b` Hi-Res "192kHz" vs "96kHz+"; two normalizers (FE)

**WP-5 Services/accounts:** `C-25` three colour sources; Apple Music rows grey (FE, extends beta 50) · `C-26` seven account-label formatters (FE) · `C-27` email reveal never shows with a name (FE) · `L-10` "Disabled" vs enabled; archived counted (FE) · `L-12` provider group counts (FE) · `S-44` card gear/key buttons (FE) · `S-42` disconnect confirms and labels (FE) · `S-43` "Open account" notice (FE) · [p] `C-26b` Library Artists own account badges (FE)

**WP-6 Counts:** `C-19` `L-56` album artist and year differ (RS) · `C-21` Favorites "100+" and looser definition (both) · `C-23` Downloads header counts queue rows incl. cancelled (both) · `L-15` Identified KPI (FE) · `L-16` queue progress over every row ever (both) · `L-35` header counts vs what the click opens (both) · `L-74` Favorites album card total (FE) · `P-22` playlist counts and search (FE) · `P-25` Favorites playlist entry "0 tracks" (FE) · `PL-60` Lyrics header counts loaded rows (FE) · `PL-64` Lyrics quality report counts versions (both) · `S-39` service card counters (both) · `M-31` multi-source manifest counts (both) · `L-31` downloaded filter vs missing file; `stale` never shows (RS) · [p] `L-88` counts twice, "0" while loading (FE)

**WP-7 Library Tracks:** `L-29` queue panel mislabelled (FE) · `L-30` quarantine mode outside filter UI (FE) · `L-32` slow counters run twice (FE) · `L-33` sort looks active during search; title sort vs display title (both) · `L-34` `C-49` grid/group rows lack list behaviour (FE) · `X-65` menu no max height, doesn't close on scroll (FE) · `X-66` F/N act on the first selected only (FE) · `X-58` symbol-only search lists everything (RS) · [p] `L-37` compact row 40 px (FE, extends 23)

**WP-8 Album/artist pages:** `L-40` artist page reloads on the way out (FE) · `L-53` back loses tab and scroll (FE) · `L-54` album page blanks on every sync event (FE) · `L-55` stub album Play/Download silent; failed heart to console (FE) · `L-60` sort direction carries over (FE) · `L-61` rows/cards not keyboard reachable (FE) · `L-62` `C-46` album/artist rows and cards: different action sets (FE, extends 9/15/54) · `C-36` display_title only in Library/Metadata (FE) · `C-37` one primary artist picked arbitrarily (both) · `X-61` Albums/Artists text filter matches by track (RS) · `L-50` Albums compact rows overflow (FE) · `L-51` `C-56` empty states: filtered vs empty, no Clear filters (FE, extends #895) · `C-63` covers bypass TrackCover (FE) · [p] `L-58` `C-66` detail pages outside the design system (FE) · [p] `C-71` catalog fallback covers same colour (FE)

**WP-9 Track row/menu:** `C-64` `X-74` no shared row; heights 40/44/48/50 vs 38 px token (FE, extends 23) · `C-53b` `C-58` `X-63` five selection bars, SelectionBar unused, no Ctrl+A (FE, extends 22) · [p] `X-79` `C-38b` menu icons and casing (FE) · [p] `C-67` queue rows title+artist only (FE)

**WP-10 Favorites:** `L-75` "Open it to refresh" does nothing (FE) · `L-77` artist photos never show (RS) · `L-79` service pills list unconnected services, "Local" twice (FE) · `L-80` "match this filter" with no filter (FE) · `L-81` album Play uses album artist for every track (FE) · `L-82` filter/search/sort reset on return (FE) · `L-83` each sync event reloads to 100 rows (both) · `L-84` album quality menu clipped (FE) · `L-86` no Play all/Shuffle (FE) · `L-87` cards not keyboard reachable (FE) · `C-21` service column one arbitrary source (RS)

**WP-11 Playlists:** `P-10` "0 of N" success toast (FE) · `P-11` reorder then remove hits the wrong row (FE) · `P-12` huge playlists (FE) · `P-17` "Provider wins" without confirm (FE) · `P-18` delete imported: tombstone, no restore (both) · `P-19` smart builder free-text values (FE) · `P-20` empty name renames to "Smart Playlist" (FE) · `P-23` default order duplicates Name (RS) · `P-24` sync errors without reason (FE) · `P-26` rows ignore display_title/download/explicit (FE) · `P-27` density 56/44 (FE) · `P-28` Reviews → Playlists lands nowhere (FE) · `P-29` duplicate merge only records grouping (both) · `X-56` section counts ignore search (FE) · [p] `P-21` nesting > 8 lost; LIKE not escaped (RS) · [p] `P-32` polish list (FE)

**WP-12 Downloads:** `D-21` job ETA never shows (RS) · `D-23` More menu doesn't close outside (FE) · `D-24` design system, density (FE) · `D-25` three concurrency ranges (FE) · `D-26` failure messages blame the provider (FE) · `D-27` failure actions land nowhere specific (FE) · `D-29` Done shown for a missing file (both) · `D-31` large queues search (RS) · `D-32` percent 100 marks Done before delivery (FE) · `X-57` "No tracks match" while loading (FE) · [p] `D-36` polish list (FE)

**WP-13 Migrate:** `M-18` banner units and route (FE) · `M-19` transfer panel wording and outcome tone (FE) · `M-20` navigation during a run (FE) · `M-21` manual match writes nothing (FE) · `M-22` review panel errors (FE) · `M-23` preview step layout (FE) · `M-24` preflight state (FE) · `M-26` copy promises recurring migration (FE) · `M-27` skip_unmatched defaults differ (FE) · `M-28` history pagination (both) · [p] `M-30` design system (FE)

**WP-14 Metadata:** `PL-17` `X-20` selection-bar actions ignore selection (FE) · `PL-18` fields can't be cleared; track total lost (both) · `PL-19` fast typing shows stale results (FE) · `PL-46` File Tags actions offered where they can only fail (FE) · `PL-49` save writes display title into canonical title (FE) · `PL-50` manual tag write without file lock (RS) · [p] `PL-52` long values overflow (FE) · [p] `PL-53` design system (FE)

**WP-15 Lyrics:** `PL-61` instrumentals shown three ways (FE) · `PL-62` sync-type labels contradict (FE) · `PL-63` second "Lyrics Sources" dialog duplicates Settings (FE) · `PL-65` RTL lyrics reversed (FE) · `PL-66` `[offset:]` kept but not applied (FE) · `PL-67` two lines at the same time (FE) · [p] `PL-68` mini card padding (FE) · [p] `PL-69` `C-68` unstyled controls, ad hoc colours (FE)

**WP-16 Player:** `PL-28` full-player play button lacks loading/error states (FE) · `PL-29` failed Next/Prev freezes UI (both) · `PL-32` volume ignores input while muted (FE) · `PL-33` repeat-one flickers "Nothing playing" (FE) · `PL-34` lyrics button no feedback (FE) · `PL-35` "search lyrics" button with nothing playing (FE) · `PL-54` seek bar seeks every drag step; arrows 0.1 s (FE) · `PL-55` queue tap with shuffle loses order (FE) · `PL-56` queue mouse-only (FE) · [p] `PL-57` design system (FE)

**WP-17 Search:** `X-54` MusicBrainz search states (FE) · `X-55` accent-insensitive filters (FE) · `X-59` Ctrl+F from full player navigates behind it (FE) · `X-60` unused `search_library` has its own bugs (RS) · `X-62` search lost on navigation (FE) · `C-45b` palette vs search modal act differently (FE) · [p] `X-78` search boxes differ (FE)

**WP-18 Settings:** `S-10` reset/backup coverage · `S-11` artist separator / max path length · `S-13` save concurrency (likely) · `S-16` lyrics file controls in three tabs · `S-17` advanced logging/maintenance · `S-18` backup import/export · `S-19` navigation and deep links · `S-20` rendering composition (all FE unless the report says otherwise) · [p] `S-21` DraggableItem · [p] `S-22` session-only controls · [p] `S-23` internal codes visible · [p] `S-24` design system/density/a11y · [p] `S-25` copy vs behaviour · [p] `S-26` load path · `C-59` destructive confirms on BaseModal close on backdrop (FE)

**WP-19 Accounts:** `S-45` Activity tab · `S-47` per-account Sync now (Qobuz) · `S-49` Local Library path rows · `C-22b` Local Library shows whole-library count (FE) · [p] `S-48` details modal · [p] `S-50` visual details

**WP-20 Reviews/Duplicates:** `S-57` identity merge not undoable, one-off confirm (both) · `S-58` rows lack info to decide (FE) · `S-59` large queues load at once (both) · `S-60` Tidal "Export JSON plan" likely does nothing (FE) · `S-66` manual-merge pickers can't tell tracks apart (FE) · `S-67` `X-77` raw fingerprints widen the table (FE) · `S-68` merge record doesn't say what merged (both) · `S-70` render everything at once (FE) · `S-71` album/artist merges irreversible but page implies undo (FE) · [p] `S-61` design flaws · [p] `S-72` eyebrow vs sidebar

**WP-21 Onboarding/themes:** `S-75` quitting midway leaves first run broken (FE) · `S-76` wizard can't scroll in short windows (FE) · `S-77` folder path field does nothing (FE) · `S-80` theme contrast test coverage (FE, do first) · `S-81` status colours as text (FE) · `S-82` service themes inherit Chameleon tokens (FE) · `S-83` field borders below 3:1 (FE) · `L-19` no first-run checklist (FE) · [p] `S-78` onboarding/splash flaws

**WP-22 Shared components:** `C-55` tabs re-implemented 7 times, no arrow keys in 4 (FE) · `C-57` loading states without SkeletonRows (FE) · `C-60` PopoverPanel unused; Migrate dropdown no Esc (FE) · `C-61` ProgressBar unused; division by zero `MetadataView.vue:278` (FE) · `C-62` Logs header clips a button (FE) · `X-68` focus traps and Escape in palette/onboarding/popovers (FE) · `X-69` invisible Tab stop, danger dialogs focus the destructive button (FE) · `X-75` buttons under 40 px, hover-only actions (FE) · `X-76` hidden controls at narrow width (FE) · [p] `C-65` `X-72` eyebrows/titles vs navigation (FE, decision 6) · [p] `C-69` raw icons vs AppIcon · [p] `C-70` scrollbar styles copied · [p] `X-81` unknown routes redirect silently

**WP-24 Dashboard:** `L-13` "Sync accounts" only navigates (FE) · `L-17` generic auto-resolve confirm (FE, with L-01) · [p] `L-18` compact media rows 52 px, skeleton delay, chevrons, Recently played shows time (FE)

**WP-25 Shortcuts/navigation:** `X-67` one shortcut per combo, Cmd vs Ctrl, AZERTY (FE) · `X-73` artist tab resets, "Back to Library" only closes the player, "More" never active (FE)

---

## Suggested order for the beta-close thread

1. **Blockers** (section 1). Frontend ones first (PL-03, S-01, X-01, X-02 and the FE half of C-01) since they verify locally; then the Rust ones (L-01, PL-01, PL-02, L-63, P-01, C-01 backend) in the Rust PR.
2. **WP-1 toasts/errors** and **WP-2 Spanish**: small, app-wide, and they make every later bug visible and copyable.
3. **WP-3/4/5 helpers** (time, quality, service names): one helper each, then replace call sites. Many minor lines disappear with them.
4. **WP-9 shared track row + context menu** (beta 49/23), then WP-7, WP-8, WP-10, WP-11 on top of it.
5. **WP-6 counts** in the Rust PR together with #896, after decisions 2 and 3.
6. Remaining packages by view. WP-23 responsive last (beta report 4).

Every fix follows the user's rule: broken features get fixed, never removed.
