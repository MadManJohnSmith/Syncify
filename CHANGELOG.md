# Changelog

All notable changes to Syncify are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and
this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

Path to `v1.0.0` (beta exit):

### Added
- GNU General Public License v3.0 or later (`LICENSE`), `SECURITY.md`, `CHANGELOG.md`, GitHub issue/PR templates, and `docs/RELEASE_NOTES_v1.0.0_DRAFT.md`.
- Centralized Stitch design system tokens (`ui/src/styles/tokens.css`, `ui/src/design/system.ts`), shared UI primitives (`ui/src/components/ui/`), and ESLint `syncify/design-scale` enforcement across all views and components.
- Eleven runtime-switchable themes (five standard: `syncify`, `tinta`, `camaleon`, `consola`, `riso`; six service palettes) with dynamic cover-art accents adjusted for WCAG AA contrast.
- Encrypted DB credential wiring and syllable-first lyrics maximization (`syllable > word > line > plain`) across LyricsPlus V2, Kugou KRC, NetEase YRC, Spotify Color Lyrics, QQ Music, Musixmatch, LRCLIB, and Tekstowo.pl.

### Changed
- Aligned documentation (`README.md`, `README.es.md`, `docs/README.md`, `docs/README.en.md`, `docs/design-system.md`, `docs/features/lyrics.md`) with current architecture, warm-paper Riso palette, and `GPL-3.0-or-later` licensing.
- Refined the product site (`website/`) with a single unified Split Pulse + Axis Pivot intro transition, clean background (no blueprint grid), and responsive layouts for phone, tablet, and desktop.
- Migrated all views off obsolete legacy CSS aliases and removed `@custom-variant dark` from `ui/src/styles/main.css`.

### Fixed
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
