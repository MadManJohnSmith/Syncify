Unified music collection for Syncify: browse, filter, select and act on every track, album and artist across services.

Create a NEW screen named "02 · Library". Do not edit, replace or duplicate any existing screen. Build everything below inside this one screen.

**DESIGN SYSTEM (REQUIRED). Apply both project sources even where this prompt is silent:**
1. Design system "Syncify Default" (its DESIGN.md): every color, type, radius, spacing, density and motion token, plus its shell, state and edge-case rules. No local overrides.
2. Screen "Syncify — Unified Iconography Manual": Material Symbols Outlined; icon-xs 14, sm 16, md 18, lg 20, xl 28; FILL 0 wght 300 at rest, FILL 1 wght 400 only for a real on-state (current nav item, selected view, playing, favorited).
Build the shell from the rules below. Do not copy layout or content from any other screen in the project.

**App shell (identical on every screen):**
- Header 64px on #111113: 28px brand tile (#f2f2f5 fill, graphic_eq icon) and "Syncify"; back, forward and workspace buttons; breadcrumb "Workspace › Collection › Library" with chevron_right separators and the current page in #f2f2f5; on the right the density segmented control "Comfortable" / "Compact", the 256px predictive search "Search tracks, artists, or jump to..." with a ⌘F hint, and notifications with a 6px accent dot (accessible name "Notifications, 3 new").
- Global progress bar 4px directly under the header, full bleed over the sidebar edge, accent gradient fill on a #0c0c0e track.
- Sidebar 256px on #17171a (collapsible to a 72px icon rail with tooltips): "Navigation" title and collapse button; Dashboard; COLLECTION Library, Playlists, Favorites, Reviews; SYNC & TRANSFER Downloads, Migrate, Accounts; ENRICHMENT Metadata, Lyrics. Mark "Library" as the active sidebar item (accent border, filled icon, aria-current="page"). Now-playing dock at the bottom: lyrics tab with the current line, card with a progress ring, artwork, "Midnight Resonance", "Kiasmos", previous / play / next (32px each) and "01:42 / 02:56".
- Status bar 48px on #0c0c0e, 32px pill buttons with 12px text: background tasks "4 active", providers "3 / 6 Providers", quality chip (Qobuz badge · "FLAC 24-bit · 96kHz"), Logs, Settings, storage "42.8 / 100 GB".
- Page header: 44px icon tile (12px radius, #17171a, 20px outlined accent icon), uppercase 10px accent eyebrow, h1 in headline, one-line 12px muted subtitle, actions on the right (secondary first, one primary). The h1 is the same word as the sidebar or status bar label.
- Content container max 1440px, centered, 12-column grid.

**Tokens (restated):**
- Surfaces #0c0c0e (status bar, tracks), #111113 (header, page), #17171a (sidebar, panels), #1d1d21 (cards, rows), #26262b (inputs, popovers), #303036 (skeletons, tooltips). Text #f2f2f5 titles, #e4e4e8 body, #9b9ba4 muted, always at full opacity. Accent #9cb0cc for selection, focus, eyebrows and progress only. Hairlines #2c2c33 for dividers only; control borders #7d7d87.
- Status colors only for status: success #10b981 (synced only), warning #f0c674 (needs attention), error #ffb4ab (failed, offline). Favorite is a filled #f2f2f5 heart, never red.
- Service badges use each service's own color, with aria-label and tooltip: Spotify #1ed760, Tidal #4bdbe6, Qobuz #79a7ff, Deezer #c488f7, Apple Music #ff5574, SoundCloud #ff8a3d. Connection state is a separate status dot plus a word; "Connected" chips are neutral.
- Inter only, tabular numbers. headline clamp(22px,1.667vw,28px) weight 700; title-lg clamp(16px,1.25vw,19px); title-md clamp(13px,0.972vw,15px); body-md clamp(13px,0.972vw,14px); body-sm 12px; label-md 11px; label-sm clamp(10px,0.65vw,11px). Anything clickable is 12px or more; 10 and 11px only for metadata.
- Radius only 4 / 8 / 12 / full. Tailwind config borderRadius {sm:'4px',DEFAULT:'8px',md:'8px',lg:'12px',xl:'12px','2xl':'12px',full:'9999px'}.
- Spacing steps 4, 8, 10, 12, 14, 16, 20, 24, 32 only, as in the Master Skeleton: sidebar side padding 14px, button side padding 14px, card gaps 10 to 14px. Comfortable: margin clamp(16px,1.8vw,32px), gutter clamp(16px,1.35vw,24px), panel padding clamp(16px,1.35vw,24px), card padding clamp(12px,1vw,16px), rows clamp(44px,3vw,52px). Compact (body.density-compact): margin 12 to 16px, gutter 8 to 12px, panel 12 to 16px, card 8 to 12px, rows 38px.
- Motion with cubic-bezier(0.22,1,0.36,1): press scale 0.98 over 80ms, hover 150ms, popovers 220ms, density 200ms, progress widths 500ms, accent changes 600ms ease. Under prefers-reduced-motion nothing slides or scales; changes are crossfades of 150ms or less.
- Every color in CSS variables so data-theme switches themes; draw the dark Tinta theme only.

**Rules every screen follows:**
- Loading: after 300ms, skeletons shaped like the content; never a full-window spinner; a button doing work shows a 16px spinner and keeps its width. Empty: centered 28px muted icon, title, one sentence, one action. No results: the same with "Clear filters". Error: error icon, what happened in plain words, Retry, and "Open logs" as a secondary action. Every error message (toast, notification, inline, dialog, provider or push error) is selectable text with a "Copy" icon button (tooltip "Copy error") that copies the full message with its details and code; cut messages have a "Details" disclosure; error toasts stay until closed; every toast pauses its timer while hovered or focused.
- Long names: one line with an ellipsis; when the pointer rests on a cut name or it gets keyboard focus, the text scrolls to show the rest, then returns. Album and playlist tiles allow two lines. Numbers, durations, quality and status words never truncate. Tab and badge counts cap at "999+"; headers and KPIs show the exact number with grouping ("30,084"). Unknown values show "—".
- Missing artwork: a #26262b placeholder tile with a muted centered icon (album, person or queue_music), never a broken image.
- Targets at least 32px (44px on touch). Icon-only buttons have aria-label and a tooltip; toggles use aria-pressed. Focus ring: 2px #111113 plus 4px accent at 72%.
- Destructive confirmations name the item, the count and the result; the destructive button names the act ("Delete 12 files") and Cancel has focus. Easy-to-reverse actions happen at once with an 8-second "Undo" toast. Toasts sit bottom right above the status bar.
- Responsive: desktop ≥1024px 12 columns; tablet 768 to 1023px 72px rail, 8 columns, side panels stack; phone <768px 56px header, bottom nav (Dashboard, Library, Playlists, Downloads, More), 56px mini-player above it, tables become list rows, modals become full-screen sheets with sticky actions. Smallest window 360 × 560 with no horizontal page scroll.
- Sample data shared by all screens: 30,084 tracks, 2,412 albums, 1,180 artists, 46 playlists; providers 3 / 6 connected (Qobuz, Tidal, Spotify; Deezer, Apple Music and SoundCloud not connected) plus MusicBrainz for metadata; 4 active background tasks; 48.2 MB/s while downloading; storage 42.8 / 100 GB; now playing "Midnight Resonance" by Kiasmos; pending reviews 12 identities, 3 playlist conflicts, 128 possible duplicates, 7 metadata contradictions. Every state reuses this data and changes only what the state needs.
- States & modals gallery: below the main view, a section titled "States & modals" shows every modal of this screen already open and every state listed below as labeled frames on a grid, so all are visible without clicking.
- Language: every label, title, button, message and sample text in English, exactly as named in this prompt.

**Page Structure:**
1. **Page header:** icon album, eyebrow "Collection", title "Library", subtitle "Your unified music collection from all services". Actions: Enrich metadata, MB Catalog (secondary), split button "Download" with quality menu (Best quality, From Qobuz 24/96, From Tidal, Hi-Res FLAC 24-bit, FLAC 16/44.1, AAC 320, From Deezer FLAC) as primary.
2. **Tabs inside this screen (role="tablist"):** Tracks, Albums, Artists, each with a count badge ("999+"). Switching tabs swaps the content in place with a 150ms fade; these are not separate screens. Under the tabs, a notice "128 possible duplicates" with "Review in Reviews"; duplicates are not reviewed here.
3. **Tracks tab:** sticky count row "30,084 tracks"; queue strip (Active, Queued, Completed, Failed, Selected); toolbar with filter field "Filter by title, artist, album, genre…", view toggle list / grid / stacks, column chooser, sort, Quarantine mode toggle, active filter chips with "Clear all filters". Table with sortable headers (aria-sort): checkbox, 28px cover, title + artist, album, quality badge (neutral: "Hi-Res", "Lossless" or "320 kbps"), source badges in brand colors (up to three stacked, then "+N", preferred source first), duration, favorite, row menu (more_vert). Show an "E" Explicit tag on one row, one row with a very long title showing the ellipsis, one row with "Unknown artist", one row with missing artwork, and one row that can't play (block icon, tooltip "Not available in your region"). The list is virtualized; no "Load more" button.
4. **Selection bar** (sticky bottom while rows are selected): "3 selected", Favorite, Unfavorite, Edit metadata, Add to playlist, Remove, Clear selection; with the whole page selected it offers "Select all 30,084".
5. **Row menu** (same menu on right-click): Play now, Play from here, Play next, Add to queue, Download › quality, Add to playlist › New playlist, View on service, Track detail, Show metadata, Show in folder, Re-download, Delete audio, Remove from library.
6. **Track detail inspector:** right side panel with 56px art, title, tags, sources, quality and the file path shortened in the middle so the file name stays visible.
7. **Albums tab:** filters account, service, download coverage; sort; album grid with tiles 160 to 240px wide (more columns on wide windows, never stretched tiles), two-line titles. **Artists tab:** same filters; grid of round avatars.
8. **Album and artist detail:** a drill-in view inside this screen with "Back to Library": hero (art, year, track count, duration "1 h 4 min"), Play, Download all, favorite, track list.
9. **Modals:** Download favorites; Add to playlist / New playlist; Remove from library confirmation ("Remove 3 tracks from your library", option "Also delete the audio files", destructive button names the act, Cancel focused); Keyboard shortcuts.
10. **States:**
   - Loading: row skeletons, as many as fit, up to 12.
   - Empty: "Your library is empty" with "Connect a service" and "Add a local folder".
   - No results: "No tracks match your filters" with "Clear all filters".
   - Error: "Could not load your library · Your tracks are still there" with Try again; cached rows stay visible under it.
   - Drop files: full-window overlay "Drop to add to Library".
   - Bulk partial failure: selection bar summary "Moved 48 of 50 · 2 failed" with "Show failed" and "Retry failed".
   - Offline: streaming-only rows show a cloud_off icon at full text opacity.
