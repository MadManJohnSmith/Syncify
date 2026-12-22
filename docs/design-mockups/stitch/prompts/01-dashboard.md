Library overview for Syncify, a desktop music library manager: health, growth and what needs attention, at a glance.

Create a NEW screen named "01 · Dashboard". Do not edit, replace or duplicate any existing screen. Build everything below inside this one screen.

**DESIGN SYSTEM (REQUIRED). Apply both project sources even where this prompt is silent:**
1. Design system "Syncify Default" (its DESIGN.md): every color, type, radius, spacing, density and motion token, plus its shell, state and edge-case rules. No local overrides.
2. Screen "Syncify — Unified Iconography Manual": Material Symbols Outlined; icon-xs 14, sm 16, md 18, lg 20, xl 28; FILL 0 wght 300 at rest, FILL 1 wght 400 only for a real on-state (current nav item, selected view, playing, favorited).
Build the shell from the rules below. Do not copy layout or content from any other screen in the project.

**App shell (identical on every screen):**
- Header 64px on #111113: 28px brand tile (#f2f2f5 fill, graphic_eq icon) and "Syncify"; back, forward and workspace buttons; breadcrumb "Workspace › Dashboard" with chevron_right separators and the current page in #f2f2f5; on the right the density segmented control "Comfortable" / "Compact", the 256px predictive search "Search tracks, artists, or jump to..." with a ⌘F hint, and notifications with a 6px accent dot (accessible name "Notifications, 3 new").
- Global progress bar 4px directly under the header, full bleed over the sidebar edge, accent gradient fill on a #0c0c0e track.
- Sidebar 256px on #17171a (collapsible to a 72px icon rail with tooltips): "Navigation" title and collapse button; Dashboard; COLLECTION Library, Playlists, Favorites, Reviews; SYNC & TRANSFER Downloads, Migrate, Accounts; ENRICHMENT Metadata, Lyrics. Mark "Dashboard" as the active sidebar item (accent border, filled icon, aria-current="page"). Now-playing dock at the bottom: lyrics tab with the current line, card with a progress ring, artwork, "Midnight Resonance", "Kiasmos", previous / play / next (32px each) and "01:42 / 02:56".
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
1. **Page header:** icon dashboard, eyebrow "Workspace", title "Dashboard", subtitle "Library statistics and analytics", status pill "3 / 6 Online". Actions: Refresh (secondary), Export report (primary).
2. **KPI strip (6 across, 3 on tablet, 2 on phone):** Tracks 30,084, Albums 2,412, Artists 1,180, Playlists 46, Downloaded, Active downloads. Each KPI card: 10px muted name, large #f2f2f5 value, one 12px line.
3. **Library growth:** line chart of total tracks with a segmented range control (7 days, 30 days, Year, All time).
4. **Storage usage:** the only storage breakdown in the content (the status bar keeps the summary): one bar with at most three colored categories in the order accent, #b8b8c0, #6e6e78, the rest merged into "Other", and a text legend.
5. **Audio quality:** distribution Hi-Res, Lossless, Lossy in the three chart colors, and Unknown as a 45° hatch in #6e6e78 with a direct text label.
6. **Sources:** connected services with their brand badge, a status dot plus word (Synced, Syncing, Idle) and track count; Deezer, Apple Music and SoundCloud each with a real "Connect" button.
7. **Download queue:** Queued, Downloading, Completed, Failed counts with "Go to Downloads".
8. **Recent activity:** timeline of imports, downloads and syncs with relative times ("2 min ago").
9. **Metadata quality:** coverage bars With art, With year, With genre, With ISRC; link to Metadata.
10. **Lyrics coverage:** synced / unsynced / missing with "Fetch missing lyrics".
11. **Top artists** and **Top genres** lists; long artist names follow the long-name rule.
12. **Reviews card:** pending decisions by type (12 identities, 3 playlist conflicts, 128 possible duplicates, 7 metadata contradictions) with a warning badge "Action needed", Open Reviews, and Auto-resolve duplicates.
13. **Modals:** Auto-resolve duplicates confirmation (keeps the highest quality copy, names the count "Resolve 128 duplicates", Cancel focused), Export report (format CSV / JSON, date range).
14. **States:**
   - First run (empty library): a three-item setup checklist (Connect a service, Add a local folder, Choose a download location) in place of KPI cards full of zeros.
   - Loading: KPI and module skeletons.
   - Error: each module fails on its own with its own Retry; the rest of the page stays.
   - Partial: a module with no data shows "—" and one line saying why, e.g. "No library growth data · Track trends will appear once tracks are imported".
   - Offline: 40px strip at the top of the workspace, cloud_off icon, "You're offline. Local files still play."
