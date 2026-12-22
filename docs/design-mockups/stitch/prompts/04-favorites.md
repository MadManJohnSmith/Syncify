Favorites hub for Syncify: albums and artists marked as favorites locally or on any service, ready to play or download.

Create a NEW screen named "04 · Favorites". Do not edit, replace or duplicate any existing screen. Build everything below inside this one screen.

**DESIGN SYSTEM (REQUIRED). Apply both project sources even where this prompt is silent:**
1. Design system "Syncify Default" (its DESIGN.md): every color, type, radius, spacing, density and motion token, plus its shell, state and edge-case rules. No local overrides.
2. Screen "Syncify — Unified Iconography Manual": Material Symbols Outlined; icon-xs 14, sm 16, md 18, lg 20, xl 28; FILL 0 wght 300 at rest, FILL 1 wght 400 only for a real on-state (current nav item, selected view, playing, favorited).
Build the shell from the rules below. Use no other screen's content, but match the look of the finished Syncify screens (Dashboard, Library and "02b · Library — States & modals"): same header band, tab bar, filter bar, panels, tables and frame style, as described under "Base screen style".

**App shell (identical on every screen):**
- Header 64px on #111113: 28px brand tile (#f2f2f5 fill, graphic_eq icon) and "Syncify"; back, forward and workspace buttons; breadcrumb "Workspace › Collection › Favorites" with chevron_right separators and the current page in #f2f2f5; on the right the density segmented control "Comfortable" / "Compact", the 256px predictive search "Search tracks, artists, or jump to..." with a ⌘F hint, and notifications with a 6px accent dot (accessible name "Notifications, 3 new").
- Global progress bar 4px directly under the header, full bleed over the sidebar edge, accent gradient fill on a #0c0c0e track.
- Sidebar 256px on #17171a (collapsible to a 72px icon rail with tooltips): "Navigation" title and collapse button; Dashboard; COLLECTION Library, Playlists, Favorites, Reviews; SYNC & TRANSFER Downloads, Migrate, Accounts; ENRICHMENT Metadata, Lyrics. Mark "Favorites" as the active sidebar item (accent border, filled icon, aria-current="page"). Now-playing dock at the bottom: lyrics tab with the current line, card with a progress ring, artwork, "Midnight Resonance", "Kiasmos", previous / play / next (32px each) and "01:42 / 02:56".
- Status bar 48px on #0c0c0e, 32px pill buttons with 12px text: background tasks "4 active", providers "3 / 6 Providers", quality chip (Qobuz badge · "FLAC 24-bit · 96kHz"), Logs, Settings, storage "42.8 / 100 GB".
- Page header band: a rounded 16px panel on #17171a with a 1px #2c2c33 border and two soft radial accent glows (accent at 14% near the top right, 7% near the bottom left), padding 16px 20px. Inside, left: a 48px icon tile (16px radius, accent soft fill rgba(156,176,204,0.12), 1px accent border at 34%, filled 20px accent icon), then an uppercase label-sm accent eyebrow (the sidebar group), the h1 at clamp(26px,2vw,32px) weight 700 in #f2f2f5, and a one-line 12px muted subtitle. Right: actions (secondary first, one primary). The h1 is the same word as the sidebar or status bar label.
- Content container max 1440px, centered, 12-column grid.

**Base screen style (match the finished Dashboard and Library screens):**
- Tabs inside a screen: a segmented group, a 12px-radius #17171a pill track with a 1px #2c2c33 border and 4px padding; each tab is an 8px-radius button with 12px text and its count in label-sm tabular numbers, e.g. "Tracks (30,084)"; the selected tab has an accent border and #f2f2f5 text, the others muted with a transparent border.
- Quiet notices sit on one line under the tabs: a 14px muted icon, the fact, a dot, and an accent text link, e.g. "128 possible duplicates · Review in Reviews". No colored banner for information.
- Filter bar: one 12px-radius #17171a panel with a 1px #2c2c33 border, padding 8px 12px, everything on one line: a 32px search field (8px radius, #1d1d21, search icon, "⌘F" key hint), quick filter pills (8px radius, label-sm, selected one with accent border), a 20px vertical divider, 32px selects and a list/grid view toggle.
- Panels and tables: 12px-radius #17171a panels with a 1px #2c2c33 border; table header row on #1d1d21 in uppercase label-sm muted text with 0.05em tracking; rows divided by #2c2c33 hairlines, hover #1d1d21; 36px artwork with 8px radius; services as 20px round letter badges.
- KPI cards: 12px-radius #17171a cards, uppercase label-sm muted title with a 16px accent icon on the right, value in headline weight 700 with tabular numbers, a 11px muted or success detail line.
- Buttons: secondary on #1d1d21 with a 1px #2c2c33 border and #e4e4e8 text; primary filled with the accent and #111318 text; 8px radius, 12px text, 16px icon.
- States & modals gallery frames: each frame is a 12px-radius #17171a panel with a 1px #2c2c33 border, an uppercase 10px muted label with 0.05em tracking at the top left (e.g. "MODAL · DISCONNECT", "STATE · EMPTY"), and a #0c0c0e inner stage with 8px radius; modals sit on a dimmed backdrop as 12px-radius #1d1d21 cards; three frames per row on desktop.

**Tokens (restated):**
- Surfaces #0c0c0e (status bar, tracks), #111113 (header, page), #17171a (sidebar, panels), #1d1d21 (cards, rows), #26262b (inputs, popovers), #303036 (skeletons, tooltips). Text #f2f2f5 titles, #e4e4e8 body, #9b9ba4 muted, always at full opacity. Accent #9cb0cc for selection, focus, eyebrows and progress only. Hairlines #2c2c33 for dividers only; control borders #7d7d87.
- Status colors only for status: success #10b981 (synced only), warning #f0c674 (needs attention), error #ffb4ab (failed, offline). Favorite is a filled #f2f2f5 heart, never red.
- Service badges use each service's own color, with aria-label and tooltip: Spotify #1ed760, Tidal #4bdbe6, Qobuz #79a7ff, Deezer #c488f7, Apple Music #ff5574, SoundCloud #ff8a3d. Connection state is a separate status dot plus a word; "Connected" chips are neutral.
- Inter only, tabular numbers. headline clamp(22px,1.667vw,28px) weight 700; title-lg clamp(16px,1.25vw,19px); title-md clamp(13px,0.972vw,15px); body-md clamp(13px,0.972vw,14px); body-sm 12px; label-md 11px; label-sm clamp(10px,0.65vw,11px). Anything clickable is 12px or more; 10 and 11px only for metadata.
- Radius only 4 / 8 / 12 / 16 / full: 16px only for the page header band and its icon tile. Tailwind config borderRadius {sm:'4px',DEFAULT:'8px',md:'8px',lg:'12px',xl:'12px','2xl':'16px',full:'9999px'}.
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
1. **Page header:** icon favorite, eyebrow "Collection", title "Favorites", subtitle "Albums and artists you marked as favorites in your library and services". Actions: Sync favorites (secondary), split button "Download favorites" with quality menu (primary).
2. **Tabs inside this screen (role="tablist"):** Albums, Artists, each with a count badge. Favorite tracks live in Library; this screen holds albums and artists only.
3. **Filter row:** service segmented control (All services, Local, Qobuz, Tidal, Spotify) with aria-pressed, and sort.
4. **Albums grid:** tiles 160 to 240px wide, cover, two-line title, artist, service badge in its brand color, note "Tracklist not expanded" when relevant; actions Play, Add to queue, Download appear on hover and on keyboard focus within the tile.
5. **Artists grid:** round avatar (person placeholder when missing), name, album count, service badges.
6. **Download status strip:** current favorite download jobs with progress.
7. **Modal:** Download favorites (scope: tracks, albums, artists; quality; services).
8. **States:**
   - Loading: tile skeletons.
   - Empty: "No favorite albums yet · Favorite albums from your library or sync them from a service".
   - No results for a filter, with "Clear filters".
   - Error: "Could not load favorite albums" with Try again.
   - Offline service: favorites from a service that is offline stay listed with a cloud_off icon.

**Also from the app's code (checked against the source): place each text where it belongs (label, button, tooltip, toast, state or modal) and show it in the main view or as a gallery frame; every error here follows the copy-error rule:**
- DownloadJobStatusList: "Downloads started here"; "View in Downloads"
- QualitySplitButton: "Choose the quality for this download"; "Follow Settings"; "Per-service limits in Settings still apply. Tracks already queued keep their quality."; "Quality for this download"
- FavoritesView: "Already in the queue"; "Could not create the download job"; "Could not load favorite artists"; "Download album"; "Download job created"; "Failed to load album"; "Failed to queue tracks"; "Favorite albums from your library or sync them from a service."; "Favorites sections"; "Filter by service"; "Loading favorite albums…"; "Loading favorite artists…"; "No favorite albums match this filter."; "No favorite artists match this filter."; "No indexed tracks"; "Play album"; "Playback error"; "Playing album"; "Queue album for playback"; "Queued for playback"; "Source identity missing"; "· Tracklist not expanded"
