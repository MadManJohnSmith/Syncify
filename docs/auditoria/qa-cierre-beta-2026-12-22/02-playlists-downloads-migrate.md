# Quality audit, part 2: Playlists, Smart Playlists, Downloads, Migrate

Branch audited: `claude/beta-close-fixes` (PR #938 head `9c37818`), Dec 22, 2026. Report only: no code changed.

**How it was checked:** the Vue views, components, API wrappers and the Rust commands they call were read end to end. Rust can't compile here, so every backend claim comes from reading code. The frontend tests for these views were run and pass (44 files, 178 tests), so the problems below aren't covered by existing tests. Nothing was rendered, so layout claims (overflow, density, laptop width) are inferred from classes and need a look on the laptop. Known items from PR #938's table, the beta-close notes and open issues were left out.

**Totals: 99 findings.** 1 blocker, 47 major, 47 minor, 4 polish.

| View | Blocker | Major | Minor | Polish |
|---|---|---|---|---|
| Playlists + Smart Playlists (P) | 1 | 12 | 17 | 2 |
| Downloads (D) | 0 | 18 | 17 | 1 |
| Migrate (M) | 0 | 17 | 13 | 1 |

## Top 5

1. **P-01 (blocker):** every smart playlist is created under account id 1. Removing that account cascades and deletes all smart playlists; with no account 1, creating one fails.
2. **M-01:** the "presets keep content and destinations" fix (#39, marked done) only works in the UI. Rust's `MigrationOptions` has five fixed fields and drops `content` and `destinations`, so applying a preset falls back to Favorites only.
3. **P-02 / P-03:** Playlists checks `playlist.smart`, a field that doesn't exist (the real one is `is_smart`). Smart playlists can be edited by hand (remove, reorder, add), and the next rules save overwrites those edits. An inline rename turns the smart playlist into a normal one in the UI.
4. **M-03 / M-09 / M-10 / M-11:** Migrate has writes and destructive steps without the wizard's safety gate. Service→Service and history Re-run write to the destination with no preview or confirmation. Delete and Undo are allowed on running jobs; Delete also erases the journal that Undo needs.
5. **D-01 / D-09:** In Downloads, rows that fail with an expired session or "not found" stay under Active as "Downloading" until a full reload. "Cancel queued downloads" deletes the rows (SQL DELETE) instead of marking them cancelled.

## Cross-view themes (for the merge pass)

- **Default quality handled four ways:** Playlists forces `'hires'` (P-09), Favorites uses the global cap, Album/Artist omit the field, Library uses `effectiveMaxQualityLabel`. Unknown values are also upgraded to Hi-Res (D-30), and there are five label vocabularies for the same tier (D-19). Centralize this in `QualitySplitButton` / `enqueueDownloads` plus one formatter.
- **SQLite UTC timestamps read as local time:** M-17 (Migrate history), D-03 (`next_attempt_at`), D-21 (job `started_at`), P-32 (push panel). `parseSqliteUtc` already exists in `utils/statusTelemetry.ts`; grep all views for `new Date(row.*_at)`.
- **Row heights don't follow the approved 38 px compact row:** `ui/src/design/system.ts` has playlistTrack 56/44, download 44/36, track 40 (P-27, D-24). Channel notes say 38 px rows reached main with #908, but the code disagrees.
- **Spanish backend errors reach the UI:** M3U sandbox (P-15), playlist push (P-31), "No se pudo comprobar el fichero…" (D-28).
- **Errors that only go to the console or are swallowed:** D-14, P-13, M-07, M-29. All break the error rules (persistent toast, Copy full message).
- **Shared components not used:** custom progress bars, empty/error/loading states, selects and buttons in Downloads and Migrate instead of `ProgressBar`, `EmptyState`, `ErrorMessage`, `SkeletonRows`, `PopoverPanel` (D-23, D-24, M-29, M-30).
- **Deep links that land nowhere specific:** Reviews → Playlists (P-28), failure actions → Reviews/Accounts (D-27), Dashboard → failed downloads works only once (D-16).
- **Account/service identity:** raw ids such as "account 7" and lowercase service ids in Migrate (M-25); smart playlists labeled with account 1's service (P-01).
- **Track row behavior differs from Library:** Playlists has no context menu, no multi-select, no row download, no queue-from-here, and uses `title` instead of `display_title` (P-07, P-26). These should come from the central context menu work (#49).

---

## Playlists and Smart Playlists

**P-01 · Smart Playlists – create / Accounts · blocker**
- **What's wrong:** smart playlists are saved under account 1, so removing that account deletes them all (FK `ON DELETE CASCADE`, and account removal runs `DELETE FROM playlists WHERE account_id = ?`). With no account 1, creation fails with an FK error. PL00 (#153) fixed this for local playlists only.
- **Evidence:** `ui/src/api/playlists.ts:705` (`accountId ?? 1`); `src-tauri/src/commands/playlists.rs:3486` (`unwrap_or(1)`); migration 0110:60; `db.rs:92`; `commands/accounts.rs` ~688.
- **Fix:** `account_id NULL` plus `local_uuid`, like `create_playlist_core`. Add a migration moving existing `is_smart=1` rows to NULL, and stop the UI sending 1.
- **Cross-view:** the Accounts removal summary counts smart playlists; `get_playlists` labels them with account 1's `service_name`.

**P-02 · Playlists – detail (smart) · major**
- **What's wrong:** the edit guards check `selectedPlaylist.smart`, which never exists (the field is `is_smart`; `selectedPlaylist` is `ref<any>`). Smart playlists get Remove buttons, "Add Tracks", drag-reorder, inline rename and description edit. The next rules save overwrites those edits.
- **Evidence:** `PlaylistView.vue:1211`, `:1222`, `:1856`, `:2434`; `api/types/playlists.ts:19`.
- **Fix:** use `is_smart` in all guards. Keep rename possible, but through `update_smart_playlist`.

**P-03 · Playlists – detail (smart rename) · major**
- **What's wrong:** an inline rename goes through `update_playlist`. Its response leaves out `is_smart` and `rules_json`, and `applyUpdatedPlaylist` spreads it over the list entry. The playlist moves to "My Playlists" or "Imported from <service>" and "Edit rules" disappears until reload.
- **Evidence:** `commands/playlists.rs` `update_playlist_core` SELECT ~197–210; `PlaylistView.vue` `applyUpdatedPlaylist` ~1925.
- **Fix:** add `is_smart, rules_json, COALESCE(p.source_service, s.name)` to that SELECT; keep identity fields on merge; route smart renames to `updateSmartPlaylist`.

**P-04 · Playlists – detail header and table · major (data)**
- **What's wrong:** several values are placeholders or fields that never arrive.
  - Duration is always "0m"; size is always "0 MB".
  - The Added column always says "Recently", though `playlist_tracks.added_at` exists.
  - The "Synced with X" badges (`linkedServices`) are never filled.
  - `last_synced` isn't selected by `get_playlists`, so it never shows.
- **Evidence:** `PlaylistView.vue:328`, `:330`, `:1274`, `:308`, `:183`, `:331`; `library.rs:2197`.
- **Fix:** compute duration and size in the backend; return `added_at`, `last_synced` and the linked sources.

**P-05 · Playlists – Import URL · major**
- **What's wrong:** the URL only picks the service.
  - Spotify and Qobuz import all of the account's playlists.
  - Tidal and Deezer run the full library import (favorites, albums, artists), with playlist errors discarded (`let _ =`).
  - The toast "Imported N playlists" shows the favorite-track count.
  - The account is the newest active one, not the one in the URL, so another user's public playlist can't be imported.
- **Evidence:** `PlaylistView.vue` `importPlaylist` ~2088; `api/playlists.ts:481–497`; `commands/service.rs:1636–1720`, `:14–27`.
- **Fix:** parse the playlist id and import that one playlist (`fetch_remote_playlist_tracks` exists); report real counts; let the user pick the account.

**P-06 · Playlists – detail, Shuffle · major**
- **What's wrong:** Shuffle fetches every page and then plays one random track; it doesn't queue the shuffled playlist. The Artist view's Shuffle (#53) does queue it.
- **Evidence:** `PlaylistView.vue:2363–2367`.
- **Fix:** shuffle the rows and call `player.replaceQueueAndPlay`.
- **Cross-view:** Artist, Album and Favorites Shuffle should behave the same way.

**P-07 · Playlists – detail, track rows · major**
- **What's wrong:**
  - Row Play plays only that track; the rest of the playlist isn't queued.
  - Rows look clickable (`cursor-pointer`) but have no click or double-click handler.
  - There's no context menu at all.
  - `downloadTrack()` (`:2333`) is never called.
  - `selectedTracks` is never filled, so there's no multi-select or SelectionBar.
- **Fix:** play from that index with the rest queued; double-click plays; wire the row menu to the central registry (#49; here the menu is missing, not broken); add multi-select with the shared SelectionBar.
- **Cross-view:** Library and Favorites rows.

**P-08 · Playlists – adding tracks · major**
- **What's wrong:** the empty state says "Drag tracks here or click Add Tracks", but no drop target accepts tracks. "Add Tracks" asks for internal track IDs separated by commas. Sidebar items set `setData('playlist')` and nothing reads it.
- **Evidence:** `addTracksById` `:1965`; reorder-only drop handler.
- **Fix:** build the "Add to playlist" picker (Stitch gallery 1.2: search plus checkboxes) for "Add Tracks"; accept tracks dragged from Library onto the list and onto sidebar items.

**P-09 · Playlists – Download split button · major**
- **What's wrong:** "Default · Follow Settings" is replaced with `'hires'`.
- **Evidence:** `PlaylistView.vue:2300`.
- **Fix:** follow the global cap like Favorites, or omit the field.
- **Cross-view:** see the default-quality theme above.

**P-13 · Playlists – sidebar load · major**
- **What's wrong:** if `loadPlaylists()` fails, the error only goes to the console and the sidebar shows "My Playlists (0)", which looks like no playlists exist. There's no loading state on first load. Conflict, push, duplicates and artwork loads also fail silently.
- **Evidence:** `PlaylistView.vue:1526`.
- **Fix:** SkeletonRows while loading; ErrorMessage with Retry; small inline errors for push and conflict state.

**P-14 · Playlists – Create Playlist modal · major**
- **What's wrong:** "Make playlist public" does nothing: it isn't sent, `create_playlist` has no parameter, and `update_playlist` ignores it (`let _ = is_public`). Create has no busy guard, so a double-click makes two playlists.
- **Fix:** persist `is_public` (the column exists) and apply it on push or export; until then, say in the hint where it takes effect. Add an `isCreating` guard.

**P-15 · Playlists – M3U export · major**
- **What's wrong:** the save dialog allows any folder, but the writer only allows the audio folder, `~/Music`, Downloads, Documents and app data. Desktop or an external drive fails with a Spanish error: "Acceso denegado… (sandbox violation)". `~/Music` is hardcoded, so it misses "Música".
- **Evidence:** `commands/playlists.rs` ~1190–1300.
- **Fix:** treat a native-dialog path as consent (keep the extension, hidden-file and system-dir checks), or default the dialog into an allowed folder and explain why. Translate the messages to English.

**P-16 · Playlists – conflict review dialog · major**
- **What's wrong:** a membership conflict shows only "N tracks" vs "M tracks". "Use provider" then replaces local membership without showing which tracks change. Stitch 1.12 has a per-track diff. The `dismiss` resolution exists in the API with no button.
- **Evidence:** `PlaylistConflictReviewsDialog.vue` `valueLabel`; `local_track_ids` and `provider_track_ids` are available.
- **Fix:** render added and removed tracks by title; add Dismiss.
- **Cross-view:** the Reviews "Playlist conflicts" tab.

**P-10 · Playlists – Download missing · minor**
- **What's wrong:** when 0 tracks are queued, it still shows a success toast "0 of N" and the banner says "N skipped" with no reason.
- **Evidence:** `:2304–2314`.
- **Fix:** use `enqueueRefusal(res)` and `skipReasons`.

**P-11 · Playlists – reorder then remove · minor**
- **What's wrong:** after a drag-reorder, rows keep their old `position` and `rowKey`. The next Remove matches nothing ("no longer in the playlist") or, with repeated tracks, removes a different occurrence.
- **Evidence:** `onTrackDrop` ~2499.
- **Fix:** rewrite positions after a successful reorder, or reload.

**P-12 · Playlists – huge playlists · minor**
- **What's wrong:**
  - Every Remove or Add reloads from the top and loses scroll position.
  - Add also reloads every cover.
  - Reordering needs every page loaded, but there's no "Load all".
  - Full fetches page at 100 although Rust allows 500.
- **Fix:** patch rows locally; add "Load all to reorder"; page at 500.

**P-17 · Playlists – conflict mode · minor**
- **What's wrong:** switching to "Provider wins" applies immediately without confirmation, though it overwrites local edits on the next sync.
- **Evidence:** `onConflictModeSelected` `:1811`.
- **Fix:** danger-style ConfirmDialog.

**P-18 · Playlists – delete imported · minor**
- **What's wrong:** Delete only tombstones the row: it stays on the provider, is never re-imported, and can't be restored. The confirm says only "Delete playlist?".
- **Fix:** type-specific confirm text; a restore for tombstoned playlists.

**P-19 · Smart Playlists – builder · minor**
- **What's wrong:**
  - Quality and Service are free text, but the backend compares tokens (`hires`, `lossless`, `lossy`, service names), so "Hi-Res" or "FLAC" match nothing.
  - Empty rules are silently skipped.
  - With no conditions, the preview says "No tracks match" and Save still works.
  - Raw values show: "all"/"any", "true"/"false", "Stable order by track id".
- **Fix:** selects with known values; mark incomplete rules; block Save with no compiled condition; readable labels.

**P-20 · Smart Playlists – save name · minor**
- **What's wrong:** when editing, an empty name sends `'Smart Playlist'` and renames the playlist; the backend keeps the name if it gets `null`.
- **Evidence:** `:2052`.
- **Fix:** send `null`.

**P-22 · Playlists – counts and search · minor**
- **What's wrong:**
  - The header badge includes Favorites ("1 playlists" when there are none) and disagrees with "All (N)".
  - Searching filters the imported groups but not the My/Smart counts or Favorites.
  - There's no "No playlists match" state.
  - Collapsed groups hide matches, and default expansion differs by service (`:1106`).
- **Fix:** one counting rule everywhere; filtered counts; an empty state; auto-expand groups with matches.

**P-23 · Playlists – sort · minor**
- **What's wrong:** "Default order" is meant to be newest first, but the backend returns `ORDER BY name ASC`, so it duplicates Name. Stitch's "Recently updated" is missing.
- **Fix:** sort by `updated_at DESC` and label it "Recently updated".

**P-24 · Playlists – Sync errors · minor**
- **What's wrong:** the failure toast lists only account names and drops the reason (expired session, etc.). There's no Reconnect action. This is distinct from the fixed #16, which was about scope.
- **Evidence:** `:1550–1556`.
- **Fix:** include each account's message and a Reconnect action.

**P-25 · Playlists – Favorites entry · minor**
- **What's wrong:**
  - It shows "0 tracks" until clicked.
  - Its header says "Local Playlist".
  - Title and description look editable but do nothing.
  - It has no Play button or menu.
  - Download only shows a "does not apply" toast.
- **Fix:** load the count on mount; label it "Favorites"; drop the edit affordances only here; add Play; open DownloadFavoritesModal.

**P-26 · Playlists – row data congruence · minor**
- **What's wrong:** rows use `title`, while Library and Metadata use `display_title || title`. `download_status`, `available_services`, `explicit` and `quality` are returned but not shown, so unavailable or not-downloaded tracks look normal.
- **Fix:** use `display_title` and add the Library indicators.
- **Cross-view:** Library and Metadata.

**P-27 · Playlists – density · minor**
- **What's wrong:** playlist rows are 56/44 px, against the approved 38 px compact row and `clamp(44px,3vw,52px)` comfortable row.
- **Evidence:** `design/system.ts`; tinta-DESIGN.md:334, 745.
- **Cross-view:** all row heights in `system.ts`.

**P-28 · Reviews → Playlists · minor**
- **What's wrong:** "Resolve in Playlists" opens `/playlists` with no target, so the conflict dialog doesn't open. Playlist near-duplicates (#75) never appear in Reviews.
- **Fix:** support `?playlist=<id>&conflicts=1`; add near-duplicates to Reviews.

**P-29 · Playlists – duplicate Merge · minor (inferred)**
- **What's wrong:** Merge only records the grouping. Both playlists stay in the sidebar unchanged, and the list doesn't reload.
- **Fix:** show one canonical entry with its sources after a merge.

**P-30 · Library → Add to playlist · minor**
- **What's wrong:** smart playlists are listed in Library's add-to-playlist pickers; added tracks vanish on the next rules save.
- **Evidence:** `LibraryView.vue:596`, `:902`, `:1774`.
- **Fix:** exclude `is_smart`.
- **Cross-view:** Library.

**P-31 · Copy · minor**
- **What's wrong:** Spanish push errors from `services/playlist_push.rs:382–456` show in the Retry toast and `last_error`. "Could not queue playlist: <err>" puts the error in the toast title, so it can't be copied.
- **Fix:** translate; pass the error as the toast message.

**P-21 · Smart Playlists – rule edge cases · polish**
- **What's wrong:** the editor allows unlimited nesting, but the parser drops groups deeper than 8 when the rules are reopened, so resaving loses them. LIKE values don't escape `%` and `_`, so "contains _" matches everything.
- **Fix:** cap nesting at the parser depth (or lift the cap); escape LIKE values with `ESCAPE`.

**P-32 · Playlists – polish**
- Raw UTC timestamps in the push panel.
- Icon mismatches: the Smart pill and the "Open" menu item.
- No tooltip on truncated sidebar names.
- Four separate header buttons, where Stitch 03 has a split "Create Playlist ▾ Smart".
- No Undo on "Track removed".

**Playlists: checked and fine.**
- Virtualized list with sequence guards.
- Separate loading, error-with-retry, empty and load-more states.
- Stable row keys for repeated tracks.
- Shared PageHeader and FilterBar.
- QualitySplitButton in the header.
- ConfirmDialog on delete.
- Conflict mode asked before the first local edit of a remote playlist.
- Smart preview is debounced and shares the same SQL as materialization.
- Empty rules materialize zero tracks, never the whole library.
- M3U counts are real.
- Lazy artwork.

---

## Downloads

**D-01 · Downloads – queue · major**
- **What's wrong:** terminal events with status `requires_auth` or `not_found` leave the row under Active as "Downloading" while stats count it as failed. Some permanent-failure paths emit no terminal event at all.
- **Evidence:** `DownloadsView.vue:1800`; `worker.rs:4018–4045`, `:2284` (`persist_permanent_failure`), `:3104`, `:1604`, `:2648`, `:2658`.
- **Fix:** treat any `terminal:true` event that isn't complete or cancelled as failed and reload the row; emit a terminal event in Rust; resync when stats show fewer active rows than are loaded.
- **Cross-view:** StatusBar and Library download pills.

**D-02 · Downloads – history · major**
- **What's wrong:** the first history page is the 250 oldest rows (`ORDER BY id ASC`). Later, `fetchNewRows` pulls every newer row at once (limit 50,000), which defeats the #601 paging.
- **Evidence:** `DownloadsView.vue:1529–1530`, `:1466–1472`; `commands/queue.rs:2633–2636`.
- **Fix:** newest-first with a `before_id` cursor.

**D-03 · Downloads – failed · major**
- **What's wrong:** rows with an automatic retry scheduled (`failed` plus a future `next_attempt_at`) count as Failed, show Retry, and "Clear failed" deletes them, which cancels the retry. They then jump to Downloading on their own.
- **Evidence:** `worker.rs:2169–2197`, `:958–963`; `utils/downloadRow.ts` `queuedNote`.
- **Fix:** show "Retrying at HH:MM" (parsed as UTC); exclude these rows from Failed and Clear failed, or name them in the confirm.

**D-04 · Downloads – queue · major**
- **What's wrong:** rows blocked by expired credentials or an open circuit breaker say "Waiting for a slot" while slots sit idle, and the ETA counts them.
- **Evidence:** `worker.rs:925–949`.
- **Fix:** return a blocked reason from `get_queue`; show "Waiting: Qobuz sign-in expired" with Reconnect.

**D-05 · Downloads – throughput · major**
- **What's wrong:** each event overwrites the global throughput with one track's speed, so it doesn't sum parallel downloads. Rows without their own speed borrow another track's. The `prev_bytes` fallback doesn't exist in the Rust event, so it uses cumulative bytes and inflates the speed.
- **Evidence:** `DownloadsView.vue:1684–1686`; `worker.rs:714–738`.
- **Fix:** keep speed per row and sum the active rows; show "—" when a row has no speed.
- **Cross-view:** `StatusBar.vue:963–970` has the same overwrite.

**D-06 · Downloads – queue ETA · major**
- **What's wrong:** the ETA assumes 25 MB per track and 1.5 MB/s when the speed is 0, so it can read "0 KB/s · ETA 5h 33m".
- **Evidence:** `DownloadsView.vue:1120–1126`.
- **Fix:** estimate from real throughput or bytes left; otherwise "—", and "Paused" while paused.

**D-07 · Downloads – Queue report · major**
- **What's wrong:** most numbers are placeholders.
  - `deduplicated: 0` is hardcoded.
  - "Eligible" always equals "Selected".
  - LRC counts library-wide lyrics, not downloaded files.
  - Covers counts distinct albums.
  - Booklets counts album titles containing "Edition".
  - The UI also adds +1 per completion.
- **Evidence:** `commands/queue.rs:2766–2862`; `DownloadsView.vue:171`, `:1785–1790`.
- **Fix:** count real sidecars from the delivery records; compute dedup from the enqueue result; hide counters without a source.

**D-08 · Downloads – queue · major**
- **What's wrong:** an active download can't be cancelled per track, though `cancel_queue_item` and `cancel_download` exist and abort the transfer. The detail panel says only queued rows can be cancelled.
- **Evidence:** `commands/queue.rs:2931–2968`; `DownloadDetailPanel.vue`.
- **Fix:** add Cancel to active rows and the detail panel.

**D-09 · Downloads – More menu · major**
- **What's wrong:** "Cancel queued downloads" runs `DELETE FROM download_queue WHERE status='queued'`.
  - The rows vanish and can't be retried.
  - The jobs end below 100% (total = requested).
  - The confirm says "clear" and counts only loaded rows.
- **Evidence:** `commands/queue.rs:3134–3154`; `DownloadsView.vue:1877–1894`.
- **Fix:** `UPDATE … SET status='cancelled'` like `cancel_job`; take the count from stats.

**D-10 · Downloads – job panel · major**
- **What's wrong:** "Cancel pending" has no confirm, and cancelled rows can never be retried (retry only acts on `failed`).
- **Evidence:** `DownloadsView.vue:708–721`; `download/jobs.rs:1273–1303`.
- **Fix:** confirm with the count; add Requeue for cancelled rows and jobs.

**D-11 · Downloads – failure actions · major**
- **What's wrong:** the `rejected_quality` advice says "Allow a lower quality in Download Settings", but the action opens the in-page drawer, which only has concurrency and folder. The fallback setting is in Settings › Quality. `file_verification_failed` has the same problem.
- **Evidence:** `utils/downloadFailure.ts`.
- **Fix:** route quality causes to Settings › Quality and folder causes to Settings › Downloads.

**D-12 · Downloads – settings drawer · major**
- **What's wrong:** the settled decision is that this button is a shortcut to Settings. The drawer instead:
  - offers concurrency 1–5 while the stepper allows 1–10;
  - saves typed paths without validation and keeps a stale "Valid" badge;
  - saves on Browse even if the user then closes;
  - mutates the shared settings even when closed without saving.
- **Evidence:** `DownloadsView.vue:363–367`, `:2084–2116`; `SettingsGeneral.vue:119–135`.
- **Fix:** open Settings › Downloads, moving any drawer-only info there.

**D-13 · Downloads – reorder · major**
- **What's wrong:** `reorder_queue` writes only `position`, but sorting uses `priority DESC` first (Favorites jobs use priority 60, normal 50). Drags across priorities snap back after the toast "Queue order updated". Errors only go to the console.
- **Evidence:** `commands/queue.rs:2746–2764`; `worker.rs:966`.
- **Fix:** also set priority to the neighbor's; toast on error.

**D-14 · Downloads – actions · major**
- **What's wrong:** these have no catch or toast: Retry (and the R key), Remove, Clear completed, Clear queued, Retry all failed. In Settings Quality, a failed save leaves the select showing an unsaved value.
- **Evidence:** `DownloadsView.vue:1854–1937`, `:2030–2035`; `SettingsQuality.vue` `handleGlobalCeilingChange` and `handleQualityChange`.
- **Fix:** persistent error toast with the full copyable message; revert selects on failure.

**D-15 · Favorites modal · major**
- **What's wrong:**
  - Destinations are a fixed list including Deezer and SoundCloud, but only Qobuz, Tidal and Amazon can download; small jobs are created and then fail.
  - Sources are a fixed list.
  - "Sync cloud favorites first" syncs a fixed list and swallows errors.
- **Evidence:** `DownloadFavoritesModal.vue`; `download/providers/`; `download/jobs.rs:566–577`.
- **Fix:** build both lists from connected accounts and real download providers; show sync failures.

**D-16 · Downloads – deep link · major**
- **What's wrong:** `?filter=failed` is read only on mount, and the view is kept alive, so Dashboard's "Go to failed downloads" works once.
- **Evidence:** `DownloadsView.vue:2128–2130`; `keepAliveViews.ts:46`; `DashboardView.vue:1337`.
- **Fix:** read it in `onActivated` too, or watch the route.
- **Cross-view:** Dashboard.

**D-17 · Downloads – history · major**
- **What's wrong:** skipped and cancelled rows aren't loaded on refresh, but "All Queue (N)" counts them, so the count never matches. The job panel's "N skipped" can't be inspected. There's no filter for them.
- **Evidence:** `DownloadsView.vue:1526–1534`.
- **Fix:** page cancelled and skipped rows; add them as filters in the Filters popover.

**D-18 · Downloads – layout · major (inferred, check on the laptop)**
- **What's wrong:**
  - Width: fixed columns (112+104+108+172 px) plus a 340 px detail panel leave about 100 px for Track and Album at 1280 px.
  - Height: the 2×2 KPI strip, Problems, banner and jobs panel leave few list rows at 768–800 px.
- **Evidence:** `DownloadsView.vue:2182`.
- **Fix:** hide Album and Requested at narrow widths; overlay the detail panel below ~1440 px; one-row or collapsible KPIs.

**D-19 · Quality labels · minor**
- **What's wrong:** five vocabularies for one tier: "Hi-Res/CD/320", "Hi-Res Lossless/AAC 320 kbps", "High (lossy)", "Lossless max.", "FLAC 24/96". `'high'` is always labeled AAC, but Qobuz 320 is MP3. `'any'` shows raw. The below-request flag only checks AAC.
- **Fix:** one shared formatter in Library's "24/96" style.
- **Cross-view:** all views.

**D-20 · Downloads – quality · minor**
- **What's wrong:** "Default" rows show "Hi-Res Lossless" even with a Lossless ceiling. The raw `decision_reason` string shows as Reason.
- **Evidence:** `worker.rs:2414`, `:2499`.
- **Fix:** "Default (up to Lossless)" and the reason as a sentence.

**D-21 · Job panel · minor**
- **What's wrong:** the job ETA never shows: `download_jobs.started_at` is never written, and it would be parsed as local time anyway.
- **Evidence:** `download/jobs.rs:863–868`.
- **Fix:** set it at creation and parse it as UTC.

**D-22 · Toasts · minor**
- **What's wrong:** "Download job created" appears twice (modal plus view). "Concurrency Updated" fires on every +/− click.
- **Fix:** keep one job-created toast; drop the concurrency toast.

**D-23 · Header · minor**
- **What's wrong:** the More menu doesn't close on an outside click.
- **Evidence:** `DownloadsView.vue:36–55`.
- **Fix:** use `PopoverPanel`.

**D-24 · Design system · minor**
- **What's wrong:**
  - Custom empty, error, loading and progress elements instead of the shared ones.
  - `px-8` hardcoded in the jobs panel, Problems and banner, so they misalign in Compact.
  - Rows are 36 px Compact and 44 px Cozy, against 38 px and the clamp.
- **Fix:** use the shared components and density tokens.

**D-25 · Concurrency · minor**
- **What's wrong:** three controls with three ranges: stepper 1–10, drawer 1–5, Settings {1–6, 8, 10} (7 and 9 highlight nothing). Fast clicks lose a step.
- **Fix:** one range and one shared control.

**D-26 · Failure messages · minor**
- **What's wrong:** `malformed_provider_payload`, `database_failed` and `repair_input_changed` say "Unexpected error from {service}", blaming the provider for local errors. `filesystem_failed` advises permissions even when the disk is full.
- **Fix:** add these classes and a disk-full message. This is copy, separate from #640.

**D-27 · Failure actions · minor**
- **What's wrong:** "Search library" searches the same local track instead of the catalog. Reviews and Accounts links have no tab or service.
- **Fix:** catalog search; deep links to the tab and account.

**D-28 · Copy · minor**
- **What's wrong:** "No se pudo comprobar el fichero descargado…" shows from "Clean rows without file".
- **Fix:** English.

**D-29 · Downloads vs Library · minor**
- **What's wrong:** Library shows "not downloaded" from `missing_since`, while Downloads still shows Done with a quality badge for the same track. This is display only, separate from #674 and #897.
- **Fix:** return `missing_since` in `get_queue` and show "File missing".
- **Cross-view:** Library.

**D-30 · Quality · minor**
- **What's wrong:** `normalizeQuality` maps unknown strings to `'hires'`, duplicated in `api/queue.ts` and `downloadEnqueue.ts`.
- **Fix:** return `undefined` so the download follows Settings.

**D-31 · Large queues · minor**
- **What's wrong:** the first search keystroke loads the whole history, 250 rows per call (~150 calls at 38k rows). Queued rows are capped at 50,000 while tab counts use loaded rows.
- **Fix:** backend text search.

**D-32 · Queue · minor**
- **What's wrong:** `percent >= 100` marks a row Done while validation, tagging and the delivery gate still run.
- **Evidence:** `DownloadsView.vue:1656`, `:1696`.
- **Fix:** only `status === 'complete'` marks a row Done.

**D-33 · Favorites modal · minor**
- **What's wrong:** it opens with a limit of 5 ("Sample"). "All · 10k+" is hardcoded. The title doesn't mention Favorites.
- **Fix:** default to All and show the real count.

**D-34 · Data · minor**
- **What's wrong:** no row or detail panel shows `created_at` or `completed_at`.
- **Fix:** a relative time from UTC.

**D-35 · Error state · minor**
- **What's wrong:** after a failed refetch, old rows sit under the error with no stale label.
- **Fix:** label them as stale or hide them.

**D-36 · Polish**
- Completed and Failed counts appear 3–4 times each.
- The Failed KPI card doesn't jump to the Failed tab.
- "{N} Tracks" counts queue rows.
- KiB/s and KB/s are mixed.
- The `resolvecover` phase always says "animated cover".
- Danger items sit next to Refresh in More.
- "Queue report" doesn't show whether it's on.

**Downloads: checked and fine.**
- PageHeader and FilterBar standard.
- Virtualized list with history guards (#609).
- Confirms on bulk clears and removes.
- Problems counts from full-queue stats.
- Retry by class.
- Job cancel and retry, pause/resume, and Show in folder are wired.
- Missing-file count and remove are wired.
- Delivered quality comes from delivery records.
- No Spanish in Vue strings.
- Event names match Rust.

---

## Migrate

**M-01 · Presets · major**
- **What's wrong:** `save_migration_template` takes a typed `MigrationOptions` with five fields (`match_threshold`, `skip_unmatched`, `create_playlists`, `merge_existing`, `download_matched`). serde drops `content` and `destinations`, so applying a preset falls back to Favorites (± Playlists) and the first destination. This is the backend half of #39, which is marked done.
- **Evidence:** `src-tauri/src/models.rs:364`; RS `save_migration_template` ~5794–5820; `MigrationView.vue` `saveTemplate` ~2668 and `useTemplate` ~2630.
- **Fix:** add `content` and `destinations` (Option<Vec<String>>) or template columns; add a round-trip test.

**M-02 · Presets · major**
- **What's wrong:** presets don't keep accounts or options, though the subtitle promises "source, destination, and options".
  - Saving writes the defaults, not the user's Skip toggle; applying never restores it.
  - Accounts aren't saved, so a Qobuz→Qobuz preset can swap source and destination.
  - A deleted account silently falls back to another account or to "service-wide".
- **Fix:** save `skip_unmatched`, threshold and account ids; on apply, warn and ask when an account is gone.

**M-03 · Service→Service · major**
- **What's wrong:** remote writes start with no preview for the pair and no "I confirm" step, unlike the wizard. A failed preview still allows Next → Start.
- **Evidence:** `MigrationView.vue` `canProceed` ~2075, `startServiceMigration` ~2470, svc step 4 ~476.
- **Fix:** the same preview-and-confirm gate as the wizard, via a shared helper.

**M-04 · Both modes · major**
- **What's wrong:** preview and review state (`previewResult`, `reviewJob`, `reviewItems`, `matchFilter`) is shared between modes. Service→Service shows the wizard's counts and list, and multi-source dry runs overwrite them.
- **Fix:** key the state per mode or pair; clear it on mode switch.

**M-05 · Transfer (wizard step 5) · major**
- **What's wrong:** "Destination review · no changes made yet" stays on screen during and after writing.
- **Evidence:** ~818.
- **Fix:** show it only before start; then show "Writing to…" or "Written to…".

**M-06 · History · major**
- **What's wrong:** cancelled and running jobs show as red "Failed", and `partial` never exists. A completed job where every item failed shows green "Completed".
- **Evidence:** history ~966; RS `close_migration_job` 5351.
- **Fix:** map all five statuses; derive partial from counts.

**M-07 · History/details · major**
- **What's wrong:** the job's `error_message` is never shown anywhere.
- **Fix:** show it in Details (selectable, with Copy) and as the status chip's tooltip.

**M-08 · Resume after restart · major**
- **What's wrong:** a failed resume writes `failed` but emits no progress event, so the UI stays on "Transferring…" with the active banner. Cancel then reports success even when no row matched.
- **Evidence:** RS 5336, 5625; `main.rs:1024–1036`; `useMigration.setupProgressListener`.
- **Fix:** emit a terminal `failed` event with the reason and handle it; make `cancel_migration` return an error when 0 rows change.

**M-09 · History Re-run · major**
- **What's wrong:**
  - It writes with no preview or confirm.
  - It never re-searches skipped ("no match") items.
  - It shows no progress or busy state, so clicks queue more runs.
  - Errors are swallowed ("Marked 0 failed items…" with a raw UUID).
  - It's offered on running jobs.
- **Evidence:** `handleRetryMigration` ~1741; `useMigration.retryFailed`; RS 5641–5745.
- **Fix:** confirm naming the destination account; disable while running; show progress in the transfer panel; real errors; include skipped items or label it "Retry failed".

**M-10 · History delete · major**
- **What's wrong:** delete works on running jobs and cascades the journal (so Undo is lost) and the user's manual matches. The confirm says only "Are you sure?".
- **Evidence:** RS 5768; migrations 0124:37, 0017:25.
- **Fix:** refuse delete for pending or running jobs; say in the confirm what's lost, or keep the journal and matches.

**M-11 · Details/undo · major**
- **What's wrong:** Undo runs on running jobs without the runner lock and races the writer.
- **Evidence:** RS `run_migration_undo` 2236.
- **Fix:** allow it only on terminal jobs, take the lock, and disable the button.

**M-12 · Wizard destinations · major**
- **What's wrong:** step 3 offers several destinations ("a separate migration runs for each") and presets restore several. Step 5 always blocks ("Batch writes are disabled"), and preview and review cover only the first.
- **Fix:** keep the feature: one preview and confirm per destination, run in series. Until then, say on step 3 that only one can start.

**M-13 · Multi-source · major**
- **What's wrong:** Playlists without Favorites sends `['playlists']`, which the backend rejects. The panel shows a generic "Could not migrate", and the dry run previews 0.
- **Evidence:** `MigrationMultiSourcePanel.vue` `pairs` / `runLiveTransfer`; RS `validate_requested_collections` ~4500.
- **Fix:** add tracks with playlists, as the wizard does; show the backend reason.

**M-14 · Multi-source run · major**
- **What's wrong:** no progress, no counts and no cancel, though the backend emits `migration-progress`. A job where every item failed shows "done". This is distinct from #885: here the progress exists but isn't rendered.
- **Fix:** reuse `MigrationTransferPanel` per pair.

**M-15 · Preview at scale · major**
- **What's wrong:** for 30k tracks, Start waits on a full remote dry run (one search per track plus a 20 ms sleep) that can't be cancelled. The job then searches again, and the review panel searches again: three passes.
- **Evidence:** RS `preview_migration` 275–420.
- **Fix:** a cancel token; persist dry-run matches per pair for the job to reuse; optionally allow Start after a sampled preview with consent.

**M-16 · Results · major**
- **What's wrong:** pre-existing items count as completed, so a re-run shows "Successfully transferred N" and 100% when almost nothing was written. The info panel says duplicates are skipped, which contradicts the counters.
- **Evidence:** RS 3094, 3186.
- **Fix:** add `preexisting_count`; show Added / Already there / Failed / Skipped.

**M-17 · History dates · major**
- **What's wrong:** `new Date(job.created_at)` reads a SQLite UTC string as local time (6 h off for Mexico City), and WebKitGTK may return Invalid Date (inferred).
- **Fix:** `parseSqliteUtc`.
- **Cross-view:** grep every view.

**M-18 · Banner · minor**
- **What's wrong:**
  - The banner says "tracks/s" for an items-per-minute value.
  - The route reads "Source → Destination" for multi-source and Re-run jobs.
  - Speed is inflated after a resume.
- **Fix:** "items/min"; route from the job row; speed counted from the resume.

**M-19 · Transfer panel · minor**
- **What's wrong:**
  - Every item kind is called "tracks".
  - The confetti and "Transfer complete!" show even when everything failed.
  - "View Failed Tracks" opens collapsed and shows even with 0 failed.
  - "New Migration" and "Done" do the same thing.
  - The ETA reads "~calculating... remaining".
- **Fix:** "items" with a per-collection breakdown; tone by outcome; open the failed list or relabel the button; keep one reset button.

**M-20 · Wizard navigation · minor**
- **What's wrong:** Back/Next and Apply Preset work during a run; going back and forward restarts a full dry run while the job writes.
- **Fix:** disable them while a transfer is running.

**M-21 · Manual match · minor**
- **What's wrong:** it writes nothing to the destination, the toast reads as done, and the item drops out of the lists, so the lists disagree with the counters.
- **Fix:** say it applies on the next run; offer "Retry now"; count matched items in Details.

**M-22 · Review panel · minor**
- **What's wrong:** a failed decision replaces the whole list, and Retry restarts at offset 0. An empty search shows two messages, one in red. Decisions don't refresh the summary cards.
- **Fix:** per-item errors; one neutral empty message; refresh counts.

**M-23 · Preview step layout · minor**
- **What's wrong:** four stacked blocks with overlapping counts. "Total Items" vs "Total Tracks" for the same number. With only Albums/Artists selected, it says "No tracks found… Go to Accounts to sync", which is false.
- **Fix:** one preview with counts per collection.

**M-24 · Preflight · minor**
- **What's wrong:** while "Checking schema…" runs, the step gate counts as clear (the backend re-checks). After "Cancel preview" there's no restart.
- **Fix:** a blocking "checking" state; a Restart preview button.

**M-25 · Identity · minor**
- **What's wrong:** labels show "account 7", "service-wide", "default", "qobuz · account 3" and lowercase service ids, though `formatAccountLabel` and `getServiceName` exist in the same view.
- **Cross-view:** Accounts.

**M-26 · Copy · minor**
- **What's wrong:**
  - The "Sync vs one-time transfer" text promises recurring migration; `sync_scheduler` only syncs libraries.
  - Service→Service copy talks only about saved tracks.
  - The audit card claims it verified credentials.
- **Fix:** reword to match the code, or track recurring migration as a feature.

**M-27 · Defaults · minor**
- **What's wrong:** the wizard and Service→Service default `skip_unmatched=false` (no match shows as red Failed); multi-source defaults to true (Skipped).
- **Fix:** one default.

**M-28 · History at scale · minor**
- **What's wrong:** only the last 50 jobs are reachable. Details renders every item without virtualization.
- **Fix:** backend pagination; virtualized lists.

**M-29 · Misc · minor**
- **What's wrong:**
  - Database check errors go only to the console.
  - The result banner can't be dismissed.
  - The Recent dropdown has no outside click or Esc.
  - Toasts say "Template" where the UI says "Preset".
  - Editing a preset can't rename it; saving under a new name duplicates it.

**M-31 · Multi-source manifest · minor**
- **What's wrong:** counts come from each service's active account and ignore the checked accounts and content.
- **Fix:** per-account counts (`account_import_counts`) filtered by content.

**M-30 · Design system · polish**
- Custom chips instead of FilterBar.
- `view-tabs` instead of the standard container.
- Three hand-made progress bars.
- Native selects and checkboxes; custom buttons in the transfer panel.
- No SkeletonRows while history or presets load.
- Fixed `p-8` ignores density; rows aren't 38 px; `text-[10px]` below the type scale.
- A leftover "Stage 1 · Multi-Source…" title with no Stage 2.
- Header actions differ from Stitch 07.

**Migrate: checked and fine.**
- No Spanish in UI strings.
- PageHeader title matches the sidebar.
- In-app confirm used for delete and undo.
- Capability matrix is data-driven: Qobuz/Tidal all four collections; Spotify no playlists; Deezer, SoundCloud and Apple tracks only.
- Same-service runs need two distinct accounts.
- No double start in the wizard.
- Cancel targets the running job.
- Durable snapshot and automatic resume exist.
- Undo skips items that existed before.
- Migration 0154 seed cleanup is correct.

**Not checked:** runtime rendering; Rust compile and tests; whether the summary track count and the paged-preview count agree (different queries, suspected mismatch); provider behavior for tokens that expire mid-run.
