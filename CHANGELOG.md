# Changelog

All notable changes to Syncify are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and
this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added
- Censored words in new lyrics are filled in when another source has the same line uncensored. Nothing is guessed (#852).
- Instrumental breaks of 5 seconds or more show as a pause in word- and syllable-synced lyrics (#852).
- Karaoke versions use the original song's lyrics, synced only when the length matches. Instrumentals no longer search for lyrics (#852).

### Changed
- Smart playlists are worked out again every time you open one and after each sync, instead of only when their rules are saved.
- Lyrics are chosen by sync quality and how well they match the track, then uncensored text, then your source order. Lyrics of another song are rejected (#852).
- Title, artist, and credit lines are removed from new synced lyrics too, not only from plain ones (#852).

### Fixed
- The metadata weights in Settings now change the score shown in the library. With the default weights the scores stay the same (#886).
- Spotify counted every saved album twice, and one incomplete collection marked the others as partial (#889).
- When accounts could not be read, Accounts said "No services connected yet". It now shows the error, with Retry and copy (#894).
- A download whose file fails the delivery check (wrong length, ISRC or tags) now tries the next candidate, another edition or another connected service, before failing, up to three in all. If none is left, the row fails with the check's verdict instead of a missing source (#939).
- Text searches prefer the copy with the track's ISRC over one that only matches the album name or track position, so a compilation track no longer resolves to another recording (#939).
- Plain lyrics from LRCLIB, Musixmatch, and Tekstowo were saved as synced, with an invented time every 3 seconds. Fetch them again to correct saved ones (#852).
- Apple Music word-synced lyrics kept only their first line in part of the engine (#852).
- The lyrics sources dialog offers "Test" on Spotify and Musixmatch; the button could never appear (#188).

### Removed
- The legacy Python lyrics bridge and its `syncedlyrics` dependency. Nothing in the app used them (#188).

## [0.6.6] - 2026-12-21

The redesigned interface plus the fixes from the first desktop test of it. Brings migrations `0152`–`0153`.
Full release notes live in [`docs/historico/RELEASE_NOTES_v0.6.6.md`](docs/historico/RELEASE_NOTES_v0.6.6.md).

### Added
- The welcome wizard opens on a first launch with no accounts. It signs in through the same in-app login as Accounts and can be skipped.
- Animated covers for whatever is playing, downloaded or not, kept in the app cache (last 200 albums) and only when dynamic covers are on.
- The next track is prepared while the current one plays: audio, lyrics, and animated cover.
- Downloading a playlist writes `Playlists/<name>.m3u8` in the library (#874).
- Migrate transfers favorites, playlists, albums, and artists, with a dry run per source (#873).
- GNU General Public License v3.0 or later (`LICENSE`), `SECURITY.md`, `CHANGELOG.md`, GitHub issue/PR templates, and `docs/RELEASE_NOTES_v1.0.0_DRAFT.md`.
- Centralized Stitch design system tokens (`ui/src/styles/tokens.css`, `ui/src/design/system.ts`), shared UI primitives (`ui/src/components/ui/`), and ESLint `syncify/design-scale` enforcement across all views and components.
- Eleven runtime-switchable themes (five standard: `syncify`, `tinta`, `camaleon`, `consola`, `riso`; six service palettes) with dynamic cover-art accents adjusted for WCAG AA contrast.
- Encrypted DB credential wiring and syllable-first lyrics maximization (`syllable > word > line > plain`) across LyricsPlus V2, Kugou KRC, NetEase YRC, Spotify Color Lyrics, QQ Music, Musixmatch, LRCLIB, and Tekstowo.pl.

### Changed
- Every screen shares one skeleton (header, tabs, filters, content), so switching screens changes the content and not the frame. Cozy/Compact now resizes that frame and the track rows on every screen.
- Full-screen player, as in the Stitch design: on Track Metadata, Playback Queue, and Booklet the cover and track details glide to the bottom left, the controls move to the right, and the lyrics stay where they were. The bars, lyrics, and controls slide in on open; the service shows as its logo.
- Favorites and Playlists use the shared filter bar, and drop-down lists follow the theme instead of the desktop colors.
- Playback lyrics ask all enabled sources at once instead of one after another, and appear without waiting for the rest of the track details.
- Signing in to a service imports the whole account, playlists included, not only favorites.
- Aligned documentation (`README.md`, `README.es.md`, `docs/README.md`, `docs/README.en.md`, `docs/design-system.md`, `docs/features/lyrics.md`) with current architecture, warm-paper Riso palette, and `GPL-3.0-or-later` licensing.
- Refined the product site (`website/`) with a single unified Split Pulse + Axis Pivot intro transition, clean background (no blueprint grid), and responsive layouts for phone, tablet, and desktop.
- Migrated all views off obsolete legacy CSS aliases and removed `@custom-variant dark` from `ui/src/styles/main.css`.

### Fixed
- The queue skipped a track when the finished one was streaming and the next was still loading.
- Lyrics never appeared for tracks without saved lyrics: the player did not search for them and discarded the answer when asked to.
- A lyrics source that was offline or rate-limiting was set aside for a week for that track; now for ten minutes.
- Valid downloads were rejected with `duration out of tolerance` when the library had another provider's duration for the same recording (same ISRC).
- Animated covers failed or arrived late because FFmpeg read every variant of the video.
- Deezer, SoundCloud, and Apple Music sign-in windows froze in the AppImage, which was missing GStreamer plugins.
- Copy buttons could fail with `NotAllowedError`; they now have a fallback and report a failed copy.
- Qobuz resumes a cut download instead of starting over (#808).
- Downloads of a compilation track pick the artist's original release more reliably (#860, #871, #881).
- Favorite albums and artists are stored per account (#887).
- Preserved WCAG AA text contrast across Settings, Logs, Lyrics, Metadata, and Accounts surfaces and prevented unread toast loss on eviction.
- Restored track-detail drawer scrolling and kept virtual-row touch targets within row bounds in Library.
- Improved WebKitGTK accelerated-composition startup recovery handling on Linux.

## [0.6.5] - 2026-12-11

Major stabilization release on the way out of beta, bringing migrations `0135`–`0151`.
Full release notes live in [`docs/historico/RELEASE_NOTES_v0.6.5.md`](docs/historico/RELEASE_NOTES_v0.6.5.md).

### Highlights
- **Downloads**: provider priority respected before fallback, original artist release preference over compilations, fairer delivery verification gate, continuous concurrency slot replenishment, and redesigned Downloads queue.
- **Player**: sample-rate-accurate playback chaining (44.1 / 48 / 96 kHz), accurate mini-player state, "Play from here" skipping unplayable tracks, and redesigned full-screen lyrics with word/syllable fill.
- **Lyrics**: quality-first cascade (`syllable > word > line > plain`), restored LyricsPlus V2 endpoint, and `original` default language preference.
- **Library**: reversible duplicate merge preview across tracks, albums, and artists; uppercase ISRC normalization; safer empty-album handling; and preserved selection across notifications.
- **Appearance & Settings**: dynamic cover colors across all themes, card-based Services & Priorities settings, compact Accounts view, and system-browser Tidal sign-in.
- **Security**: closed findings from the 2026-12-08 audit.
