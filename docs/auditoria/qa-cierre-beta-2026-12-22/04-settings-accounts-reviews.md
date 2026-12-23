# Audit 4 of 5: Settings, Accounts, Reviews, Duplicates, onboarding and themes

Branch audited: head of draft PR #938 (`claude/beta-close-fixes`, commit 9c37818), not only main. Report only: no code was changed, no PR opened, nothing pushed.

**How it was checked.** Everything below comes from reading the UI code and the Rust commands behind it, plus a contrast calculation on the real theme tokens. Nothing was run: the Rust backend can't compile here, and the UI tests need the project's npm dependencies installed, which waits for your yes. Findings marked "likely" need a check in the running app; each says how to confirm it.

**Ids.** Each finding has a global id (S-01…) and an area id in brackets: S-SET Settings, S-ACC Accounts and service modals, S-REV Reviews, S-DUP Duplicates, S-ONB onboarding, S-THM themes. Area ids are used for cross-references inside the text.

## Totals

82 unique findings: **2 blocker, 30 major, 39 minor, 11 polish.**

| Area | Blocker | Major | Minor | Polish |
|---|---|---|---|---|
| Settings (S-SET) | 1 | 8 | 11 | 6 |
| Accounts and service modals (S-ACC) | 0 | 11 (+1 duplicate of S-SET-04) | 11 | 2 |
| Reviews (S-REV) | 0 | 4 | 5 | 1 |
| Duplicates (S-DUP) | 1 | 4 | 5 | 1 |
| Onboarding (S-ONB) | 0 | 2 | 3 | 1 |
| Themes (S-THM) | 0 | 1 | 4 | 0 |

## Top 5

1. **S-SET-01 (blocker):** the Advanced tab never loads stored values, so any change there writes factory values over retries, delay, log level, log to file and the hidden SB02 fields.
2. **S-DUP-01 (blocker):** Dashboard "Auto-resolve duplicates" permanently deletes tracks matched across albums (singles folded into albums, against your matching rules), skips the merge record, renumbers album tracks and drops download records although the dialog says files are preserved.
3. **S-ACC-01 (major):** "Last synced" on Accounts is read as local time though it's stored in UTC, so at UTC-6 a fresh sync reads "Just now" for six hours and disagrees with Dashboard and the status bar.
4. **S-SET-05 (major):** automatic sync can't be turned on anywhere: no control writes `auto_sync_enabled`, and interval, sync on startup, metered and low-battery options have no controls.
5. **S-ACC-02 (major):** "Sync all" and "Sync all accounts" ignore each account's pause toggle and sync only one account per service, unlike the tray's "Sync All".

## Cross-view notes (ordering and shared causes)

- **Same bug from two screens:** S-SET-04 and S-ACC-06 are one issue ("Enable for downloads" deactivates the account). S-SET-15 and S-ACC-05 overlap (Settings › Services hides errors and uses the legacy login). S-ACC-04 (Settings' Remove uses a weaker delete path) belongs with them: fix Settings › Services as one piece by reusing the Accounts actions.
- **Numbers that disagree between screens:** last sync time (S-ACC-01: Accounts vs Dashboard/StatusBar), pending reviews (S-REV-03: Dashboard vs Reviews vs sidebar), duplicate counts (S-REV-02/S-REV-03: Dashboard counts title+artist including merged rows, Reviews counts clusters only, Duplicates shows proposals), favorites counters (S-ACC-13). Library caches not refreshed after merges (S-DUP-08) connects to audit 1 (Library).
- **Two duplicate engines:** Dashboard auto-resolve (S-DUP-01), proposal merges and manual cluster merges (S-DUP-03) move different data and only some are undoable; Reviews identity merges (S-REV-05/S-REV-06) can land on a hidden row. The pending side-by-side Duplicates redesign should sit on one merge path.
- **Errors swallowed:** Settings › Services (S-ACC-05), sync errors (S-ACC-09), failed loads shown as empty (S-SET-14, S-REV-04, S-DUP-04; same pattern as known #894). One shared error state with Copy full message fixes all of them.
- **Settings vs Accounts sync profile:** collection checkboxes with no reader (S-ACC-08) and missing auto-sync controls (S-SET-05) are the same gap in the sync scheduler.
- **Themes:** S-THM-01 to S-THM-05 affect every screen; S-THM-02 (test coverage) should go first so the token fixes stay fixed.
- **Fix-don't-remove:** every suggested fix implements the missing behaviour; nothing is proposed for removal.

Scope: `ui/src/views/SettingsView.vue`, `ui/src/views/settings/*.vue`, `ui/src/components/settings/*.vue`, their composables/api wrappers, and the Rust readers. Nothing was run (no node_modules, Rust doesn't build here). Every finding below is **verified by code reading** unless marked "likely".

Severity order: blocker → major → minor → polish.

---

### S-01 (S-SET-01) — Advanced — **blocker**
- **What's wrong:** The Advanced tab never loads stored values. `useAdvancedSettings()` is not a singleton (state is created per call), and `SettingsAdvanced` only loads when `log_level` is empty, but the fresh instance starts with `log_level: 'info'`. So the tab always shows factory values (Info, Log to File on, Retries 3, Delay 5). Changing any control sends the whole object, so the stored Retries, Delay, log level and log-to-file are silently overwritten with defaults, along with every hidden SB02 column.
- **Evidence:** `ui/src/composables/useAdvancedSettings.ts:9-43` (state inside the function), `:80-86` (updateField saves the full object); `ui/src/views/settings/SettingsAdvanced.vue:215-219` (`if (!advancedSettings.settings.log_level)` is never true); `SettingsView.vue:128,151,270` loads a *different* instance. Backend writes all 20 columns: `src-tauri/src/commands/dashboard.rs:252-292`, and applies them live through `network_settings::reload` (`:291`).
- **Suggested fix:** Make `useAdvancedSettings` a module-level singleton, as `useMetadataSettings` and `useDownloadSettings` are, or always call `loadSettings()` on mount and show a loading state until it finishes. Add a spec that mounts `SettingsAdvanced` with a stored `max_retries: 0` and checks the input.
- **Cross-view:** `useLyricsSettings` and `useGeneralSettings` use the same per-call pattern. They work today only because their tabs load on every mount.

### S-02 (S-SET-02) — General → Notifications × Application Behavior — **major** (setting does the opposite until General is opened again; a reboot in between applies the wrong value)
- **What's wrong:** The notification switches send a local `trayNotifications` copy that was read once at mount. That copy also carries `startOnBoot` and `closeToTray`. `update_tray_settings` applies both: it registers or removes the OS autostart entry and sets the close-to-tray flag. So "Start on system boot" ON, then toggling any notification, removes the autostart entry while the switch still shows ON (and the reverse when turning it OFF). At startup the backend only re-registers when the value is `true`; it never removes a stale entry.
- **Evidence:** `ui/src/views/settings/SettingsGeneral.vue:95-113` (stale ref spread into the payload), `:148-151` (loaded once); `ui/src/composables/useGeneralSettings.ts:152-165` (startup toggles refresh from `getTraySettings`, but never update this ref); `src-tauri/src/tray.rs:1075-1117` (sets close-to-tray and autostart from the payload), `:696-704` (startup only re-registers when true). The tray menu's own notifications toggle (`tray.rs:778-790`) is also overwritten by the stale copy.
- **Suggested fix:** In `setNotificationPreference`, read `getTraySettings()` fresh and change only the notification keys, or make `update_tray_settings` ignore the startup fields when the caller doesn't own them (for example a separate `update_notification_settings` command).
- **Cross-view:** Tray menu and App.vue's notification cache.

### S-03 (S-SET-03) — General → Notifications — **major**
- **What's wrong:** Three issues: (a) "Updates" has no reader. No Rust caller passes the `"updates"` category, the app has no updater, and the frontend cache ignores `notify_updates`, although `useToast.ts` says it maps to `backup`. (b) "Enable notifications" and "Errors" don't silence in-app popups: system, enrichment and backup errors are `critical` and skip `shouldPopup`, which has no master check. (c) Changes made in Settings never reach the in-app popup cache: `applyTrayPreferences` runs only once at startup, so "Sync completion" off keeps showing sync popups until restart. The section text promises "in-app and tray notifications".
- **Evidence:** `src-tauri/src/tray.rs:418-436` (the "updates" arm is never called; only `worker.rs:3672,3763,4047` call with "download"); `ui/src/composables/useToast.ts:17-28` (mapping comment), `:56-75` (sync sets only download and sync), `:85-88`, `:593`; `ui/src/App.vue:452-460` (only caller of `applyTrayPreferences`); `SettingsGeneral.vue:27-32`.
- **Suggested fix:** After a successful save, call `toast.applyTrayPreferences(...)` with all flags. Map `notify_updates` to the `backup` popup category, as the comment already says. Add the master `notificationsEnabled` and `notifyErrors` to `shouldPopup` (keep truly critical notices such as credentials). Grey out the category switches while the master switch is off.
- **Cross-view:** `useToast` and `useNotificationListener` serve every view.
- **ADR-0019 matrix:** this contradicts its claim that every visible setting has a reader.

### S-04 (S-SET-04) — Services & Priorities → service card "Enable for downloads" — **major**
- **What's wrong:** The checkbox does not turn downloads on or off. Unchecking it runs `toggle_account_active(false)` (`is_active = 0`), so the account stops being active app-wide. `get_service_statuses` then reports the service as not connected: the card flips to "Not Connected", Re-authenticate/Disconnect become "Connect", and sync/import stop for that account. For services that can't download (Apple Music) the checkbox always shows unchecked, but clicking it still calls `set_active_account`. Vue doesn't re-sync a checkbox whose bound value stays `false`, so the box can stay visually checked.
- **Evidence:** `ui/src/components/settings/ServiceCard.vue:49-58`, `:206-211`; `ui/src/views/settings/SettingsServices.vue:507-518` (`isServiceDownloadEnabled`), `:658-671` (`handleToggleEnabled`); `src-tauri/src/commands/accounts.rs:1662-1689`; `src-tauri/src/commands/service.rs:1374-1378` (status only joins `is_active = 1`).
- **Suggested fix:** Back the checkbox with a real per-service download flag that the worker/resolver reads, for example `services.download_enabled` or `service_preferences`, or exclusion from the priority list. Keep account activation on the account rows (it already has "Use this account"). Hide or disable the checkbox where `supports_download` is false, and say why.
- **Cross-view:** Accounts view (same accounts), Download Priority list.

### S-05 (S-SET-05) — Sync & Scheduling → Automatic Sync — **major**
- **What's wrong:** Automatic sync can't be turned on anywhere in the app. `sync_settings.auto_sync_enabled` defaults to `false`. No control writes it: the only writer, `saveGlobalSettings`, re-sends the value it loaded. The scheduler therefore always reports "Automatic sync is off", and "Pause/Resume automatic sync" only toggles a user pause on top. The interval, sync-on-startup, metered and low-battery fields have no controls either, yet the category description says "Auto-sync and intervals".
- **Evidence:** `src-tauri/src/settings_defaults.rs:251-265`; `src-tauri/src/sync_scheduler.rs:432-444`, `:697`; `ui/src/composables/useSyncSettings.ts:135-160`; `ui/src/views/settings/SettingsSync.vue:52-120` (the comment says the toggle "stays outside this view", but no view has it: a grep for `autoSyncEnabled` finds no UI writer); `SettingsView.vue:211`.
- **Suggested fix:** Add an "Automatic sync" switch, an interval (value + unit) and the existing booleans to this section, all saving through `saveGlobalSettings`. Show the scheduler's "off" state with a direct "Turn on" action.

### S-06 (S-SET-06) — Metadata & Tags → Enrich Existing Library — **major**
- **What's wrong:** "Current Selection" has no selection in Settings. It calls the backend with `mode=selection` and `track_ids=null`, which falls through to the catch-all branch and processes the **entire library**, the same as "Revalidate All". Enrichment failures go into `errorMessage`, which this tab never renders. When the preview is missing or fails, "Available Sources" shows a hard-coded `MusicBrainz, Qobuz, Spotify`. A failed job's status is still shown in green.
- **Evidence:** `ui/src/views/settings/SettingsMetadata.vue:316` (selection button), `:351` (fake fallback), `:415` (`text-ok` on any status), `:386` (`startEnrichment()` with no IDs); `ui/src/composables/useIncrementalEnrichment.ts:34-61`; `src-tauri/src/services/incremental_enrichment.rs:955-986` (`Selection` with `None` → `_` → all tracks).
- **Suggested fix:** Disable "Current Selection" with a hint, or pass the library's current selection (shared selection store). Render `enrichment.errorMessage`. Show "—" instead of invented sources. Colour the status by its value.

### S-07 (S-SET-07) — Metadata & Tags → Multi-value separator — **major**
- **What's wrong:** The tooltip says this is the separator "used when writing multi-value tags (multiple artists or genres) into audio files". No writer reads it: `tag_writer`, `enriched_file_tags` and the flac writer never reference it. Its only reader splits the **genre** of files on **local folder import** to pick a primary genre.
- **Evidence:** `ui/src/views/settings/SettingsMetadata.vue:62-83`; the only reader is `src-tauri/src/commands/library.rs:6848-6874`; a grep of `src-tauri/src`/`crates` finds no other use outside CRUD.
- **Suggested fix:** Make the tag writers (`services/tag_writer.rs`, `crates/syncify-flac-writer`) join multi-value ARTIST/GENRE fields with this separator, while keeping the import split. Then the copy is true for both directions.
- **Overlap:** related in spirit to #886 (metadata settings without effect); not the slider part.

### S-08 (S-SET-08) — Lyrics → Preferred language / Minimum sync level — **major**
- **What's wrong:** Three of the eight options collapse into others. "Match track language" and "Multi-language" are treated exactly like "Original language (any)": the engine's comment says neither can filter. "Syllable-level sync" maps to the same target as "Word-level sync".
- **Evidence:** options in `ui/src/composables/useLyricsSettings.ts:189-202`; `crates/syncify-lyrics-engine/src/client.rs:217-226`; `crates/syncify-lyrics-domain/src/selection.rs:51-57` (`"syllable" | "word" => Self::Word`).
- **Suggested fix:** Implement them. `match`: compare detected lyric language with the track's language (provider metadata or title heuristic, as `detect_language_heuristic` already does). `multi`: prefer payloads with translation lines. Add a Syllable level to `SyncLevel` that word-only results don't satisfy.

### S-09 (S-SET-09) — Backup & Restore → Import, then other tabs — **major**
- **What's wrong:** A restore rewrites every settings surface, but the singleton composables are not reloaded afterwards. Audio Quality reloads only when its list is empty, and Services reloads priorities only when they are empty. So within the same session these tabs show the **pre-restore** values. Reordering a priority then sends the stale order and overwrites the restored one (`reorder_service_priorities` gets the full list). The confirmation text lists "Tracks, albums, favorites, and playlists" but doesn't say that current settings will be replaced.
- **Evidence:** `ui/src/views/settings/SettingsBackup.vue:441-455` (no reload), `:81`; `ui/src/views/settings/SettingsQuality.vue:181-185`; `ui/src/views/settings/SettingsServices.vue:745-750`, `:695-713`; backend restores settings in `src-tauri/src/commands/backup.rs` (SB05, `:1688` reloads only `network_settings`).
- **Suggested fix:** After a successful import, run the same reload set as Reset to Defaults (`SettingsView.vue:172-180`) plus `syncSettings.loadSettings()`, theme/density `syncFromBackend()` and tray re-apply. Mention "your current settings will be replaced" in the confirmation.

### S-10 (S-SET-10) — Reset to Defaults / Backup coverage — **minor**
- **What's wrong:** "Reset all settings to their default values" and the backup's "settings" leave out several visible settings. Theme, density and dynamic cover are KV keys (`syncify.theme`, `syncify.density`, `syncify.dynamic_cover`); the Chameleon tint is in localStorage only; `composition_mode` and `notify_download_complete/sync_complete/errors/updates` are KV. None of them are in `SETTINGS_KV_KEYS`, so they are neither reset nor exported. Theme, density and dynamic cover also save with a direct `invokeCommand('save_setting')`, outside `trackSave`, so a failed save shows nothing in the header.
- **Evidence:** `src-tauri/src/settings_defaults.rs:198-245`, reset KV loop `:~640-655`; `ui/src/composables/useTheme.ts:140-172`; `ui/src/composables/useDensity.ts:146-161`; `ui/src/composables/useTint.ts:63-71`; `src-tauri/src/tray.rs:83-90`.
- **Suggested fix:** Add those keys to `SETTINGS_KV_KEYS` (composition can stay machine-local, but say so in the dialog). Persist tint in the KV. Route the three saves through `settingsApi.saveSetting` (tracked). After a reset, call `useTheme().syncFromBackend()` and `useDensity().syncFromBackend()`.

### S-11 (S-SET-11) — Folder Structure → Artist separator / Max path length — **minor**
- **What's wrong:** Both fields bind directly to the shared `folderSettings`. When validation fails, the invalid value stays in memory, and any other folder save persists it, bypassing validation. Examples: the "Replace spaces" select, the template autosave, or the fallback-action recovery path. The backend has no validation. Templates are protected against exactly this (see the comment at `SettingsDownloads.vue:426-428`); these two fields aren't. `max_path_length` uses plain `v-model` on a number input, so a string can be sent.
- **Evidence:** `ui/src/views/settings/SettingsDownloads.vue:162-199`, `:465-487`; `ui/src/composables/useDownloadSettings.ts:394-404`, `:618-628`; `src-tauri/src/commands/settings.rs:~640-655` (UPDATE without checks).
- **Suggested fix:** Edit local drafts and copy them into `folderSettings` only after they validate, as the templates do. Add server-side validation to `update_folder_settings` (non-empty separator, 64–1024 length).

### S-12 (S-SET-12) — Audio Quality → "Per-service quality presets" — **minor**
- **What's wrong:** "Apply to services" writes all six hard-coded services, including Apple Music (which can't download) and unconnected ones. It ignores each service's capability (AQ-05). The copy says "every connected service" and "Respects each service's capabilities". Because the upsert creates an `apple_music` row, a sixth "Apple Music" card appears under Quality Caps, and Reset doesn't remove it (non-catalog rows survive). Spotify can be set to Hi-Res, and its selector then offers Hi-Res because the persisted value is always added to the options. The confirm and toast show raw ids ("Apply the hires preset").
- **Evidence:** `ui/src/composables/useDownloadSettings.ts:447-500`; `ui/src/components/settings/QualityPresetSection.vue:117,139,181-191`; `ui/src/views/settings/SettingsQuality.vue:159-161`; `src-tauri/src/commands/settings.rs:482-547` (no filter, no capability check); seeds without apple_music in `settings_defaults.rs:72+`.
- **Suggested fix:** Iterate over the connected, download-capable services, and clamp each to `get_available_qualities_for_service`. Use display labels in the dialog.

### S-13 (S-SET-13) — Processing / Metadata / Lyrics / Advanced → save concurrency (likely)
- **Severity:** minor.
- **What's wrong:** Every change saves the whole object, with no serialisation and no "latest wins" guard. The ReplayGain target-loudness, playback-target and crossfade sliders save on every `input` event, with no debounce, so dragging floods IPC with full-row writes. Each reply runs `Object.assign` into the live state, so an older reply arriving late can likely snap a slider or switch back. Which write lands last in SQLite isn't guaranteed. Dragging the crossfade slider to 0 unmounts the slider mid-drag (`v-if="crossfadeSeconds > 0"`).
- **Evidence:** `ui/src/views/settings/SettingsProcessing.vue:105,162,303,316,391-394`; `ui/src/composables/useDownloadSettings.ts:645-654`; `ui/src/composables/useMetadataSettings.ts:64-97`; `ui/src/composables/useLyricsSettings.ts:153-163`.
- **Confirm by:** a vitest with two deferred `invoke` promises resolved in reverse order.
- **Suggested fix:** Debounce slider saves (as `saveDebounced` already does for the weights), commit on `change`, and keep a request counter so stale replies are ignored. Keep the crossfade slider mounted while dragging.

### S-14 (S-SET-14) — Several tabs → failed save/load leaves wrong values on screen — **minor**
- **What's wrong:** Many controls change local state first and don't revert when the save fails: Metadata toggles, Lyrics config, per-service sync checkboxes (`v-model`), the global ceiling select, and the Processing toggles. The header shows the error, but the control keeps showing a value that was never stored. When loading fails, tabs render the composable's placeholder defaults with no error state; for example Metadata shows `enable_lastfm: true` even if the stored value is false.
- **Evidence:** `SettingsMetadata.vue:18-170` (`toggle; saveSettings()`); `useLyricsSettings.ts:153-174`; `SettingsSync.vue:17-25`; `SettingsQuality.vue:193-199`; `SettingsProcessing.vue:376-394`; load paths `useMetadataSettings.ts:45-59`, `useSyncSettings.ts:126-131`.
- **Suggested fix:** Use the pattern `toggleStartupPreference` / `setCrossfadeSeconds` already use (keep the previous value, revert in `catch`). Render the shared `ErrorMessage`/`EmptyState` when `error` is set.
- **Cross-view:** shared error/empty components from #908.

### S-15 (S-SET-15) — Services & Priorities → account actions — **minor**
- **What's wrong:** Disconnect, Remove account, Use this account and Enable fail with only `console.error`: no toast, and these API calls aren't `trackSave`d, so the header stays silent. Turning auto-import on for a service without a `service_preferences` row only stores a local override that is lost on reload. Cancelling a login opens the "Add Service" modal (any outcome other than `completed` does). `handleDisconnect` skips its confirmation whenever `process.env.VITEST` is set (test-only branch in production code).
- **Evidence:** `ui/src/views/settings/SettingsServices.vue:576-588`, `:590-614` (VITEST branch `:597`), `:616-637`, `:674-688`.
- **Suggested fix:** Show `toast.error(...)` with the message (or wrap the calls in `trackSave`). Create the preference row through `updateServicePreference`, as a backend upsert. Treat `cancelled` as a no-op. Mock `confirm` in tests instead of branching.

### S-16 (S-SET-16) — Lyrics × Audio Processing × Folder Structure → lyrics file controls — **minor**
- **What's wrong:** Four controls in three tabs decide where lyrics go, with no stated precedence, and some combinations contradict each other:
  - Lyrics → Storage format (`lrc` / `embedded` / `database`)
  - Processing → "Embed lyrics in audio files"
  - Folder Structure → "Lyrics (.lrc)" sidecar
  - Folder Structure → "Skip the .lrc file when lyrics are embedded"

  For example, Storage "Database only" + Embed on, or Storage "LRC file" + ".lrc" off. The Embed tooltip says direct FLAC downloads embed lyrics regardless and that the switch only affects "conversions and batch jobs", but the worker reads `embed_lyrics` for every download.
- **Evidence:** `SettingsLyrics.vue:68-84`; `SettingsProcessing.vue:26-32`; `SettingsDownloads.vue:5-27`; readers `src-tauri/src/worker.rs:2574,2644,3304`, `src-tauri/src/download/qobuz.rs:2886-2891`, `worker.rs:2590-2607`.
- **Suggested fix:** Pick one owner (storage format) and make the other controls follow it, or show them as derived and read-only. Spell out precedence next to each control and fix the tooltip. This fits the pending category reorganisation; keep all four effects reachable.

### S-17 (S-SET-17) — Advanced → Logging, diagnostics and maintenance — **minor**
- **What's wrong:** Log level and Log to file are read only at startup (`main.rs` → `resolve_effective_log_config`), and nothing tells the user a restart is needed. "Batch Health Check" stores its report in `batchHealthReport`, which the template never renders, so the button appears to do nothing. Run Diagnostics, Vacuum and the Advanced reset put failures into `error`, which is never shown, and Vacuum shows no success either. "Delay" has no unit (seconds), and Sync has its own "Delay between downloads (ms)".
- **Evidence:** `src-tauri/src/services/logging.rs:473-509`, `src-tauri/src/db.rs:2110`; `ui/src/composables/useAdvancedSettings.ts:88-131`; `ui/src/views/settings/SettingsAdvanced.vue:43,63-81`.
- **Suggested fix:** Apply the log level at runtime (tracing-subscriber reload handle) or show a restart notice like Composition's. Render the batch report and `error`. Add a toast for vacuum. Label the field "Retry delay (s)".

### S-18 (S-SET-18) — Backup & Restore → import/export/reconcile — **minor**
- **What's wrong:**
  - Restore needs a typed absolute path: there is no file picker, though `@tauri-apps/plugin-dialog` is already used by PathSelector. The backend rejects paths outside "allowed user directories" without the UI saying which ones.
  - A checksum mismatch can't be overridden from the UI, although `importLibrary` accepts `ignoreChecksumError`.
  - Export sandbox errors are **Spanish** strings ("Acceso denegado…", "No se pudo crear el directorio…") that reach the toast as `Export failed: …`.
  - The persisted "Backup Exported Successfully" card has no date and stays forever.
  - Reconcile "Apply" with Mark Missing, Relink or Purge staging runs with one click; only Delete Record asks first, through an inline checkbox rather than the shared `ConfirmDialog`.
  - In Apply mode the actions header counts `plannedActions` but lists `executedActions`.
- **Evidence:** `ui/src/views/settings/SettingsBackup.vue:55-73,96-100,190-205,251-269,316-353,441-455`; `src-tauri/src/commands/backup.rs:198-333` (Spanish errors), `:363-377`; `ui/src/api/library.ts:1115-1116`.
- **Suggested fix:** Add "Browse…" with a `.json` filter, and list the allowed folders in the help text. Offer "Import anyway" on a checksum error after a confirm. Translate the backup.rs errors to English. Add a timestamp to the stored results. Route every Apply through `confirm()`.

### S-19 (S-SET-19) — SettingsView navigation and deep links — **minor**
- **What's wrong:**
  - After a group tab (for example "Media & Audio") is chosen, a deep link to `?tab=sync` sets the category but the filtered sidebar doesn't show it.
  - Because the view is KeepAlive'd and category clicks don't update the URL, opening the same `?tab=` again from the Command Palette doesn't switch back.
  - The palette's setting labels don't match the category names: "Settings → Storage", "→ Organization", "→ Accounts", and "Metadata templates", although Metadata has no templates.
  - The "Download settings" notification action goes to `/settings` with no tab.
- **Evidence:** `ui/src/views/SettingsView.vue:216-253`; `ui/src/components/CommandPalette.vue:364-369,672`; `ui/src/composables/useNotificationListener.ts:128`.
- **Suggested fix:** On a route change, reset the group to `all` (or the category's group). Write `activeCategory` back to the query with `router.replace`. Use the sidebar names in the palette. Add `query: { tab: 'folders' }` (or `'quality'`) to the notification action.
- **Cross-view:** "titles match sidebar" rule.

### S-20 (S-SET-20) — Appearance → Rendering composition — **minor**
- **What's wrong:** The "Restart Syncify to apply" notice compares the saved mode with the mode loaded at mount, not the running one. After leaving the category and coming back (the child remounts), the notice disappears even though no restart happened.
- **Evidence:** `ui/src/views/settings/SettingsComposition.vue:98-130`.
- **Suggested fix:** Expose the running mode from Rust (the startup decision is already made in `webkit_probe::policy`) and compare against it.

### S-21 (S-SET-21) — Shared DraggableItem (Download Priority, Lyrics sources) — **polish**
- **What's wrong:** No `dragleave` handler. Every row the dragged item passes over keeps its "drop target" ring, because `dragend` only clears the source row, and the rings stay until the tab remounts.
- **Evidence:** `ui/src/components/settings/DraggableItem.vue:12-15,89-101`.
- **Suggested fix:** Clear `isDropTarget` on `dragleave`, and from the parent on `dragend`.
- **Cross-view:** any list that uses DraggableItem.

### S-22 (S-SET-22) — Metadata & Tags → extra indicators and session-only controls — **polish**
- **What's wrong:** The scoring card has its own "Saving… / Changes saved" label. It shows "Changes saved" even before any change and after a failed save, which breaks the #782 rule of a single save indicator. The BPM section's "Only analyze missing BPM", "Force re-analyze existing" and "Confidence Threshold" look exactly like the auto-saved settings but are session-only, and they reset on remount. The two switches can both be on, which contradicts itself.
- **Evidence:** `SettingsMetadata.vue:199-207`, `:535-556`.
- **Suggested fix:** Drop the local label and rely on the header. Either persist the BPM parameters (KV) or style them as run options next to the "Analyze" button. Make the two BPM switches a single three-way choice.

### S-23 (S-SET-23) — Several tabs → internal codes and raw identifiers visible — **polish**
- **What's wrong:**
  - Internal ticket codes and jargon are shown to users: "S152A Safety Gate", "DryRun", "Local & Streaming Parity (SC-03)", "(SC-03)" in the score text, "Internal Audit", "Symfonium Parity".
  - Raw ids appear: enrichment statuses (`skipped_precedence`), reconcile `actionType`, quality `inherit`/`hires` in badges and dialogs, and scheduler rows "apple_music · account 12".
- **Evidence:** `SettingsBackup.vue:155,186-205`; `SettingsMetadata.vue:132,187,214,427-429,527`; `SettingsQuality.vue:76`; `QualityPresetSection.vue:183,190`; `SettingsSync.vue:99-101`.
- **Suggested fix:** Replace these with user-facing labels.

### S-24 (S-SET-24) — Design system, density and a11y — **polish**
- **What's wrong:**
  - Only the outer panel uses density utilities (`fluid-panel-pad`, `fluid-gap`); every tab uses fixed `p-4/p-5/p-6`, `space-y-8` and `h-9` nav rows, so Compact barely changes Settings.
  - Loading states come in three styles: SkeletonRows, a material-symbol spinner and a border spinner.
  - The tooltips in SliderInput, the multi-value separator and ReplayGain open on hover only (the "?" can't take focus); BaseToggle got keyboard focus in AJ-751, these didn't.
  - PathSelector's reset button is icon-only with `title` but no `aria-label`, and an invalid path repeats the same message twice (top right and below).
  - The folder preview joins the root with `\` and the rest with `/` (`Music\Queen/…` on Linux).
  - The density switch in Appearance is a hand-made group instead of `SegmentedTabs`.
- **Evidence:** `SettingsView.vue:48,72`; `components/settings/PathSelector.vue:5-12,43-52,55-59`; `views/settings/SliderInput.vue:7-21`; `SettingsMetadata.vue:65-71`; `SettingsProcessing.vue:63-70,89-96`; `SettingsDownloads.vue:142`; `SettingsAppearance.vue:18-40`.
- **Suggested fix:** Use `fluid-card-pad` and `row-height` in the tab cards, use SkeletonRows everywhere, reuse BaseToggle's focusable tooltip, add the `aria-label`, use the OS separator in the preview, and use `SegmentedTabs`.
- **Cross-view:** tokens.css and shared components.

### S-25 (S-SET-25) — Copy that doesn't match behaviour — **polish**
- **What's wrong:**
  - The ReplayGain tooltip says "The EBU R128 standard value is -18 or -14 LUFS". EBU R128 is −23 LUFS; −18 is the ReplayGain 2.0 reference and −14 is a streaming norm.
  - The "Audio Processing" description says "Normalization and transcoding", but transcoding is hidden (SB02-H2).
  - "Enable Last.fm tags (requires Last.fm API key)": the key can only be set in the Metadata view, and Settings shows no key status or link.
  - The same tier has three labels: "24-bit / up to 192kHz" (global), "24-bit/96kHz+" (per service), "24-bit / 96kHz+" (preset).
- **Evidence:** `SettingsProcessing.vue:94`; `SettingsView.vue:209`; `SettingsMetadata.vue:20-26` vs `ui/src/views/MetadataView.vue:334-350`; `SettingsQuality.vue:24,131`; `QualityPresetSection.vue:131`.
- **Suggested fix:** Correct the copy, or remove the word "transcoding" from the description until it ships. Show the Last.fm key status (and an input) next to the toggle.

### S-26 (S-SET-26) — SettingsView load path — **polish**
- **What's wrong:** All tabs stay behind the skeleton until five loads **and** `run_health_check` finish. `healthStatus` is stored but never used, so the health check only adds latency. `lyricsSettings` and `advancedSettings` load into instances no child reads (see S-SET-01).
- **Evidence:** `SettingsView.vue:155-159,263-281`.
- **Suggested fix:** Drop the unused health check (or use it), and let each tab gate on its own composable.

---

## ADR-0019 / `docs/auditoria/matriz-ajustes.md` claim check
The claim "every visible setting has a reader" does **not** hold in the current tree:
- No reader: "Updates" notifications (S-SET-03).
- Reader with a different effect than the label: Multi-value separator (S-SET-07); "Match track language", "Multi-language" and "Syllable-level" (S-SET-08); "Enable for downloads" (S-SET-04).
- Reader but no writer: `auto_sync_enabled` (S-SET-05).
- Reader only at restart, with no notice: log level and log to file (S-SET-17).
- No hidden SB02-H* setting is visible in the UI: transcode, artwork_max_size, db_location, cache, proxy, timeouts, debug, acoustid and acoustic matching are all absent from the templates. Their DB values are rewritten with defaults by S-SET-01 whenever Advanced saves.
- The metadata weight sliders overlap #886 and PMS-02 and are not re-reported here.

## Test gaps (ui/src/__tests__)
- No spec mounts `SettingsAdvanced` (it would have caught S-SET-01), `SettingsAppearance`, `SettingsMetadata` persistence (only BPM-on-download is covered, in SettingsRehomedSections), or the backup import/export flow (`SettingsBackup.spec.ts` has 1 test, a legacy-result render).
- `SettingsGeneralTruthful.spec.ts` checks that notifications don't *save* startup keys, but not the stale `startOnBoot`/`closeToTray` in the payload (S-SET-02).
- Nothing covers a reload after import, the Services enable checkbox semantics, enrichment "Current Selection", slider save ordering, or deep-link re-navigation.

## Checked and OK
- PageHeader with group tabs inside the header card, and one save indicator in the header via `trackSave`. The reset uses the unified `confirm()`.
- Appearance only renders in its own category (464de2e).
- Defaults match `settings_defaults.rs` for sync, folder, audio processing, lyrics config, advanced, metadata, tray and ArtifactPolicy sidecars.
- Ranges match the backend: retries 0–10 and delay ≤60 s (`network_settings.rs:15-16`); concurrency 1–10; rate-limit 0–5000 ms (read each loop, `worker.rs:4373-4383`); global ceiling validated (`settings.rs:~2506`).
- These have real readers: close/start-minimized/start-on-boot, notifications enabled/download/errors (worker), per-service sync flags (`sync/profile.rs`), the `write_*` tag flags (`services/tag_writer.rs`), `write_enriched_tags_*`, preserve/overwrite tags, `enable_musicbrainz`/`enable_lastfm`, embed lyrics/artwork, ReplayGain mode/target (`download_replaygain.rs`), playback gain/EQ/crossfade, all `dl_generate_*`/`dl_skip_*`/`dl_embed_animated_cover`, templates/separator/spaces/max path (`layout.rs`), fallback action, global/per-service quality, lyrics storage format, auto-fetch, retry/frequency, Tidal native, max_retries/retry_delay (live reload).
- The download directory is validated client- and server-side (exists, is a directory, writable, drive mounted), with a reset to default. The staging path is derived and read-only.
- Templates: validation, an unknown-variable warning, debounced autosave, a flush on unmount, and a preview that strips unknown placeholders. The renderer handles the extension.
- Lyrics credentials are masked, never echoed, have whitespace validation, and the probe waits for a pending save.
- Composition: radios disabled while saving, revert on error.
- No visible Spanish strings in the Settings Vue/TS UI; the only Spanish reaching the user comes from backup.rs errors (S-SET-18).
- Long account names and paths truncate in the service rows and the export path; the main panel scrolls instead of growing.

---

Branch `audit` (head of draft PR #938). Nothing was run. Every finding was **verified by code reading** unless it says "likely". Line numbers refer to the files on this branch.

---

### S-27 (S-ACC-01) · Accounts (service cards + account details) · major
**What's wrong:** "Last synced" is read in the wrong time zone. The backend stores `accounts.last_synced` as SQLite `CURRENT_TIMESTAMP` (UTC, `YYYY-MM-DD HH:MM:SS`). The card's `formatTimeAgo` passes it to `new Date()`, which treats it as local time. At UTC-6 a sync that just finished reads "Just now" for six hours and then runs six hours behind. The details modal sends the same string through `formatPauseRetry`, which also parses it as local time and then prints it with a "UTC" suffix, so the time is shifted by the offset and mislabeled. Likely extra problem: WebKit may reject the space-separated format, which would give "NaN days ago" on the card and hide the row in the modal.
**Evidence:** ui/src/composables/useAccountsStatus.ts:558, :581-591; ui/src/views/AccountsView.vue:209, :1352-1353, :2318-2323. Written by src-tauri/src/commands/service.rs:1698/1889/2492 and src-tauri/src/commands/accounts.rs:1438 (`CURRENT_TIMESTAMP`).
**Suggested fix:** Parse with the existing `parseSqliteUtc` (ui/src/utils/statusTelemetry.ts:46) in both places. Show a relative time on the card and a local absolute time in the modal.
**Cross-view:** Dashboard (`sqliteUtc`, DashboardView.vue:821-828) and StatusBar (`parseSqliteUtc`, StatusBar.vue:796-802) parse it as UTC, so the same sync shows a different "last sync" on Accounts.

### S-28 (S-ACC-02) · Accounts header "Sync all" + split-button item "Sync all accounts" · major
**What's wrong:**
- **Ignores the pause toggle.** `syncAllServices` calls `importFromService(s.id)` for every connected service. It skips the per-account "Participate in automatic sync and Sync All" toggle in the Sync profile, so a paused account still syncs.
- **Syncs one account per service, not all.** It syncs only the account `findAccountForService` returns, yet the menu label says "Sync all accounts".
- **Differs from the tray.** The tray's "Sync All Services" uses `active_participating_accounts`, which honours the toggle and drops invalid accounts.
- **Duplicated action.** The header "Sync all" and the menu item do the same thing under two names.

**Evidence:** AccountsView.vue:34-43, :501-503, :3548-3557; AccountSyncProfile.vue:50-55; src-tauri/src/tray.rs:831-860; src-tauri/src/sync/profile.rs:372-394.
**Suggested fix:** Add a backend "sync all participating accounts" command that reuses `tray::sync_all_services` (or call it from the UI), and use it for both buttons. Name the item for what it does ("Sync all participating accounts").
**Cross-view:** tray vs Accounts behave differently for the same label.

### S-29 (S-ACC-03) · Settings modal account row / account details / subscription warning: "Reconnect" · major
**What's wrong:** `reconnectAccount(acct)` ignores the account and runs the generic `connectServiceFromCard(serviceId)` login (`start_account_login`). If the user signs in as anyone else, or the provider returns a different identity, a new account is added and the account they meant to fix stays broken. A real per-account command exists (`reauthenticateAccount` → `reauthenticate_account`), but only the pause notice uses it. The service card's "Reconnect" and the modal's "Re-authenticate" also use the generic path (`reconnectService`).
**Evidence:** AccountsView.vue:933, :1413, :1475, :2348-2353 (generic); :1446, :2364-2395 (correct per-account path); :1105, :2898-2901.
**Suggested fix:** Send every per-account Reconnect through `reauthenticateAccount(account)`. Keep the generic login only for "Add account" and for the service-level button.

### S-30 (S-ACC-04) · Settings › Services "Remove account" · major
**What's wrong:**
- **Different backend path.** Settings calls `remove_account`, a plain `DELETE FROM accounts` that relies on FK cascade. Accounts uses `delete_account`, which first cancels in-flight downloads and running sync runs for that account, clears its queue rows and offers the "also delete audio" choice.
- **Work keeps running.** From Settings, queued or downloading items and a running sync run for the deleted account are not stopped.
- **Weaker confirmation.** The dialog is one generic sentence, and its wording ("delete … library") differs from Accounts' "Kept: canonical tracks…" dialog.

**Evidence:** ui/src/views/settings/SettingsServices.vue:624-638; src-tauri/src/commands/accounts.rs:576-632 vs :2461-2500 (+ perform_delete_account :2229+); AccountsView.vue:1293-1322.
**Suggested fix:** Make Settings call `deleteAccount(id, deleteAudio)` with the same consequences dialog (or open the Accounts dialog). Retire or route `remove_account` through `delete_account` so both entry points behave the same.
**Cross-view:** the same action is destructive in different ways depending on where it is clicked.

### S-31 (S-ACC-05) · Settings › Services (all account actions) and ServiceConnectionModal · major
**What's wrong:**
- **Errors only go to the console.** Disconnect, remove, activate, re-authenticate, the enable toggle and the preferred-account change all end in `console.error` with no toast, so a failure looks like nothing happened. This breaks the user rule on errors.
- **Wrong modal after a cancelled or failed login.** `handleConnect` and `handleReauth` then open `ServiceConnectionModal` ("Connect New Service").
- **That modal uses an old login path.** It calls the legacy `start_auth_and_save`, which runs the Python bridge. It skips the in-app webview login, the Spotify credentials pre-check (#597), the Tidal paste-URL panel and Cancel.
- **Spotify without credentials loops.** The login is reported as cancelled, then the legacy modal opens.

**Evidence:** SettingsServices.vue:563, :577-588, :609-613, :618-622, :633-637, :640-656, :660-669, :365-369 (preferred), :236-239; ServiceConnectionModal.vue:153-182; src-tauri/src/commands/auth.rs:977-1003.
**Suggested fix:** Show persistent error toasts with the message. Use `start_account_login` (the AccountsView flow) for "Add Service", or open the Accounts "Add New Service" modal. Don't open a modal after a user cancels.
**Cross-view:** Accounts and Settings connect accounts through two different backends.

### S-32 (S-ACC-06) · Settings › Services card "Enable for downloads" · major
**What's wrong:** Unticking it calls `toggleAccountActive(acct.id, false)`, which sets `is_active = 0` on the account. The account stops being the active one, so Accounts shows the service as "Not Connected", stats disappear from the card and Dashboard, and sync and downloads lose it. The label promises a downloads-only switch. On Apple Music (no downloads) the box always shows unticked, and ticking it only re-activates the account.
**Evidence:** components/settings/ServiceCard.vue:47-58; SettingsServices.vue:479-491, :658-669; src-tauri/src/commands/accounts.rs:1662-1689; service.rs:1349-1450 (`connected = active account exists`).
**Suggested fix:** Back the checkbox with a real per-service download-enable setting (or the download priority list) instead of `is_active`. Hide it for services with `supports_download = 0`.

### S-33 (S-ACC-07) · Accounts › Local Library tab · major
**What's wrong:** The folder list lives only in component memory, and the backend has no command to list scanned folders.
- **Scanned folders disappear.** Folders added through "Add Library Path" vanish when the user leaves the screen.
- **The one row that survives shows invented data.** It is the configured download path, and its "N Tracks" is `getLibraryStats().total_tracks`, the whole library across all services, not files in that folder. Its status is hard-coded "Healthy" and its last scan reads "Configured".
- **"Remove" doesn't persist.** It only splices the row, and the row comes back next visit. There is no confirmation.
- **Imported folders never appear.** A folder imported through "Import local library from a folder" is never added to the list.

**Evidence:** AccountsView.vue:3262-3282, :3430-3440, :3517-3525, :3369-3376; template :645-700.
**Suggested fix:** Persist library roots in the backend (table + list command) with real per-root counts and last-scan time, read them on mount, and make Remove delete the root after confirming. Register folders imported through `sync_local_library` as roots too.
**Cross-view:** the "Tracks" number equals Dashboard's total-tracks KPI, so it contradicts what the folder actually holds.

### S-34 (S-ACC-08) · Settings modal › Sync profile (AccountSyncProfile) · major
**What's wrong:** The "Collections" checkboxes (Favorites / Playlists / Albums / Artists) are saved, but no sync engine reads `profile.collections`. Only `enabled`, `interval_hours` and `mode` are used. The panel also shows stale internal text to users: "not available before beta" (shipping out of beta) and "Applied as coverage arrives (T07)…".
**Evidence:** AccountSyncProfile.vue:73, :103, :111-130; src-tauri/src/sync_scheduler.rs:727-731, src-tauri/src/sync/job.rs:261-263, src-tauri/src/commands/sync_run.rs:314-320 (no reader of `.collections`; grep finds none outside sync/profile.rs).
**Suggested fix:** Pass the effective profile collections into `perform_sync_service_with_emitter` preferences for scheduled and manual syncs. Reword the notes in plain user English without ticket ids. Decide whether the per-service "Import Preferences" or the per-account collections wins, and say so in both places.
**Cross-view:** two overlapping "what to import" settings (service-level Import Preferences tab vs account-level collections).

### S-35 (S-ACC-09) · Accounts sync error toasts · major
**What's wrong:**
- **Wrong advice for other services.** Any error string containing "400" shows "Apple Music: enable Sync Library…", even for Qobuz, Spotify or Tidal. The code's own comment warns that substrings like "401" appear in provider IDs.
- **Real cause thrown away.** Failed results become "Sync failed — check the service connection", and other errors become "Sync failed: something went wrong with X". The real error is discarded, so the persistent toast's "Copy full message" copies nothing useful (user rule).
- **Likely false success.** A result with `success: false` and an empty `errors` array goes down the success path and shows "Synced 0 items" (`success = sync_outcome != "failed"` in service.rs:9079).

**Evidence:** AccountsView.vue:3006-3030, :3119-3150; src-tauri/src/commands/service.rs:9079.
**Suggested fix:** Classify by structured fields (service + error code or prefix), not substrings, and only show the Apple hint when the service is Apple Music. Pass the redacted message (`safeAuthError`) as the toast description so it can be copied. Treat `!success` as failure whether or not errors are present.

### S-36 (S-ACC-10) · Service settings modal › Import Preferences · major
**What's wrong:** If `getServiceImportPreferences` fails, the error only reaches the console and the form keeps its defaults (everything on), so the user sees preferences that aren't theirs. Pressing "Save Changes" then overwrites the stored preferences with those defaults. The Save/Cancel footer also shows on the "Account" tab, where it still saves import preferences.
**Evidence:** AccountsView.vue:3289-3336 (catch at 3332-3333), footer :1189-1202.
**Suggested fix:** On a load failure, show an inline error with Retry and disable Save. Show the footer only on the Import Preferences tab.

### S-37 (S-ACC-11) · Service settings modal: "Add another account" / row "Reconnect" (Tidal and any login) · major
**What's wrong:** These buttons start a login but leave the settings modal open. The Tidal paste-the-final-address panel (`TidalLoginPanel`) and the login "Cancel" button exist only inside the service card, under the modal backdrop. For Tidal the user can't finish (paste the URL) or cancel until they close the modal, and nothing tells them to. "Re-authenticate" closes the modal; these two don't.
**Evidence:** AccountsView.vue:1092-1100, :933, :416-433 (panel and Cancel live in the card); `connectServiceFromCard` :2567+.
**Suggested fix:** Show the active-login panel (Tidal panel + Cancel) inside the modal while a login runs from it, or close the modal and scroll to the card's panel.

### S-38 (S-ACC-12) · Remove account / Re-sync while that account is syncing · major (likely)
**What's wrong:** `confirmDeleteAccount` checks only `isAccountBusy` (other account actions), not a running sync. Backend `delete_account` cancels only persisted `sync_runs` (the Qobuz favorites path) and never checks `SyncWriterLock` or the scheduler turn. An orchestrated `sync_service` for that account can keep writing `library_entries`/playlists for a deleted `account_id` (FK errors or orphan rows). `resyncAccount` guards with `syncingServices` on the client only, and `reset_account_sync_data` has no lock check either. Confirm by deleting an account mid `sync_service` and checking `library_entries` for that id, or the sync's error log.
**Evidence:** AccountsView.vue:2773-2800, :2806-2833; src-tauri/src/commands/accounts.rs:2461-2486, :2229-2300; service.rs:8618 (`SyncWriterLock::acquire` used by sync only).
**Suggested fix:** In `delete_account`/`reset_account_sync_data`, take the account's sync writer lock (or ask the scheduler to cancel and wait) before deleting. In the UI, disable Remove/Re-sync while that service or account is syncing and say why.

### S-39 (S-ACC-13) · Service card counters / account details counters · minor
**What's wrong:** The numbers come from three sources:
- **Card totals.** "Total Imported", "Playlists" and "Favorites" are the **active** account's live counts.
- **"Reported favorites".** Printed under Total Imported, it sums the favorites snapshots of **all** accounts of the service. It turns "Not available" for everyone as soon as one account lacks a snapshot.
- **Details modal.** "Imported favorites" is the last run's snapshot `imported_total`, while the card's "Favorites" is a live `COUNT(is_liked)`. The two can disagree for the same account.

**Evidence:** useAccountsStatus.ts:518-538, :553-557; service.rs:1386-1421; AccountsView.vue:186-205, :1345-1351.
**Suggested fix:** Filter the card's reported total to the active account (`primaryAccountId`). Label the details line as "last scan" and show its time, or use the live count for both.
**Cross-view:** not #889 (that one is the Spotify album counter); this is the multi-account aggregation.

### S-40 (S-ACC-14) · Connected badge / status labels · minor
**What's wrong:**
- **"Connected" doesn't mean the token works.** It only means an active account row exists and no failure is recorded (`connected: account_id.is_some()`). Token validity and expiry are never checked.
- **The warning state is unreachable.** `useAccountsStatus` never produces `expiring`, so the "Session Expiring" badge, warning box and amber Reconnect button can never appear.
- **Labels differ by screen.** Settings says "Token Expired / Re-auth Required" where Accounts says "Reconnect Required" / "Reauth".

**Evidence:** service.rs:1430-1445; useAccountsStatus.ts:506-513; AccountsView.vue:171-175, :218-224, :396-408; SettingsServices.vue:449-452.
**Suggested fix:** Compute `expiring` from the stored token expiry (or `perform_get_service_auth_status`), or remove the dead branch's visuals and keep one wording ("Reconnect required") everywhere.

### S-41 (S-ACC-15) · Accounts: sync completion/failure events · minor
**What's wrong:**
- **Toasts and Activity rows multiply.** For every terminal sync the backend emits both `sync-complete` and `import-complete`. The view handles each: two Activity rows, a `payload.message` toast for each, and two `fetchData()` calls. `importFromService` then adds its own toast and its own "Synced service" row, so one manual sync can produce up to three success toasts and three Activity rows. Failures double up the same way: an `import-failed` row plus the catch row, and on auth errors a persistent `auth-session-expired` toast plus a "needs reauthentication" toast.
- **Failure rows lose the reason.** The `IMPORT_FAILED` row reads `payload.error`, but the payload carries `message`.
- **Buttons re-enable too early.** These events `delete syncingServices[service]` even while the view's own request is still queued behind a background sync, so Sync re-enables early (the backend queues, so no data loss).

**Evidence:** src-tauri/src/commands/progress.rs:14-50; AccountsView.vue:3589-3660, :3062-3110.
**Suggested fix:** Listen to one terminal event, drop its toast when the sync started from this view (match by service/account), read `message`, and clear `syncingServices` only when the pending manual call returns.

### S-42 (S-ACC-16) · Disconnect confirmations and labels · minor
**What's wrong:** The confirm and toasts show the raw service id and never name the account ("Disconnect the apple_music account?", "Added a new apple_music account"). With several accounts the user can't tell which one is affected. The card's "Disconnect", the selected panel's "Disconnect" and the modal's "Disconnect Service" all log out only the active account, though "Disconnect Service" reads as the whole service.
**Evidence:** AccountsView.vue:373, :512, :1107, :2656-2685, :2603-2611.
**Suggested fix:** Name the service and account label (`formatAccountLabel`) in the confirm and toast. Rename "Disconnect Service" to "Disconnect active account", or make it actually disconnect every account after a confirm listing them.

### S-43 (S-ACC-17) · Login result notice "Open account" · minor
**What's wrong:** "Open account" opens the service settings modal, but `openServiceSettings` always selects the "Import Preferences" tab, so the user doesn't land on the account they just added or reconnected. The account list is on the "Account" tab.
**Evidence:** AccountsView.vue:2061-2067, :3311-3314, :3306-3309.
**Suggested fix:** Accept a tab argument, open "Account" from this notice and highlight `resolution.accountId` (or open that account's details modal).

### S-44 (S-ACC-18) · Service card gear and key buttons · minor
**What's wrong:** The gear is the only way to reach Rename, Re-sync, Sync profile and Import Preferences. It is `opacity-0` until mouse hover, with no `focus-visible` reveal, so keyboard and touch users can't see it. It is also hidden whenever the service has accounts but none active (e.g. after logging out the only account), which cuts off those actions for existing accounts.
**Evidence:** AccountsView.vue:149-160.
**Suggested fix:** Keep the gear always visible (or add `focus-visible:opacity-100` / `group-focus-within:opacity-100`), and show it whenever `service.accounts.length > 0`.

### S-45 (S-ACC-19) · Accounts › Activity tab · minor
**What's wrong:** The log is in component memory, so it empties on every visit. Every row's time is the literal string "Just now" forever. The tab opens to a collapsed toggle, so the user clicks twice to see anything. The Service column mixes raw ids ("apple_music") with formatted names ("Qobuz").
**Evidence:** AccountsView.vue:3285-3286, every `time: 'Just now'` (e.g. 2924, 3021, 3594, 3613), :737-750.
**Suggested fix:** Store a timestamp and render it as relative time. Expand by default. Format the service name once. Either back the log with the existing notification/sync-run history or label it "This session".

### S-46 (S-ACC-20) · Error text language · minor
**What's wrong:** Redacted error messages shown in toasts and the Tidal panel replace URLs and secrets with Spanish placeholders ("[URL omitida]", "[credencial omitida]"). Screen text must be English.
**Evidence:** AccountsView.vue:2554-2555; TidalLoginPanel.vue:103-104.
**Suggested fix:** Use "[URL hidden]" / "[credential hidden]", ideally from one shared redaction helper.

### S-47 (S-ACC-21) · Per-account "Sync now" (Qobuz) · minor
**What's wrong:** On Qobuz the row's "Sync now" starts a persisted run that only imports favorites (`start_sync_run` rejects any other scope). It sits next to a "Sync…" select whose first option is "Whole account". Only the tooltip says favorites.
**Evidence:** AccountsView.vue:875-887, :892-908; src-tauri/src/commands/sync_run.rs:285-299.
**Suggested fix:** Label it "Sync favorites", or route "Sync now" to the whole-account scope and keep the run panel.

### S-48 (S-ACC-22) · Account details modal content · polish
**What's wrong:** The counts line shows raw internal values: completeness `no data` / `partial`, a bare `stale`, and `scannedAt` as a raw SQLite string or "no time". Disconnect and Remove are hidden for the active account here, though the card offers Disconnect for it.
**Evidence:** AccountsView.vue:1345-1351, :1490-1502.
**Suggested fix:** Map the values to readable text ("Complete", "Partial scan", "Last scanned 3h ago"). Show Disconnect and Remove for the active account too, with the same confirmations.

### S-49 (S-ACC-23) · Local Library path rows · minor
**What's wrong:** The folder path is `font-mono` with no truncate, wrap or `min-w-0`. A long path pushes the Rescan and Remove buttons out of the `overflow-hidden` list, where they get clipped.
**Evidence:** AccountsView.vue:655-685 (path at :664).
**Suggested fix:** Add `min-w-0 flex-1` to the text column and `truncate` (with a `title`) or `break-all` on the path, and keep the actions `shrink-0`.

### S-50 (S-ACC-24) · Visual details on cards and modals · polish
**What's wrong:** Several small visual and wording problems:
- **Wrong icon.** The idle card "Sync" button shows the `sync_disabled` icon (AccountsView.vue:360).
- **Internal id in a tooltip.** The Qobuz "Purchases" button's tooltip says "TASK-108: …", and the button uses warning colours for a normal action (:365-369).
- **Ad-hoc controls instead of design-system ones.** Account-row actions are hand-styled buttons and a native `<select>` (:869-947). "Disconnect Service" hand-builds a danger style instead of `btn--danger` (:1107).
- **Inconsistent badge and scrollbar.** The "Online" badge is always tone `ok`, even at 0/6 (:13-15). The scrollbar uses hard-coded `rgba(128,128,128,…)` (:3772-3778).
- **SpotifyApiConfigCard.** It draws its own bordered card inside BaseModal, a card in a card. "Clear credentials" has no confirmation (SpotifyApiConfigCard.vue:2-3, :146-154).
- **LocalLibrarySyncModal.** Its subtitle calls the folder "a first-class streaming service … and stream", which contradicts the screen's own "not another service" text. The report header always shows a success check, even when `success` is false. Errors appear under the label "Notices" (LocalLibrarySyncModal.vue:4, :61-66, :87-89).

**Suggested fix:** Swap in the matching design-system variants and token classes, use the `sync` icon, drop the ticket ids and fix the wording. Add a confirm to Clear credentials.

### S-51 (S-ACC-25) · Account labels across views · minor (likely)
**What's wrong:** `AccountsSummary` (Library › Albums) prints the raw `displayName` or "Unknown account". Accounts and Settings use `formatAccountLabel`, which rejects opaque ids and generic service names and falls back to "Identity not provided". The same account can therefore show under different names. Confirm by checking what `album.accounts[].displayName` carries for an account whose `display_name` is the generic service name.
**Evidence:** AccountsSummary.vue:15-21; useAccountsStatus.ts:135, :195-240.
**Suggested fix:** Build the label with `formatAccountLabel` (or have the backend send the resolved label).
**Cross-view:** Library Albums vs Accounts/Settings.

---

## Checked and found OK
- **Split button (a7f3e42):** primary → `importFromService(selected)`, menu → `syncAllServices`. Both halves are disabled while syncing, the menu closes on outside click and on Escape, and the listeners are removed on unmount. Wiring is correct; behaviour issues are in S-ACC-02.
- **Modal horizontal-scroll fix (8965c95):** BaseModal body is `overflow-x: hidden`, `overflow-wrap: anywhere`, with children capped at `max-width: 100%`. Account rows stack identity above wrapped actions. No horizontal scroll by construction; long emails and labels wrap or truncate.
- **Destructive actions have confirmations:** Disconnect (askConfirm), Re-sync from scratch (danger confirm), Remove (dedicated alertdialog with consequences and an opt-in audio checkbox, persistent while deleting). Double-click protection comes from `withAccountBusy` / `deletingAccount`.
- **Accounts login flow:** single login at a time (#662), Cancel while the window is open, recovery from missed events (`isAccountLoginActive` / recorded outcome), cleanup on unmount, Spotify credentials pre-check that tells a read failure apart from "not configured".
- **Tidal panel logic:** retries for the link, catches a late fallback offer, copy/open/finish, errors shown inline (only the language issue in S-ACC-20).
- **Card totals use the same active-account rule as the backend** (`is_active = 1 ORDER BY id DESC LIMIT 1`). Activation is exclusive (`activate_account_exclusive`), so sync and disconnect without an id target the right account.
- **The "X / Y Online" count** uses the same rule as Dashboard's providers KPI (connected and not invalid).
- **Error toasts** are persistent by default in useToast (duration 0). The view's problem is what it puts in them (S-ACC-09).
- **Spotify credentials card:** validation, masked secret, "leave empty to keep", select-text error banner.
- **AccountSyncProfile:** interval validation (1–720), error kept inside the form, unavailable modes disabled with a reason.
- **Scoped manual sync ("Sync…")** hides scopes the provider doesn't support (SoundCloud albums/artists, Apple artists), and the backend queues when the service is busy.
- **Empty state** for zero accounts is a proper EmptyState with the six connect cards below (the read-failure case is the known #894).
- **Design tokens:** no `text-white`, `gray-*` or hex classes in the in-scope templates. The only hard-coded colours are the scrollbar rgba and the unused `color` hex map in SettingsServices.

---

Branch `audit` (head of draft PR #938, commit 9c37818). Report only: nothing was run, built or edited. Every finding was verified by code reading. Items marked "likely" need the stated check in the running app.
Known issues left out: Duplicates redesign (#516/#517/#522), #805, #882, #890.

---

## A) Reviews inbox

### S-52 (S-REV-01): Only identity reviews can be resolved in the inbox, and "Resolve in …" never lands on the item
- View: Reviews (`/reviews`), Playlist conflicts / Duplicates / Metadata tabs
- Severity: major
- What's wrong: Three of the four review types show only a title and a "Resolve in X" button. That button opens the other screen at its default state. Playlists opens without the conflict dialog. Metadata opens without its reviews modal (the user then has to find a header icon). Duplicates opens at the top with no scroll to the cluster. The user has to find each item a second time, which goes against the "single inbox with type tabs" decision.
- Evidence: `ui/src/views/IdentityReviewsView.vue:64-68, 96-98` (push by route name only, no query). `ui/src/views/PlaylistView.vue:72, 436, 1066`: the dialog opens only from buttons, and nothing reads a query. `ui/src/views/MetadataView.vue:68, 1616, 1896`: the reviews modal opens only from the header button, and `onMounted` reads only `filter` and `trackId` (2043-2051). `ui/src/views/LibraryDuplicatesView.vue` reads no route query at all.
- Suggested fix: Bring the resolve actions into the inbox: the PlaylistConflictReviewsDialog rows and the metadata accept/keep row, both reusing their existing API calls. Until then, deep-link with a query (`/playlists?conflicts=1`, `/metadata?reviews=pending`, `/library/duplicates?cluster=ID`) and make each target open or scroll to it.
- Cross-view: Playlists, Metadata, Duplicates.
- Verified by code reading.

### S-53 (S-REV-02): The inbox leaves out the biggest duplicate queue and the migration review queue
- View: Reviews (All / Duplicates tabs)
- Severity: major
- What's wrong: The Duplicates tab counts and lists only ISRC/fingerprint clusters. The "Same recording, separate rows" merge proposals (identity and same_song rules), which are the main content of the Duplicates view, never appear in Reviews and are not in its pending badge. The migration "Review doubtful matches" queue (accept a destination or skip) is also a human review queue, and it is not in the inbox.
- Evidence: `IdentityReviewsView.vue:102-106, 123-131` (calls `getTrackDuplicateClusters` only). `LibraryDuplicatesView.vue:343, 373-431` (proposals come from `getTrackMergeProposals`). `ui/src/components/MigrationReviewPanel.vue:1-15`, mounted only in `MigrationView.vue`.
- Suggested fix: Add proposals to the Duplicates tab (count and rows) through a count-only backend call, and add a "Migration" tab fed by the migration review queue.
- Cross-view: Duplicates, Migrate.
- Verified by code reading.

### S-54 (S-REV-03): Three different "pending reviews" numbers, and the Dashboard button skips the inbox
- View: Dashboard KPI and "Review N" button vs the Reviews header badge vs the Duplicates header
- Severity: major
- What's wrong:
  - The Dashboard total is duplicates + identity + metadata. Its duplicate figure comes from `get_duplicate_stats`, a different definition: same title + primary artist over ALL tracks, including rows already folded by a merge, so it never goes down after merging in the Duplicates view. Playlist conflicts are left out.
  - The Reviews badge is identity + clusters + conflicts + metadata.
  - The Duplicates header shows clusters and proposals separately.
  - The Dashboard "Review N" button sends the user to `/library/duplicates` or `/metadata` whenever there are no identity reviews, which goes against "notices lead to Reviews".
  - The sidebar Reviews item has no count.
- Evidence: `ui/src/views/DashboardView.vue:790-795, 1125-1131, 1281, 1322-1328`. `src-tauri/src/commands/dashboard.rs:406-424` (no `not_merged_sql`, groups by `t.title, ta.artist_id`). `IdentityReviewsView.vue:71, 94, 318`. `ui/src/components/shell/navigation.ts:41` (no badge).
- Suggested fix: One backend `get_pending_review_counts` (per type, on the same definitions the inbox uses) read by Dashboard, the Reviews badge and a sidebar badge. Make the Dashboard button always go to `/reviews` with the right tab selected.
- Cross-view: Dashboard, Sidebar, Duplicates.
- Verified by code reading.

### S-55 (S-REV-04): A failing queue shows "nothing pending" in its own tab
- View: Reviews, per-tab empty state (the b2d4d01 behavior)
- Severity: minor
- What's wrong: Sources load independently, but if one fails while the others have items, that source's tab shows the success empty state. For example, the Identities tab says "Every imported track was linked unambiguously…" and the Duplicates tab says "Nothing pending in this queue". Only a small amber line below says some sources could not be read. There is no error and no Retry for that source.
- Evidence: `IdentityReviewsView.vue:84-92, 244-249, 376-389` (the full error shows only when identity fails AND every other queue is empty).
- Suggested fix: When `identityFailed` or `!queueSources[kind]` is true for the selected tab, show ErrorMessage with Retry for that source instead of EmptyState. In the All tab, list which sources failed.
- Verified by code reading.

### S-56 (S-REV-05): Merging a review into a candidate that was already folded in Duplicates hides the track (likely)
- View: Reviews → Identities → "Merge into selected track"
- Severity: major (likely). It merges into the wrong row: the track drops out of the library until the earlier merge is undone.
- What's wrong: Candidates are frozen evidence. A manual Duplicates merge (cluster path) does not move `track_identity_review_candidates`; only the identity-proposal path does. `resolve()` checks only that the candidate row exists, not that it is live. So merging the review into a candidate that is now a hidden folded row moves the provider item onto a row that `not_merged_sql` hides everywhere.
- Evidence: `src-tauri/src/services/track_duplicates.rs:160-215` (MOVED_TABLES, no candidates table). `src-tauri/src/services/track_duplicates_identity.rs:103` (candidates moved only by identity merges). `src-tauri/src/services/track_identity_review.rs:378-388, 455-470, 497-505` (no merge-status check). `track_duplicates.rs:53-58` (`not_merged_sql`).
- How to confirm: merge candidate A into B with "Merge manually…", then resolve a review that lists A by merging into A.
- Suggested fix: In `resolve()`, follow the applied-merge chain to the live target (or reject with a clear message). In `list_pending`, mark candidates that were folded ("merged into #B") and point the radio at B.
- Cross-view: Duplicates.
- Verified by code reading.

### S-57 (S-REV-06): Identity merge cannot be undone, unlike every Duplicates merge, and its confirm is a one-off
- View: Reviews → merge confirmation
- Severity: minor
- What's wrong: The identity merge hard-deletes the imported track and writes no merge record. The UI says "This cannot be undone from this view". The same kind of fold in Duplicates is recorded and undoable. The confirmation is a hand-built inline `role="alertdialog"` box, not the app's single confirm dialog or BaseModal.
- Evidence: `track_identity_review.rs:533-537` (`DELETE FROM tracks`). `IdentityReviewsView.vue:536-570` (inline confirm).
- Suggested fix: Run the merge through `track_duplicates` (the identity path with its record) so it appears in the Merge record with Undo, and use the shared ConfirmDialog.
- Cross-view: Duplicates merge record.
- Verified by code reading.

### S-58 (S-REV-07): Queue rows and the playlist membership conflict don't give enough to decide
- View: Reviews queue rows; PlaylistConflictReviewsDialog
- Severity: minor
- What's wrong:
  - Metadata rows read "genre · track #4812", an internal id with no track title or artist.
  - Conflict rows show the raw enum ("membership · Qobuz").
  - Duplicate rows show the first title and a count.
  - In the conflict dialog, a membership conflict shows only "120 tracks" vs "118 tracks", without which tracks were added or removed, so "Keep local" / "Use provider" is a blind choice.
- Evidence: `IdentityReviewsView.vue:115-141`. `ui/src/components/PlaylistConflictReviewsDialog.vue:99-108`.
- Suggested fix: Return track title and artist with metadata reviews, label the conflict kinds ("Track list differs", "Name differs"), and show the added and removed tracks for membership conflicts.
- Verified by code reading.

### S-59 (S-REV-08): Large queues load everything at once
- View: Reviews
- Severity: minor
- What's wrong: `list_track_identity_reviews` returns every pending review with every candidate, and the view renders them all. On top of that, the Reviews view loads the full duplicate-cluster payload (tracks, sources and accounts for every cluster) only to count it. There is no pagination or virtualization.
- Evidence: `track_identity_review.rs:241-345`. `IdentityReviewsView.vue:102-106, 397-427`. `src-tauri/src/commands/track_duplicates.rs:345-397` (load_some + get_duplicate_clusters).
- Suggested fix: Count-only commands for the badges, a paged identity list, and lazy-loaded clusters.
- Verified by code reading.

### S-60 (S-REV-09): Tidal repair "Export JSON plan" likely does nothing in the desktop app
- View: Metadata / Settings → Tidal Repair Review modal (outside the inbox)
- Severity: minor (likely)
- What's wrong: Export builds a Blob and clicks a temporary `<a download>`. A Tauri webview normally does not save blob downloads without a download handler, so the button likely fails silently. Errors only go to `console.error`.
- Evidence: `ui/src/components/TidalRepairReviewModal.vue:318-333`.
- How to confirm: press Export in the packaged app.
- Suggested fix: Use the dialog plugin's save dialog with an fs write, or a backend command, and show success or error.
- Verified by code reading.

### S-61 (S-REV-10): Smaller design flaws in Reviews
- View: Reviews
- Severity: polish
- What's wrong:
  - The tabs have `role="tab"` but no `aria-controls` or tabpanel and no arrow-key navigation.
  - The detail `<h2>` (title — artist) has no wrapping for very long unbroken names.
  - Row paddings are fixed (`px-4 py-3.5`), so Compact density doesn't tighten the list.
- Evidence: `IdentityReviewsView.vue:321-334, 439-441, 404`.
- Suggested fix: Add tabpanel wiring and arrow keys, `break-words` on the h2, and density tokens for row padding.
- Verified by code reading.

---

## B) Duplicates

### S-62 (S-DUP-01): Dashboard "Auto-resolve duplicates" deletes tracks irreversibly, outside the merge record, against the user's matching rules
- View: Dashboard header button "Auto-resolve duplicates" (also the "auto-resolve" option in LocalLibrarySyncModal). Same domain as Duplicates.
- Severity: blocker
- What's wrong:
  - **Irreversible deletes.** `auto_resolve_duplicates` hard-DELETEs the "loser" tracks. Nothing goes into `track_merges`, so nothing can be undone. The confirm says "cannot be undone".
  - **Against the #44 rules.** Its Level-3 pass pairs tracks across albums by primary artist + exact lowercased title + duration within ±2 s whenever ISRCs don't conflict. That folds single and album versions together and ignores the user's rules: keep both if single AND album track were saved, prefer the original album.
  - **Ignores existing merges.** Rows already folded by a Duplicates merge are not excluded (no `not_merged_sql`). A manual ISRC merge leaves the hidden source with the same ISRC as its visible target, so the next auto-resolve puts them back into one group and deletes one. If the hidden row "wins" (for example, it kept its own download), the visible track is deleted and vanishes from the library, and the merge record points at a deleted track.
  - **Rewrites track numbers.** It then renumbers `track_number` 1..n in every affected album. That overwrites real track numbers on albums that hold only some of their tracks (for example, favorite tracks), and those numbers later go into tags.
  - **Drops download rows.** It deletes the loser's `downloads` row when the winner already has one, while the dialog promises "Downloaded files are always preserved". The file stays on disk but the library stops tracking it.
- Evidence: `ui/src/views/DashboardView.vue:20-29, 1225-1245`. `ui/src/api/library.ts:598-603`. `src-tauri/src/commands/library.rs:3699-3704`, FUZZY_DUPLICATE_PAIRS_SQL at 3740-3780, 4214-4221 (download row deleted), 4364-4368 (`DELETE FROM tracks`), 4375-4377 (ISRC groups without the merged-row filter), 4582-4610 (renumbering).
- Suggested fix: Rewire the button (and the sync option) to the reversible pipeline. Either open Duplicates/Reviews with the proposals preselected, or apply `merge_identity_groups` for the rule-based groups only. Exclude folded rows, never renumber albums, and keep download rows. Don't remove the button; make it safe.
- Cross-view: Dashboard, Local library sync, Duplicates merge record, Library.
- Verified by code reading. The disappearing-track scenario is likely; confirm by manually merging an ISRC pair and then pressing Auto-resolve.

### S-63 (S-DUP-02): "Merge all" proposals can fail every time with a misleading "changed since the preview"
- View: Duplicates → "Same recording, separate rows" → "Merge all N…"
- Severity: major
- What's wrong: The backend documents that a row proposed by the identity rule can also appear in a same_song group, and the apply step rejects any batch where that overlap exists. The UI sends all proposals unfiltered, so whenever an overlap exists "Merge all" always fails with "the proposed merges changed since the preview; reload and review them again". Reloading returns the same groups. The list is also keyed by `proposal.keep.id`, which can repeat across the two rules (duplicate Vue keys).
- Evidence: `src-tauri/src/services/identity_duplicates.rs:269-271`. `src-tauri/src/services/track_duplicates.rs:566-597`. `src-tauri/src/commands/track_duplicates.rs:399-438` (proposals chained with no de-dup). `LibraryDuplicatesView.vue:392, 104-107, 398, 667`.
- Suggested fix: De-duplicate in `get_merge_proposals`: drop or trim same_song groups that touch rows already proposed by the identity rule. Key rows by rule + keep id. If an overlap remains, say which group conflicts instead of "changed since preview".
- Verified by code reading.

### S-64 (S-DUP-03): A manual (cluster) merge moves much less than a proposal merge
- View: Duplicates → cluster → "Merge manually…"
- Severity: major
- What's wrong: The two merge buttons on the same page carry different data.
  - "Merge manually…" moves only sources, library entries, memberships, playlist rows and the download.
  - The proposal merge also moves queued downloads and entitlements, play history, player queue, lyrics and lyric versions, appearances, pending metadata reviews and identity-review candidates. It also copies artists and credits and writes the identity ledger.
  - After a manual merge, plays, lyrics, queued downloads and pending reviews stay on the hidden row. A queued download of the hidden track likely still runs. Without the ledger, a provider item whose source row was absorbed may be re-imported as a new track on the next sync (likely).
  - The two confirm texts differ accordingly.
- Evidence: `track_duplicates.rs:160-215, 462-525` vs `track_duplicates_identity.rs:4-19, 24-110` and `track_duplicates.rs:601-612`. `LibraryDuplicatesView.vue:677-680` vs `715-718`.
- Suggested fix: Have `merge_tracks` use the same `identity::before_move` / IDENTITY_TABLES / `after_move` steps and the same undo, so every merge carries everything.
- Cross-view: Player queue, Lyrics, Downloads, Reviews (S-REV-05).
- Verified by code reading.

### S-65 (S-DUP-04): A load failure shows the error and "No duplicates" at the same time
- View: Duplicates, first load
- Severity: major
- What's wrong: `reload()` loads clusters, merges and proposals with `Promise.all`, so one failing command blanks all three. The template shows the error box independently of the empty state, so the user sees "Something went wrong" plus "No duplicates…" plus "No merges yet". That is wrong data, and there is no Retry button.
- Evidence: `LibraryDuplicatesView.vue:257-280, 354-356, 365-371, 605-607`.
- Suggested fix: Use `Promise.allSettled` with per-section errors, hide the empty states while an error is showing, and add Retry.
- Verified by code reading.

### S-66 (S-DUP-05): The manual-merge pickers can't tell the tracks apart
- View: Duplicates → cluster → "Merge source … into …"
- Severity: minor
- What's wrong: Both selects list only `track.title`. Inside a cluster the titles are usually identical, so the options read "Song / Song / Song" and the user can't tell which row is which before merging. This is new and separate from the known keeper-preselection redesign.
- Evidence: `LibraryDuplicatesView.vue:526-547`.
- Suggested fix: Label each option as title · album · quality · downloaded · #id.
- Verified by code reading.

### S-67 (S-DUP-06): Full acoustic fingerprints are printed raw
- View: Duplicates (Shared keys, track cell, diff table)
- Severity: minor
- What's wrong: `acoustid_fingerprint` stores the full fpcalc/Chromaprint string (thousands of characters, no spaces). It is shown three times per track. Shared keys and the diff table have no wrapping, which forces horizontal scrolling and very tall rows.
- Evidence: `LibraryDuplicatesView.vue:464, 496, 584-585`. Source: `src-tauri/src/services/enrichment.rs:4003, 1919-1925`.
- Suggested fix: Show a short hash or the first 12 characters with a copy button, and add `break-all` as a fallback.
- Verified by code reading.

### S-68 (S-DUP-07): The Merge record doesn't say what was merged
- View: Duplicates → Merge record
- Severity: minor
- What's wrong:
  - Each entry shows only "track 123 → track 456", the raw status ("applied"), and a raw SQLite UTC `createdAt` with no conversion to the user's time zone.
  - Reason labels are wrong: `isrc_fingerprint` shows as "ISRC", and same_song merges are stored as `identity` and shown as "Same recording".
  - The track table also prints the raw `downloadStatus` value.
- Evidence: `LibraryDuplicatesView.vue:84-87, 516, 617-630`. `track_duplicates.rs:603` (`"identity"` for both rules).
- Suggested fix: Include source and target title/artist/album in `TrackMerge`, map status, reason and download labels, store the rule (same_song) and show it, and format the time locally.
- Verified by code reading.

### S-69 (S-DUP-08): Library and other views keep showing merged or deleted rows (likely)
- View: Library (Tracks/Albums/Artists) after merging in Duplicates or Reviews
- Severity: major (likely)
- What's wrong: The track-merge APIs (apply proposals, manual merge, undo) and the identity-review resolve don't call `invalidateLibraryPages`. Album/artist dedup and metadata edits do. LibraryView is kept alive and reloads only when its cache is marked dirty, so folded or deleted tracks stay listed. After an identity merge the row no longer exists, so opening it can error.
- Evidence: `ui/src/api/trackDuplicates.ts:176-228` and `ui/src/api/trackIdentityReviews.ts` (no invalidation) vs `ui/src/api/libraryDedup.ts:131`, `ui/src/api/metadata.ts:208`. `ui/src/views/LibraryView.vue:2836-2846`.
- How to confirm: merge in Duplicates, then return to Library → Tracks.
- Suggested fix: Call `invalidateLibraryPages('library-action')` after these commands, and after Dashboard auto-resolve.
- Cross-view: Reviews, Library, Dashboard.
- Verified by code reading.

### S-70 (S-DUP-09): Large libraries render every cluster and the whole merge history at once
- View: Duplicates; LibraryCatalogDedup
- Severity: minor
- What's wrong:
  - Every cluster renders a full table and every proposal is listed.
  - The merge record lists every merge ever made, and `get_track_merges` returns each merge's before/after JSON items. There is no pagination or virtualization.
  - The album/artist section caps the visible list at 100, but "Merge all" applies groups the user never saw.
- Evidence: `LibraryDuplicatesView.vue:396-431, 435-592, 608-652`. `track_duplicates.rs:878-895`. `LibraryCatalogDedup.vue:23, 127-135, 164-166`.
- Suggested fix: Page or virtualize clusters, proposals and history, send items only on demand, and make "Merge all" ask for review of unseen groups (or show them).
- Verified by code reading.

### S-71 (S-DUP-10): Album/artist merges are irreversible, but the page implies merges can be undone
- View: Duplicates → Albums and artists → confirm
- Severity: minor
- What's wrong: The catalog dedup hard-deletes the folded album and artist rows and keeps no record. Its confirm dialog doesn't say this can't be undone, while the track sections on the same page say every merge can be undone from the Merge record.
- Evidence: `src-tauri/src/services/library_dedup.rs:958, 1075`. `LibraryCatalogDedup.vue:202-213`.
- Suggested fix: State "This cannot be undone" in the dialog, or record and undo like track merges. Also replace «» with English quotes (lines 165, 197).
- Verified by code reading.

### S-72 (S-DUP-11): The breadcrumb eyebrow doesn't match the sidebar group
- View: Duplicates (and the other Library tabs)
- Severity: polish
- What's wrong: The eyebrow reads "Library", but the sidebar group is "Collection". The rule is breadcrumbs = sidebar groups.
- Evidence: `LibraryDuplicatesView.vue:337`. `ui/src/components/shell/navigation.ts:36`.
- Suggested fix: Use "Collection" on all Library tab headers.
- Verified by code reading.

---

## C) Onboarding / first run

### S-73 (S-ONB-01): "Skip Setup" or Esc throws away everything already chosen and never asks
- View: OnboardingWizard steps 1, 3, 4 (and Esc on any step)
- Severity: major
- What's wrong: Skip (and Esc, when no login is pending) closes the wizard without saving anything. That includes the chosen download folder, the quality preset and the import options, even after a service was connected. It also marks onboarding as done, so the wizard never returns. One accidental Esc on step 4 loses the whole setup.
- Evidence: `ui/src/components/OnboardingWizard.vue:65, 120, 265, 353` (Skip buttons), `673-676` (`skipSetup`), `997-1004` (Esc → `skipSetup`), `1021-1040` (saving happens only in `completeSetup`). `ui/src/App.vue:427-437`.
- Suggested fix: When skipping from step 1 or later, save what was already chosen (or ask "Discard your choices?"). Make Esc go back one step, or confirm, instead of skipping the whole setup.
- Verified by code reading.

### S-74 (S-ONB-02): A URL import in step 4 runs before the step-1 folder is saved (likely)
- View: OnboardingWizard step 4 (no-service branch)
- Severity: major (likely)
- What's wrong: The folder picked in step 1 is written only by `completeSetup()`. "Import from URL" in step 4 queues downloads right away, so they go to the previous or default folder, not the one the user just picked.
- Evidence: `OnboardingWizard.vue:775-790` (`enqueueDownloads`), `805-818` (folder saved only in `persistOnboardingChoices`), `1021-1029`.
- How to confirm: pick a different folder in step 1, import a URL in step 4, and check where the file lands.
- Suggested fix: Save the folder when leaving step 1 (or right before any import).
- Verified by code reading.

### S-75 (S-ONB-03): Quitting midway or a failed account read leaves first run in a broken state
- View: App first-run decision
- Severity: minor
- What's wrong:
  - First run is decided by "0 accounts", not by the onboarding flag. If the user connects a service in step 2 and then quits, the wizard never shows again, and the folder, quality and import choices are never saved.
  - If `getAccounts` fails during startup, no wizard and no landing happen at all.
- Evidence: `App.vue:487-515`. `OnboardingWizard.vue:1021-1040`.
- Suggested fix: Show the wizard while the flag is missing even when accounts exist (resume at the first unfinished step), and save each step as it is left.
- Verified by code reading.

### S-76 (S-ONB-04): The wizard can't scroll in short windows
- View: OnboardingWizard
- Severity: minor
- What's wrong: The wizard is `fixed inset-0 … overflow-hidden` with vertically centered content, and the window has no minimum size. In a short window, steps 3–5 (four quality cards, the summary grid, the nav buttons) get clipped and Next/Start can become unreachable.
- Evidence: `OnboardingWizard.vue:10`. `src-tauri/tauri.conf.json:15-21` (no `minWidth`/`minHeight`).
- Suggested fix: Put `overflow-y-auto` on the wizard content (top-aligned when it doesn't fit), and/or set a window minimum size.
- Verified by code reading.

### S-77 (S-ONB-05): The local-folder path field does nothing
- View: OnboardingWizard step 4 (no service)
- Severity: minor
- What's wrong: A typed path is ignored. "Browse" always opens the OS dialog and only uses the text as the dialog's starting folder.
- Evidence: `OnboardingWizard.vue:305-319, 743-757`.
- Suggested fix: Add a Scan action that validates and scans the typed path, or make the field read-only and show the chosen path there.
- Verified by code reading.

### S-78 (S-ONB-06): Small onboarding and splash flaws
- View: SplashScreen; OnboardingWizard
- Severity: polish
- What's wrong:
  - The splash shows a hard-coded "v2.1.0", while the app is 0.6.6.
  - A service login error is truncated to one line, readable only on hover, with no way to copy it (the error rule is copyable and expandable text).
  - The final summary shows only the first connected service.
- Evidence: `ui/src/components/SplashScreen.vue:46` vs `tauri.conf.json:4`. `OnboardingWizard.vue:167, 530`.
- Suggested fix: Read the version from the app API, show errors as wrapping, selectable text with Copy, and list all connected services.
- Verified by code reading.

---

## Checked and found OK
- Reviews loads queues with `Promise.allSettled`, so one failing queue does not break the others (b2d4d01). The view also reloads after each resolution.
- Identity resolve: the backend rejects a review that is already closed or changed meanwhile (`status = 'pending'` guard plus rows_affected check). It rejects a target that isn't a frozen candidate, and refuses merge when the provider item is no longer linked or is linked to several tracks. The UI guards double clicks (`resolving`). Merge requires picking a candidate plus a confirm step.
- "They are different" / "Dismiss" don't come back on the next sync: new reviews are recorded only for provider items not yet linked (`enrichment.rs:2850-2885`), and the pending unique index prevents piling up duplicates.
- Duplicates actions call real commands that do what the labels say. The manual merge re-checks the same cluster inside the transaction. Proposal apply re-detects inside the transaction and refuses stale previews. Undo checks blockers first, is all-or-nothing, and the view shows the blockers. Busy flags guard double clicks, and the modals are BaseModal with `persistent` while busy.
- Catalog dedup re-reads the preview after a failure, and caps rendering at 100 rows.
- All modals in scope (Disambiguation, Tidal repair, MusicBrainz match, Playlist conflicts, User reports, Repair history, UUID revert) use BaseModal and the shared confirm. No hard-coded colors in the scope files, apart from scoped scrollbar rgba and the tour spotlight shadow. UI text is English.
- The onboarding login flow cancels a pending login on Esc and on unmount, serializes logins, and hides URLs/tokens in errors. Completion is not marked when saving settings fails (retry shown). The tour skips missing targets. The `data-tour` targets exist in the sidebar, status bar and header. `initEventListeners` is idempotent, so a splash retry doesn't double-register listeners.

---

## E) Themes: contrast and token coverage (S-THM)

Measured with a script that reads the real `ui/src/styles/main.css` tokens, composites translucent surfaces over `--bg-base`, and checks WCAG 2.1 ratios on every surface: `--bg-base`, `--bg-shell` (sidebar), `--surface-1`, `--surface-2`, `--surface-highest` (hover, chips, selected rows; `bg-highest` appears in 81 places). Chameleon was measured at 24 hues × 3 intensities. Text needs 4.5:1; icons, controls and field borders need 3:1. **Verified by computing the ratios from the code** (not by looking at the running app).

### S-79 (S-THM-01) · Syncify (default theme) · major
**What's wrong:** In the default theme, secondary text on the hover/selected surface fails AA: `--text-2` on `--surface-highest` is 4.04:1. The accent on that surface is 2.71:1, below the 3:1 a control needs. `--ok` (4.08:1) and `--error` (3.74:1) used as text there also fail. Every hovered row or chip that keeps `text-ink-2` drops below AA in the theme most users see.
**Evidence:** `ui/src/styles/main.css:81-112` (`--surface-highest: #334155`, `--text-2: #94a3b8`, `--accent: #8b74cf`); static chip `ui/src/components/DisambiguationRepairReviewModal.vue:237` (`bg-highest text-ink-2`); hover `ui/src/components/settings/ServiceCard.vue:87`, `ui/src/views/LyricsView.vue:403,449`.
**Suggested fix:** Raise `--text-2` (about #a3b1c6 reaches 4.5:1 on #334155) or darken `--surface-highest`, and nudge `--accent` for that surface; mirror the change in `utils/dynamicAccent.ts`.
**Cross-view:** every screen; same tokens everywhere.

### S-80 (S-THM-02) · Theme contrast test · minor
**What's wrong:** The contrast test only checks `--bg-base`, `--surface-1` and `--surface-2`, and only `--text-1`, `--text-2`, `--accent`, `--on-accent`. It never checks the sidebar background, the highest surface, status colors, `--accent-ink`, `--heart` or `--border-strong`, which is why S-THM-01, S-THM-03 to S-THM-05 pass CI.
**Evidence:** `ui/src/__tests__/helpers/themeTokens.ts:64-69`; `ui/src/__tests__/styles/themeContrast.spec.ts`.
**Suggested fix:** Add `--bg-shell` and `--surface-highest` to `resolveSurfaces`, and add cases for status tokens (4.5:1 as text), `--heart` and `--border-strong` (3:1).

### S-81 (S-THM-03) · Status colors as text (Riso, service themes, Syncify) · minor
**What's wrong:** Success and error text falls below 4.5:1 in several themes: Riso `--ok` 4.08:1 on the sidebar background; `--error` (#f87171, inherited) 4.33–4.39:1 on `--surface-2` in Spotify, Tidal, Qobuz and SoundCloud; Syncify as in S-THM-01. `text-ok`/`text-error` are used in 58 components, including error messages in Settings and Accounts.
**Evidence:** `main.css:180-212` (Riso `--ok: #0a7f4f`, `--bg-shell: #efe6d6`); `main.css:214-254` (service themes don't set `--error`, so they take Chameleon's `#f87171` from `main.css:61`).
**Suggested fix:** Give each service theme its own `--ok/--warn/--error/--info`, and darken Riso's `--ok` slightly (about #08703f).

### S-82 (S-THM-04) · Service themes inherit Chameleon tokens (heart follows the cover) · minor
**What's wrong:** The six service themes define only surfaces, text, accent and `--prog`. Everything else comes from the Chameleon block on `:root`: `--heart`, `--glow` and `--aura` are computed from `--tint-h`, which `useTint` updates from the playing cover. So in the Spotify or Tidal theme the favorite heart and the glow change color with each album, and the heart drops to about 4.1:1. They also inherit Chameleon's fonts and shadows. In Riso, the heart (#ff4f8b) is 2.52:1 on the sidebar background, below 3:1 for an icon.
**Evidence:** `main.css:26-75` (`--heart: oklch(0.7 … var(--tint-h))`), `main.css:214-254`; `ui/src/composables/useTint.ts:260`; `main.css:205` (Riso heart).
**Suggested fix:** Set `--heart`, `--glow`, `--aura` and status tokens in each service block (this fits the pending "real brand palettes" work); use a darker pink for Riso hearts on light surfaces.
**Cross-view:** favorite hearts in Library, album/artist pages and the player.

### S-83 (S-THM-05) · Field borders below 3:1 · minor
**What's wrong:** Text fields draw their outline with `--border-strong`, which is the only visible edge of the field. It reaches 3:1 in Syncify (3.00) and Ink (3.22) but not in Chameleon (down to 1.48:1), Console (1.55:1), Riso (2.00:1) or any service theme (2.3–2.8:1), so inputs in Settings, the Spotify API card and onboarding are hard to find (WCAG 1.4.11).
**Evidence:** `ui/src/styles/forms.css:77`; `main.css` `--border-strong` per theme.
**Suggested fix:** Use a field-specific token (for example `--border-field`) tuned to 3:1 per theme, or give fields a filled background that meets 3:1.

**Already tracked, measured for reference (#882):** `--text-3` fails 4.5:1 in every theme (Chameleon 2.52, Syncify 3.00, Ink 2.60, Console 2.48, Riso 3.68, services 3.7–4.2), and it's used in 304 places as `text-ink-3`.

**Checked and OK:** primary text and accent-button text pass in every theme and Chameleon hue; Ink, Console, Riso and service accents pass 3:1 on all five surfaces; all theme fonts (Inter, Geist, Space Grotesk) are bundled; switching themes is instant and the cover-based accent is recomputed in the same tick for the new theme (`useDynamicAccent.ts`, `flush: "sync"`), so a switch during an animation can't leave the old accent behind.

---

## Confirmation run (Dec 22, 22:30 UTC)

With your yes, I installed the UI's npm packages on the cloud machine and ran the tests on the PR #938 head (9c37818).

**Existing suite:** 235 test files, 1716 tests, all passing. None of the findings below is covered by a current test, which matches the test gaps noted under S-SET and S-THM-02.

**Targeted checks.** I wrote throwaway tests that mount the real components with a mocked backend, ran them, and deleted them. Nothing was committed and the working tree is clean. Rust-side findings can't be run here and stay "verified by code reading".

| Finding | Result | What the check showed |
|---|---|---|
| S-01 (S-SET-01) Advanced tab | **Reproduced** | With stored retries 7, log level debug, log to file off: the tab never called `get_advanced_settings`, showed retries 3, and changing the log level saved retries 3 and log to file on over the stored values. |
| S-02 (S-SET-02) Notifications undo Start on boot | **Reproduced** | Turning on "Start on system boot" sent `startOnBoot: true`. Toggling "Sync completion" right after sent `startOnBoot: false`, so the boot entry is removed again. |
| S-05 (S-SET-05) Automatic sync | **Confirmed by search** | No component writes `auto_sync_enabled`; only the API types and `useSyncSettings` pass the stored value through. |
| S-ACC-01 "Last synced" time zone | **Reproduced (logic)** | Same parsing as the card, run at America/Mexico_City: a sync stored at 22:00 UTC is read as 04:00 UTC the next day. The card shows "Just now" for the next six hours, and 5.5 hours later it still says "Just now". Checked in Node; the desktop WebView may also reject that date format (still "likely"). |
| S-DUP-04 Duplicates failed load | **Reproduced** | With only `get_track_merges` failing, the page shows the error, "No duplicates" and "No merges yet" at the same time. |
| S-REV-04 Reviews failed queue | **Reproduced, partly** | With the conflicts queue failing, the Playlist conflicts tab shows "No playlist conflicts · Nothing pending in this queue." A general line below says "Some review sources could not be read; their counts may be incomplete," but there's no error for that tab and no Retry. |
| S-THM-01 Syncify contrast | **Reproduced** | With the project's own contrast helper: on the highest surface, `--text-2` is 4.04:1, `--accent` 2.71:1, `--ok` 4.08:1, `--error` 3.74:1 (`--text-3` 3.00:1, known #882). |
| S-THM-03 to S-THM-05 | **Confirmed by calculation** | Same numbers as in the section above. |
| All other findings | Not run | Verified by code reading only. They need either the Rust backend (sync, merges, auto-resolve, accounts) or the running app. |
