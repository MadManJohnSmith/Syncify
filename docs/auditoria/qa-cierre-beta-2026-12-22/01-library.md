# Audit 1 of 5: Dashboard, Library (Tracks, Albums, Artists), Favorites, album and artist pages

Branch audited: `claude/beta-close-fixes` (draft PR #938) at 9c37818. Report only: no code was changed.

How it was checked:
- Four parallel reviews (Dashboard; Library Tracks; Albums, Artists and the two detail pages; Favorites). The top findings were then re-checked in code before writing this report.
- Ran: full UI suite `vitest run` (235 files, 1716 tests, all pass), `npm run lint` (0 errors, 7 warnings, under the cap of 13). Scratch specs (in /tmp, not committed) reproduced L-20, L-21, L-23, L-27, L-30, L-32, L-38, L-39, L-40, L-43, L-71, L-79, L-80.
- The Rust backend can't compile here, so every backend finding is from code reading. Each finding says which.
- Known items from PR #938 and the open issues (#896, #895, #840, #656, #626, #622, #884, #882, #883, #894, #885) are not repeated, only new aspects.

## Count by severity

| Severity | Dashboard | Tracks | Albums, Artists, detail pages | Favorites | Total |
|---|---|---|---|---|---|
| Blocker | 1 | 0 | 1 | 1 | 3 |
| Major | 7 | 9 | 9 | 10 | 35 |
| Minor | 10 | 8 | 13 | 14 | 45 |
| Polish | 1 | 1 | 2 | 1 | 5 |
| Total | 19 | 18 | 25 | 26 | 88 |

## Top 5

1. **L-01 (blocker):** Dashboard "Auto-resolve duplicates" uses the old merge engine. It deletes the losing track rows for good, and with them their library memberships and appearances (cascade), and can delete merge sources that Duplicates' undo needs. It has no undo.
2. **L-63 (blocker):** Spotify and Qobuz library sync marks every album with the same title as a favorite (`WHERE title = ? COLLATE NOCASE`). Saving one "Greatest Hits" favorites every "Greatest Hits", and "Download favorites" then downloads them.
3. **L-38 (blocker):** The heart on album and artist pages always starts as "Add to favorites". On an album that is already a favorite, one click removes it, and the heart still says "Add".
4. **Cross-view counts (C-1):** Tracks, downloaded, albums, artists, duplicates and pending reviews each show a different number on Dashboard, Library, Reviews and the detail pages, because each one uses a different definition.
5. **L-20 (major):** Library keyboard shortcuts keep working after you leave Library. Pressing F or D on Albums or another screen favorites or downloads the hidden Library selection.

## Cross-view congruence (needs the other audits' context)

- **C-1 Counts.** One definition per concept is missing:
  - Tracks: Dashboard counts all rows (L-05); Library counts live members.
  - Downloaded: Dashboard counts download rows, missing files included (L-05); Library requires the file to exist; the row badge checks the disk per page (L-31).
  - Albums: Dashboard (#896), Library Albums row (live members only), album page (all tracks, no membership or quarantine filter) and artist page card each count differently (L-41, L-42, L-48, L-74).
  - Duplicates: Dashboard uses title + artist grouping (L-02); Library and Reviews use clusters.
  - Pending reviews: Dashboard leaves out playlist conflicts (L-03).
  - Providers: Dashboard KPI vs status bar (L-11).
  - Suggested fix: one shared SQL predicate per concept (live track, downloaded, album track set, duplicate group, review item), used by every view. This touches Rust and the Dashboard contract test together with #896.
- **C-2 Favorites.** The favorite state is not one thing:
  - Detail pages don't load it (L-38).
  - Toggles are local only and come back after the next sync (L-65).
  - Removed-on-service favorites never leave (L-66).
  - Favorites shows merged and quarantined rows that Library hides (L-66, L-69).
  - The download job uses a third definition (L-72).
- **C-3 Service names.** The database stores lowercase names (`qobuz`); Library's context menu compares capitalised names, so service actions never show (L-23). Favorites shows raw lowercase text badges (L-67); Library shows logos.
- **C-4 Error and empty states.** Dashboard (L-07) and Library Tracks (L-36) don't use the shared ErrorMessage, so they have no Copy full message. Empty states mix up "empty library" and "filter with no results" in Albums, Artists (L-51) and Favorites (L-80), beyond #895.
- **C-5 Track rows.** Rows outside Library Tracks (album page, artist page, Favorites, grid and group views) lack double-click play, context menu, heart and explicit badge (L-34, L-47, L-49, L-64, L-85).
- **C-6 Playback.** Album, artist and Favorites album play give every track the album or artist name, not its own artist (L-57, L-81). They also don't skip unplayable tracks the way Library's "play from here" does (L-44).

## Dashboard

**L-01 · Auto-resolve duplicates · blocker** (code reading)
- **What's wrong:**
  - It calls `auto_resolve_duplicates_inner`, which deletes the loser track rows. It never moves `library_memberships` or `track_appearances`, and both cascade on delete, so the surviving track can drop out of Library.
  - It ignores `track_merges`, so it can delete merge sources and break Duplicates' undo.
  - When both tracks have a download, it deletes the loser's download row while the file stays on disk.
  - The winner is picked by "has ISRC" before "has a file" and before quality, against the dialog's "keeps the highest quality".
- **Evidence:**
  - `ui/src/views/DashboardView.vue:20-30, 1225-1246`
  - `src-tauri/src/commands/library.rs:3925-3972` (winner sort), `:4189-4330` (no memberships or appearances moved), `:4214-4221` (download row deleted), `:4364` (track row deleted)
  - `migrations/0112_library_memberships.sql:41` (cascade)
- **Fix:** Route it through the undoable `track_duplicates` engine (moves memberships, writes `track_merges`), and rank file and quality first.
- **Cross-view:** Duplicates view merges safely; the Dashboard doesn't.

**L-02 · "N dupes" / Review / Auto-resolve button · major** (code reading)
- **What's wrong:**
  - The count is exact title + primary artist (`dashboard.rs:406-425`). It counts explicit/clean pairs, live versions, every "Intro" and merged rows.
  - Library and Reviews use clusters.
  - The button can show forever and report "Resolved 0 groups".
- **Fix:** Use the same source as Library and Reviews.
- **Cross-view:** Library Duplicates chip, Reviews tab.

**L-03 · Pending reviews KPI · major** (code reading)
- **What's wrong:**
  - The total leaves out playlist conflicts, so it never matches Reviews "All (n)".
  - The click goes to `/library/duplicates` or `/metadata` instead of the single Reviews inbox (user decision).
- **Evidence:** `DashboardView.vue:790-795, 1124-1131, 1322-1328`.
- **Fix:** Count the same 4 sources as Reviews, and always open `/reviews` with the right tab.

**L-04 · Storage by format · major** (code reading)
- **What's wrong:**
  - Only lowercase `flac` and `mp3` are bucketed. ALAC/M4A, AAC, OGG, OPUS, WAV and `.FLAC` are missing, yet the segments are shown as 100%.
  - The total uses all files under the root (covers, .lrc), so the parts don't add up.
- **Evidence:** `src-tauri/src/commands/storage.rs:63-98`; `DashboardView.vue:844-863`.
- **Fix:** Case-insensitive buckets for every audio format, plus an "Art & Lyrics / Other" bucket.

**L-05 · Tracks KPI and "N downloaded · X%" · major** (code reading; new aspect beyond #896)
- **What's wrong:**
  - Tracks is `COUNT(*) FROM tracks`, which includes merged, quarantined and catalogue-only rows.
  - Downloaded is `COUNT(*) FROM downloads`, which includes missing files and orphan rows.
  - The correct merge-excluding count exists in `get_dashboard_stats` (`dashboard.rs:478-485`), but nothing calls it.
- **Fix:** Use Library's predicates.
- **Cross-view:** Library header and Downloaded chip.

**L-06 · Background refresh during downloads · major** (code reading)
- **What's wrong:** Every download progress event triggers a full refresh at least every 10 s. That re-picks "Random albums/artists" under the cursor and repeats the heavy reads: the full disk walk, the slow per-account counts (#622), the snapshot write and the duplicates GROUP BY.
- **Evidence:** `DashboardView.vue:1211-1223, 1257-1259, 1352-1379`.
- **Fix:** On a background refresh, update only the KPIs and the queue. Keep the random picks until Shuffle, and throttle the storage walk.

**L-07 · Error states · major** (code reading)
- **What's wrong:** The page, Listening, Providers and Discovery errors are custom blocks or plain `<p>`, with no Copy full message and no expand (user rule).
- **Evidence:** `DashboardView.vue:65-73, 310-314, 351-355, 486-490`.
- **Fix:** Use ErrorMessage.

**L-08 · Partial failures · major** (code reading)
- **What's wrong:**
  - Storage, queue or service-status failing blanks the whole page ("Failed to load dashboard").
  - Review sources that fail show "0" with the green all-clear icon.
  - `get_storage_stats` creates folders during a read.
- **Evidence:** `DashboardView.vue:1278-1284, 1124-1131`; `storage.rs:31-34`.
- **Fix:** Give each module its own error state with Retry, show "—" when a source failed, and don't create folders on read.

**L-09 · Download queue click · minor** (code reading)
- **What's wrong:** It opens `/downloads?filter=failed`, but Downloads (cached) reads the filter only on first mount, so from the second visit on it is ignored.
- **Evidence:** `DownloadsView.vue:2128-2154`.
- **Fix:** Apply `route.query.filter` in `onActivated` or a watch.

**L-10 · Providers account rows · minor** (code reading)
- **What's wrong:**
  - Inactive sibling accounts are labelled "Disabled", while Accounts shows them as enabled.
  - The header "N accounts" counts archived accounts.
- **Evidence:** `DashboardView.vue:900-911, 482`.
- **Fix:** Use "Inactive" for `!is_active`, and leave archived accounts out of the count.

**L-11 · Providers KPI vs status bar · minor** (code reading)
- **What's wrong:** The KPI reads one account per service (`service.rs:1375-1379`); the status bar counts expired accounts as online. The two disagree.
- **Fix:** Compute provider health from all accounts, with one rule for both.

**L-12 · Provider group counts · minor** (code reading)
- **What's wrong:** A service with 0 accounts can show a large track count next to "No accounts linked", and the group number ≠ the sum of its account rows.
- **Evidence:** `DashboardView.vue:917-927`.
- **Fix:** Show "—" with no accounts, or a deduped count over the group's accounts.

**L-13 · "Sync accounts" button · minor** (code reading)
- **What's wrong:** It only navigates to `/accounts`; nothing syncs. The design had "Run Full Sync".
- **Evidence:** `DashboardView.vue:41-44, 1330-1334`.
- **Fix:** Start a sync of every enabled account, or label it "Open Accounts".

**L-14 · "Updated just now." · minor** (code reading)
- **What's wrong:** It is a fixed string that never ages, even when a refresh fails.
- **Evidence:** `DashboardView.vue:686, 1295-1301`.
- **Fix:** Store a timestamp and render it with a relative time.

**L-15 · Identified KPI · minor** (code reading)
- **What's wrong:** The footer "· N albums" uses the album total with stubs, so it reads as "albums identified". `Math.round` shows 100% before every track is identified.
- **Fix:** Show identified albums with their own %, or drop the album total; floor the percentage.

**L-16 · Queue progress bar · minor** (code reading)
- **What's wrong:** It is completed / every queue row ever, so a new 4-item batch reads about 99%.
- **Evidence:** `DashboardView.vue:832-836`; `queue.rs:2768-2787`.
- **Fix:** Compute progress over the active batch.

**L-17 · Auto-resolve confirm · minor** (code reading)
- **What's wrong:** The dialog is generic: no count, a "Confirm" button, and a false quality claim (see L-01).
- **Fix:** "Resolve N duplicates" from a dry-run count, with text that matches the real winner rules.

**L-18 · Compact density and loading · polish** (code reading)
- **What's wrong:**
  - Media rows keep 52px in Compact (target 38px).
  - The skeleton shows with no 300 ms delay.
  - Carousel chevrons stay enabled at the ends.
  - Recently played shows the time in place of the artist.
  - "N tracks" in Most played artists counts only played tracks.
- **Evidence:** `DashboardView.vue:1583-1593, 228-235, 464, 347`.

**L-19 · First run · minor** (code reading)
- **What's wrong:** An empty DB shows six zero KPIs and no setup checklist. The design prompt asks for one (connect a service, add a folder, choose a download location).
- **Fix:** Show the 3-step checklist when there are 0 tracks and no accounts.

## Library › Tracks

**L-20 · Shortcuts fire from other screens · major** (ran scratch spec)
- **What's wrong:** Library stays cached, and its keydown listener stays active. F, D, Q, N, V and Esc act on the hidden Library selection from any screen (e.g. F toggles a favorite, D opens the bulk download preview).
- **Evidence:** `ui/src/views/LibraryView.vue:4348` (no active-view check), `:4697` / `:4851` (listener added and removed only on mount and unmount).
- **Fix:** Return early when the view isn't active, or move the listener into onActivated / onDeactivated.

**L-21 · Favoriting a row or any finished download resets the list · major** (ran scratch spec: 250 rows → 100)
- **What's wrong:** Each invalidation reloads page 0 only, so the list drops to 100 rows and jumps to the top.
- **Evidence:** `api/library.ts:116, 628`; `LibraryView.vue:3803, 2848, 2866-2899`.
- **Fix:** Reload up to the previous row count and keep the anchor row, or patch the changed row in place.

**L-22 · Sort by Quality is alphabetical · major** (code reading)
- **What's wrong:** It sorts the format string, so MP3 comes above FLAC and 16-bit ties with 24-bit.
- **Evidence:** `src-tauri/src/commands/library_query.rs:396-399, 1003`.
- **Fix:** Sort by a numeric quality rank.

**L-23 · Service items in the context menu never show · major** (ran scratch spec)
- **What's wrong:** The menu compares `'Qobuz'`, `'Tidal'`, `'Deezer'`, `'Spotify'`, but the DB returns lowercase names. "From Qobuz", "From Tidal", "From Deezer", "View on Spotify" and "View on Qobuz" are therefore hidden. The specs use capitalised fixtures, which hides the bug.
- **Evidence:** `LibraryView.vue:858-927`, `:2342-2344`; `migrations/0002_normalize_schema.sql:261-267`.
- **Fix:** Normalise the names; use real lowercase fixtures in tests.
- **Cross-view:** C-3.

**L-24 · "Add to Playlist › New Playlist..." · major** (code reading)
- **What's wrong:**
  - It creates a playlist literally named "New Playlist", with no name prompt, and doesn't add the track.
  - The list refreshes before the create finishes, there's no toast, the menu stays open, and every click makes a duplicate.
  - It sends a hardcoded account id 1.
- **Evidence:** `LibraryView.vue:901`; `library.rs:2324-2357`.
- **Fix:** Prompt for a name, await the create, add the track, refresh, close the menu and show a toast.

**L-25 · "Hi-Res" pill includes CD quality · major** (code reading)
- **What's wrong:** The pill sends both the `hi_res` and `cd_quality` buckets. A deep link with only `hi_res` shows a separate chip and the pill isn't pressed.
- **Evidence:** `LibraryView.vue:2070, 2497, 2654-2657`.
- **Fix:** Make Hi-Res mean `hi_res` only, and add a "Lossless/CD" pill.

**L-26 · Grid and Group by show partial data as totals · major** (code reading)
- **What's wrong:**
  - Tile and header counts, the album download state and the quality badge come from the loaded rows only.
  - Loading more needs scroll events, so collapsed groups that fit on screen never load past 100 rows.
  - The `'24/'` badge check never matches.
- **Evidence:** `LibraryView.vue:3976, 4040-4115, 2991, 4174, 4237`; `useVirtualWindow.ts:210-221`.
- **Fix:** Keep loading while the content is shorter than the view; get group counts from the server.

**L-27 · No loading state, header "0 Tracks" while loading · major** (ran scratch spec)
- **What's wrong:** Every state branch requires `!isLoading`, so the first load shows an empty table and "0 Tracks".
- **Evidence:** `LibraryView.vue:1044-1090, 15`.
- **Fix:** Add a SkeletonRows branch, and show "—" until the first page arrives.
- **Cross-view:** Albums uses SkeletonRows.

**L-28 · Command palette "jump to track" ignored after the first visit · major** (code reading)
- **What's wrong:** `?track=` is handled only in onMounted. Once Library is cached, the jump does nothing.
- **Evidence:** `LibraryView.vue:4412, 4723, 4768-4778`.
- **Fix:** Handle `route.query.track` in the route watcher and in onActivated.

**L-29 · Queue panel "Queue Reconciliation" mislabelled · minor** (code reading)
- **What's wrong:**
  - "Selected" shows every queue row ever, next to another "Selected" that is the Library selection.
  - "Excluded Preflight" is actually failed rows matched by error text.
  - "Deduplicated" is hardcoded 0.
  - Clicking "Completed" applies a filter with a different count.
- **Evidence:** `LibraryView.vue:485-493`; `queue.rs:2796-2848`.
- **Fix:** Relabel the fields to match what they count, or compute real per-job numbers.
- **Cross-view:** Downloads panel (inferred).

**L-30 · Quarantine mode outside the filter UI · minor** (ran scratch spec)
- **What's wrong:**
  - "Clear All Filters" doesn't reset it.
  - It isn't shown as a chip.
  - The Filters badge counts it twice.
  - It isn't in the URL.
- **Evidence:** `LibraryView.vue:4302, 2103, 2757-2761`; `libraryUrlState.ts:124-130`.

**L-31 · Downloaded filter vs row badge when the file is gone · minor** (code reading)
- **What's wrong:**
  - The disk check marks a missing file `not_downloaded` only in the response, so the filter, the count and the quality buckets still count it as downloaded.
  - The `stale` badge can never show.
- **Evidence:** `library.rs:24-67`; `library_query.rs:365-394`.
- **Fix:** Persist `missing_since`, or return `stale`.
- **Cross-view:** C-1.

**L-32 · Mount runs the slow counters twice · minor** (ran scratch spec)
- **Evidence:** `LibraryView.vue:2978-2982` and `:4710-4712`.
- **Fix:** Load once.

**L-33 · Sort controls look active during search · minor** (code reading)
- **What's wrong:**
  - With search text the server orders by relevance, but the sort button and arrows still show the chosen sort.
  - Title sorts on `t.title` while rows show `display_title`.
- **Evidence:** `library_query.rs:913-933, 966`.
- **Fix:** Show "Relevance" while searching; sort Title by `COALESCE(display_title, title)`.

**L-34 · Grid and group rows lack list behaviour · minor** (code reading)
- **What's wrong:**
  - Group rows select with no visual mark, no checkbox, no Shift-range and no double-click play.
  - Grid "Play album" plays only the first loaded track.
  - A track without an album gets a fake album id that opens an unrelated album.
  - The score colour thresholds differ from the list (90/70 vs 80/60).
- **Evidence:** `LibraryView.vue:1535-1541, 1883-1888, 3998, 1396, 1448, 3893`.

**L-35 · Header Albums/Artists counts vs what the click opens · minor** (code reading)
- **What's wrong:** The counts include the current download, quality and favorite filters, but the click carries only text and sort to the tab.
- **Evidence:** `library_query.rs:1286`; `libraryUrlState.ts:324-332`.
- **Fix:** Count with only the dimensions the tabs inherit, or carry those filters over.

**L-36 · Error state, explicit badge, service quality · minor** (code reading)
- **What's wrong:**
  - The error state is custom, with no Copy full message (`LibraryView.vue:1047-1060`).
  - `explicit` comes from the server but `mapToTrack` drops it, so there's no "E" badge.
  - "From Qobuz (24/96)" and "From Deezer (FLAC)" send `'24-96'` / `'16-44'`, which the backend turns into NULL (`:3646-3652`; `queue.rs:79-91`).
- **Fix:** Use ErrorMessage; map `explicit` and show the badge; send `hires` / `lossless`.

**L-37 · Compact row height · polish** (code reading; likely cause of known item 23)
- **What's wrong:** The compact track row is 40px (`design/system.ts:17`), not 38px, and the two-line cell plus padding needs about 46px, so rows overlap.

Item 22 (selection bar), verified by code: Download (split), Favorite/Unfavorite, Edit metadata, Playlist… + Add, Remove, Clear selection and Select loaded page are all wired to registered commands.

Inference to confirm: batch Download goes through `run_library_action_inner`, which inserts queue rows without a `download_jobs` row and with no catalogue fallback (`library_actions.rs:1550-1606`). It may not show as a job card in Downloads.

## Library › Albums and Artists, album page, artist page

**L-38 · Favorite heart never loads its real state · blocker** (ran scratch spec)
- **What's wrong:** The heart starts as `isFavorite = ref(false)`, and `get_album` / `get_artist` don't return `is_favorite`. The click is a toggle, so on an album that is already a favorite it removes it, and the heart still reads "Add".
- **Evidence:** `ui/src/views/AlbumDetailView.vue:202, 277-287`; `ArtistDetailView.vue:290, 532-542`; `favorites.rs:524-563`; `library.rs:1140-1150`.
- **Fix:** Return `is_favorite`, and call an idempotent set-favorite instead of toggle.
- **Cross-view:** Favorites (C-2).

**L-39 · Album page doesn't reload when the id changes · major** (ran scratch spec)
- **What's wrong:** `albumId` is read once. Clicking another album's name in the full player changes the URL but keeps the old album, and Play, Download All and the heart then act on the old album.
- **Evidence:** `AlbumDetailView.vue:205, 348-363`; `FullscreenPlayer.vue:1123-1127`.
- **Fix:** Use a computed id and a watch (as the artist page does), or key the route.

**L-40 · Artist page reloads on the way out · minor** (ran scratch spec)
- **What's wrong:** The watch on `route.params.id` fires during the leave transition. It fetches the next page's id as an artist, or flashes "Invalid artist ID".
- **Evidence:** `ArtistDetailView.vue:625-627`.
- **Fix:** Guard the watch with the route name and a numeric id.

**L-41 · One album, three track counts · major** (code reading)
- **What's wrong:**
  - Albums row: live members only, links excluded (`library_albums.rs:188-232`).
  - Album page: every track, plus UPC and same-title siblings, with no membership or quarantine filter (`library.rs:1343-1386`).
  - Artist card: album_id plus links (`:1046-1063`).
  - Download All on the album page queues tracks that Library hides.
- **Fix:** Define one album track set, or show "3 of 12 in library".
- **Cross-view:** C-1.

**L-42 · Artist album counts differ · major** (code reading)
- **What's wrong:** The Library row counts albums with any role (features in, stubs out). The detail page counts `album_artists` (stubs in, features out).
- **Evidence:** `library_artists.rs:238, 246`; `library.rs:1034`.
- **Fix:** Use one definition, labelled "Albums" vs "Appears on".

**L-43 · Album page track numbers are list positions · major** (ran scratch spec)
- **What's wrong:** It shows `index + 1`. It ignores `track_number` and `disc_number` and has no disc headers.
- **Evidence:** `AlbumDetailView.vue:139`.
- **Fix:** Show the track number, with "Disc N" headers when there is more than one disc.

**L-44 · Album and artist play stop at the first bad track · major** (code reading)
- **What's wrong:** `replaceQueueAndPlay` is called without `skipFailures`. Library's play-from-here skips bad tracks.
- **Evidence:** `AlbumDetailView.vue:245`; `ArtistDetailView.vue:509`; `usePlayer.ts:1379-1446`.
- **Fix:** Use `playFrom`.
- **Cross-view:** C-6.

**L-45 · No "Appears on" or "Credits" on the artist page · major** (code reading)
- **What's wrong:** The backend computes `appearances` on every call, but the UI never reads it. Credits are never queried, so a credit-only artist shows "0 albums · 0 tracks" and two empty tabs.
- **Evidence:** `library.rs:1080-1135`; `api/types/library.ts:549-563`.
- **Fix:** Add both tabs, filtered by membership.

**L-46 · No album ↔ artist ↔ track navigation on detail pages · major** (code reading)
- **What's wrong:** Artist and album names are plain text, and `get_album` returns no artist id.
- **Evidence:** `AlbumDetailView.vue:16, 53, 149`; `ArtistDetailView.vue:220-226`.
- **Fix:** Make the names links, as the full player does (#28).

**L-47 · Detail track rows have no play, menu or heart · major** (code reading)
- **What's wrong:** Rows have only Show Metadata and Download. The album page also has no Shuffle.
- **Evidence:** `AlbumDetailView.vue:134-170`; `ArtistDetailView.vue:203-246`.
- **Fix:** Reuse the Tracks row behaviour.
- **Cross-view:** C-5.

**L-48 · Album and artist row counts shrink with a text filter · major** (code reading)
- **What's wrong:** The counts are computed over matching tracks only, with no label. Searching a song shows its album as "1 track · 100% downloaded".
- **Evidence:** `library_albums.rs:186-232`; `library_artists.rs:226-248`.
- **Fix:** Use the filter only to select rows and count over the full set, or label "N matching".

**L-49 · No explicit badge on album and artist track lists · minor** (code reading)
- **What's wrong:** Neither payload carries `explicit`.
- **Evidence:** `library.rs:1152-1160`; `library_artists.rs:158-166`.

**L-50 · Albums Compact rows overflow · minor** (code reading, CSS arithmetic)
- **What's wrong:** The row is 58px, but the stats column needs about 62px with a badge line, and badges wrap.
- **Evidence:** `LibraryAlbumsView.vue:467-514`.

**L-51 · Albums and Artists empty states · minor** (code reading; new aspect beyond #895)
- **What's wrong:**
  - "Filtered" looks only at the text box, so account, service or coverage filters with no results show "empty library".
  - The filter hint shows in a truly empty library.
  - There is no Clear filters action and no CTA.
- **Evidence:** `LibraryAlbumsView.vue:443-449`; `LibraryArtistsView.vue:405-411`.

**L-52 · Artist "date added" shown raw · minor** (code reading)
- **What's wrong:** Two different string formats are printed as is.
- **Evidence:** `LibraryArtistsView.vue:465`.
- **Fix:** Use the app date formatter.

**L-53 · Back navigation loses the tab and scroll on detail pages · minor** (code reading)
- **What's wrong:** "Back to Library" calls `router.back()`, which goes wherever you came from.
- **Evidence:** `ArtistDetailView.vue:289`; `AlbumDetailView.vue:125-127, 289-291`.
- **Fix:** Put the tab in the URL, use scroll memory, and push `/library/albums`.

**L-54 · Album page blanks to a spinner on every sync event · minor** (code reading)
- **What's wrong:** It can happen up to 3 times per sync. The artist page never refreshes.
- **Evidence:** `AlbumDetailView.vue:313-315, 351-362`.
- **Fix:** Refresh silently and debounced, the same on both pages.

**L-55 · Album page edge states · minor** (code reading)
- **What's wrong:**
  - On a stub album, Play and Download All do nothing silently.
  - A failed favorite toggle only goes to the console.
  - A deleted id offers only "Try Again", which fails again.
- **Evidence:** `AlbumDetailView.vue:207-208, 231-232, 283-286, 33`.

**L-56 · Albums row vs album page artist and year · minor** (code reading)
- **What's wrong:** The row shows the primary artist and falls back to the tracks' year. The page shows every album artist unordered and only `release_date`. "Unknown artist" vs blank.
- **Evidence:** `library_albums.rs:196-206`; `library.rs:1186-1189`.

**L-57 · Artist page covers and queued artist · minor** (code reading)
- **What's wrong:** Covers are looked up by album title, not `albumId`. Play All gives every track the page artist, and the album page gives every track the album artist.
- **Evidence:** `ArtistDetailView.vue:388-391, 497-503`; `AlbumDetailView.vue:234-240`.
- **Cross-view:** C-6.

**L-58 · Detail pages outside the design system · polish** (code reading)
- **What's wrong:** No shared PageHeader, the title repeated (h1 + h2), a spinner instead of SkeletonRows, fixed row padding that ignores Cozy/Compact, and long names that can overflow.
- **Evidence:** `AlbumDetailView.vue:5-29, 52, 137`; `ArtistDetailView.vue:5-29, 53`.

**L-59 · Plurals · polish** (code reading)
- **What's wrong:** "1 Albums", "1 Artists", "1 tracks", "1 albums".
- **Evidence:** `LibraryAlbumsView.vue:363`; `LibraryArtistsView.vue:336`; `ArtistDetailView.vue:58, 62, 127, 165`; `AlbumDetailView.vue:62`.

**L-60 · Sort direction carries over between keys · minor** (code reading)
- **What's wrong:** Choosing Title after Date added gives Z→A; Artists sorted by Tracks shows the fewest first.
- **Evidence:** `LibraryAlbumsView.vue:99, 413-422`; `LibraryArtistsView.vue:90, 375-384`.
- **Fix:** Reset to each key's natural direction.

**L-61 · Rows and cards not keyboard reachable · minor** (code reading; not covered by #882/#883)
- **What's wrong:** They are `div @click` with no role or tabindex.
- **Evidence:** `LibraryAlbumsView.vue:462-470`; `LibraryArtistsView.vue:424-432`; `ArtistDetailView.vue:149-154`.

**L-62 · Album and artist rows have no actions · minor** (code reading; overlaps known 9 and 15)
- **What's wrong:** No Play, no Download split, no heart and no right-click menu. Album rows show no quality and no duration (design inventory 02 §7).
- **Evidence:** `LibraryAlbumsView.vue:462-535`; `LibraryArtistsView.vue:424-467`.

## Favorites

**L-63 · Library sync favorites every album with the same title · blocker** (code reading, re-checked)
- **What's wrong:** It runs `UPDATE albums SET is_favorite = 1 … WHERE title = ? COLLATE NOCASE`. Those albums appear in Favorites, and "Download favorites" downloads them. The favorites sync avoids this (#488), but library sync doesn't.
- **Evidence:** `src-tauri/src/commands/service.rs:5327` (Spotify), `:7765` (Qobuz).
- **Fix:** Mark only the upserted album row, by provider id.
- **Cross-view:** Download favorites job, Dashboard album counter (#896).

**L-64 · Nothing can be unfavorited from Favorites · major** (code reading)
- **What's wrong:** No heart, no context menu and no per-track download on rows or cards. The design inventory lists "Favorited" in the Tracks table.
- **Evidence:** `FavoritesView.vue:664-712, 761-834, 882-910`.
- **Cross-view:** C-5.

**L-65 · Every favorite toggle is local only and comes back after sync · major** (code reading)
- **What's wrong:** `push_favorite_to_service` is registered but never called. The next sync sets the flag again. The wording differs: "Remove from favorites" on detail pages vs "Remove from Local Favorites" in Library.
- **Evidence:** `favorites.rs:513-574, 1285, 1366`.
- **Fix:** Push to the source service, or label it "Local favorite" everywhere and keep the local "off" across syncs.
- **Cross-view:** C-2.

**L-66 · Removed favorites never leave · major** (code reading)
- **What's wrong:** Sync only inserts. Account reset and delete leave `is_favorite = 1`. The Favorites query ignores quarantine.
- **Evidence:** `favorites.rs:72-93, 1462-2750`; `accounts.rs:695, 2285`.
- **Fix:** Reconcile the flags on sync and on account reset; apply the live-membership filter.

**L-67 · Source badge doesn't show where the favorite came from · major** (code reading)
- **What's wrong:**
  - Rows show one lowercase text badge picked by a fixed order or by an arbitrary GROUP BY row.
  - The service filter means "has an id there", not "favorited there".
  - The `favorites` table already stores the real account and service.
- **Evidence:** `favorites.rs:72-93, 205-225, 296-312, 391-407`; `FavoritesView.vue:686, 793, 909`.
- **Fix:** Read the origins from `favorites` and show ServiceLogo icons.
- **Cross-view:** C-3.

**L-68 · Stub service favorites show under "Local" · major** (code reading)
- **Evidence:** `favorites.rs:254-268, 427-436`.
- **Fix:** Local means no provider id at all.

**L-69 · Merged tracks still listed · major** (code reading)
- **What's wrong:** There's no `not_merged_sql`, so the pair shows twice and the folded row shows as `local`.
- **Evidence:** `favorites.rs:72-93`; `track_duplicates.rs:176-222`.
- **Cross-view:** Library and the download job hide them.

**L-70 · "Sync favorites" always ends in "Failed: local" · major** (code reading)
- **What's wrong:** The loop includes the built-in Local Library account. Invalid accounts fail with no "reconnect" hint.
- **Evidence:** `FavoritesView.vue:309-326`; `library.rs:6460-6490`.
- **Fix:** Skip services that don't support favorites sync, and show "reconnect".

**L-71 · "Sync cloud favorites first" does nothing with Type = All · major** (ran scratch spec)
- **What's wrong:** It sends `favType: ''`, which matches no branch. Failures only go to `console.warn`, and only the active account per service is synced.
- **Evidence:** `DownloadFavoritesModal.vue:447-461, 504`; `favorites.rs:1469, 1517`.
- **Cross-view:** Library's "Download Favorites" opens the same modal.

**L-72 · Download favorites downloads a different set than Favorites shows · major** (code reading)
- **What's wrong:**
  - Locally favorited artists are excluded.
  - `is_liked`-only tracks are included but never shown.
  - Tracks still join `f.service_item_id = CAST(t.id AS TEXT)`, the id collision #887 fixed for albums and artists.
- **Evidence:** `download/jobs.rs:345-362, 390-417`.
- **Fix:** Share one predicate with `get_favorites_*`.

**L-73 · Download favorites defaults to a 5-track sample · major** (code reading)
- **What's wrong:** The modal opens with Limit 5 "Sample" and ignores the current tab and service filter.
- **Evidence:** `DownloadFavoritesModal.vue:320, 406-414`.
- **Fix:** Default to All, and pre-fill the source and type.

**L-74 · Album card "N tracks" is the catalogue total · minor** (code reading)
- **What's wrong:** It shows `total_tracks`, so Play then says "No indexed tracks".
- **Evidence:** `FavoritesView.vue:786-787`.
- **Cross-view:** C-1.

**L-75 · Stub hint "Open it to refresh" does nothing · minor** (code reading; new aspect of 42/43)
- **What's wrong:** Refresh only re-reads the DB; `hydrate_stub_albums` is never called.
- **Evidence:** `FavoritesView.vue:352-355`; `AlbumDetailView.vue:313-330`.

**L-76 · Search and sort only cover loaded pages · minor** (code reading; concrete gap under known 26)
- **What's wrong:** A search with no loaded match hides "Load more".
- **Evidence:** `FavoritesView.vue:239-249, 653-724`.

**L-77 · Artist photos never show · minor** (code reading)
- **What's wrong:** The SQL returns `NULL as image_url`.
- **Evidence:** `favorites.rs:378, 421, 447`.

**L-78 · "Favorited" date off by one day in the evening · minor** (code reading)
- **What's wrong:** A UTC string is parsed as local time.
- **Evidence:** `FavoritesView.vue:288-292`.
- **Fix:** Use `parseSqliteUtc`.

**L-79 · Service pills list unconnected services, and "Local" twice · minor** (ran scratch spec)
- **Evidence:** `FavoritesView.vue:76-80`.

**L-80 · Empty states say "match this filter" with no filter · minor** (ran scratch spec)
- **What's wrong:** The Artists empty state also has no hint.
- **Evidence:** `FavoritesView.vue:653-659, 746-752, 868-873`.

**L-81 · Album Play/Queue use the album artist for every track · minor** (code reading)
- **Evidence:** `FavoritesView.vue:337-345`.
- **Cross-view:** C-6.

**L-82 · Filter, search and sort reset on return · minor** (code reading; grid/list part is known 15)
- **What's wrong:** Scroll restore then lands under a different filter.
- **Evidence:** `FavoritesView.vue:82, 217, 237-238, 469-503`.

**L-83 · Each sync event reloads to 100 rows with skeletons · minor** (code reading)
- **What's wrong:** It happens up to N+1 times. "N items imported" counts every upsert.
- **Evidence:** `FavoritesView.vue:329, 512`; `favorites.rs:1568-1572`.

**L-84 · Album quality menu clipped at the top of the list · minor** (code reading, inferred from CSS)
- **Evidence:** `FavoritesView.vue:759, 817-823`.

**L-85 · No explicit flag or duration on track rows · minor** (code reading)
- **Evidence:** `api/library.ts:711-721`; `favorites.rs:8-18`.
- **Cross-view:** C-5.

**L-86 · No Play all or Shuffle for favorite tracks · minor** (code reading)
- **Evidence:** `FavoritesView.vue:527-563`.

**L-87 · Album and artist cards not keyboard reachable · minor** (code reading)
- **Evidence:** `FavoritesView.vue:761-769, 882-890`.

**L-88 · Counts shown twice, and "0" while loading · polish** (code reading)
- **Evidence:** `FavoritesView.vue:201-209, 525, 541`.

## Checked and OK (coverage)

- Every `invoke` these views use is a registered Rust command. Every route they link to exists.
- **Library Tracks:**
  - Sort keys other than Quality map to real SQL, and download-state filters share the badge SQL.
  - Stale responses are discarded; page boundaries and `has_more` are correct.
  - URL state round-trips (q, sort, dir, dl, quality, fav, duplicates, pl).
  - The search debounce is cancelled on leave; cover fallback works.
  - Context menu core actions are wired.
- **Albums and Artists lists:**
  - Server paging, virtualization, auto-load, stale guards and invalidation work.
  - KeepAlive reloads only on change; timers are cleared on deactivate.
  - Scroll memory works list → detail → back.
- **Artist page:** All Tracks paging, Play All, Shuffle and Download All (split, `jobKind: 'artist'`) work.
- **Album page:** Download All (split) and per-track Download and Show Metadata work.
- **Dashboard:**
  - Routes, the track delta and the Identified numbers (same as Metadata) are correct.
  - Listening panels and the Rediscover cutoff match their labels.
  - KeepAlive timers are cleaned up; double clicks are guarded; the in-app confirm dialog is used; PageHeader and English text are correct.
- **Favorites:**
  - The tab is in the URL, the tabs are inside the header, counts are plain text, and the FilterBar is the standard one.
  - Stale page guard, album download double-click guard, stub warnings and the quality ceiling all work.
- **Existing specs:** all pass (Dashboard 21, Library 117, Albums/Artists/detail 22, Favorites 28; full suite 1716).
