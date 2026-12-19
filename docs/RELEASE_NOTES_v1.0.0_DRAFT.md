# Syncify v1.0.0 — Release Notes (DRAFT)

> **Estado / Status:** `DRAFT — pending final desktop checklist & Stitch screenshots`.
> Do not publish until every item in the pre-tag checklist below is signed off on
> the final release candidate AppImage / Windows installer.

Syncify `v1.0.0` marks the exit from beta: a local-first music library app for
Windows and Linux combining unified multi-service imports, verified Hi-Res/FLAC
downloads, syllable-synced karaoke lyrics, a native Rust audio player, and a
centralized Stitch design system across eleven runtime themes.

## Highlights

### Library & Deduplication
- Unified catalog across Qobuz, Tidal, Spotify, Deezer, SoundCloud, Apple Music,
  and local music folders with canonical track identity and reversible merges.
- Virtualized track, album, and artist browsing with persistent filters,
  server-side pagination, and fast tab switching.
- Human review queue (`/reviews`) for ambiguous identities so uncertain matches
  never merge silently.

### Verified Downloads
- Native lossless download pipelines for Qobuz (direct FLAC) and Tidal
  (assembled segmented streams) with strict cross-service fallback and
  320 kbps floor enforcement.
- Original artist release preference over compilations, continuous concurrency
  slot replenishment, delivery verification on disk, and recoverable queues
  across restarts.

### Syllable-Synced Karaoke Lyrics
- Quality-first automatic resolution (`syllable > word > line > plain`) across
  12 user-ordered sources over 10 networks (including Apple Music TTML,
  LyricsPlus V2, NetEase YRC, Spotify Color Lyrics, Kugou KRC, QQ Music,
  Musixmatch, LRCLIB, UltraStar, and Tekstowo.pl).
- Optional encrypted source credentials loaded directly from SQLite and
  `original` default language preference so multilingual libraries are not
  discarded.
- Smooth syllable/word karaoke fill inside the full-screen player and clean
  `.lrc` sidecar export (including Enhanced LRC syllable-timed content) respecting user deletion marks and pinned
  versions.

### Native Player & Desktop Integration
- Built-in native Rust audio engine (`crates/syncify-player`) supporting
  gapless playback, crossfade, ReplayGain, parametric EQ, and accurate
  sample-rate chaining (44.1 / 48 / 96 kHz).
- System media integration (MPRIS/D-Bus on Linux) and tray controls.

### Stitch Design System & 11 Themes
- Centralized tokens (`ui/src/styles/tokens.css`, `ui/src/design/system.ts`) and
  shared UI primitives (`ui/src/components/ui/`) enforced across every screen.
- Five standard themes (`syncify`, `tinta`, `camaleon`, `consola`, `riso` aligned
  with the warm-paper risograph palette) plus six service palettes, with WCAG
  AA contrast verification and dynamic cover-art tinting.
- Hardened Linux startup rendering recovery for WebKitGTK accelerated
  composition.

### Open-Source Licensing & Security
- Syncify is now licensed under the **GNU General Public License v3.0 or later**
  ([`LICENSE`](../LICENSE)).
- Added [`SECURITY.md`](../SECURITY.md), [`CHANGELOG.md`](../CHANGELOG.md), and
  structured GitHub issue/PR templates under `.github/`.

## Pre-tag checklist (required before cutting `v1.0.0`)

- [ ] Complete Wave 2 Stitch layout rebuilds and insert the 17 original official
  service logos across the app.
- [ ] Run every walkthrough in
  [`docs/CHECKLIST_SALIDA_BETA.md`](CHECKLIST_SALIDA_BETA.md) on the final
  candidate desktop build (and record candidate commit + date).
- [ ] Capture fresh real-app screenshots with `scripts/capture_screenshots.py`
  and verify no personal data, tokens, or emails are visible.
- [ ] Verify green CI across all required Ubuntu and Windows checks (Rust,
  Frontend, Python, E2E) on the release commit.
- [ ] Bump version to `1.0.0` in `src-tauri/tauri.conf.json`,
  `src-tauri/Cargo.toml`, and `ui/package.json` (plus `Cargo.lock` and
  `ui/package-lock.json`).
- [ ] Move `[Unreleased]` entries in `CHANGELOG.md` under `[1.0.0] - <date>` and
  remove this draft banner.

## Beta Tag Removal Checklist (strip before cutting `v1.0.0`)

Every temporary beta indicator is wrapped in `<!-- BETA-TAG:START --> ... <!-- BETA-TAG:END -->`
so official `v1.0.0` can remove them cleanly without rewriting layout or copy:

- [ ] [`README.md`](../README.md): remove the 3 `BETA-TAG` blocks (Public Beta
  badge, beta FAQ `<details>`, and `v0.6.5` line under Verification and
  limitations).
- [ ] [`README.es.md`](../README.es.md): remove the 3 `BETA-TAG` blocks (Beta
  pública badge, beta FAQ `<details>`, and `v0.6.5` line under Verificación y
  limitaciones).
- [ ] [`website/index.html`](../website/index.html): remove the `BETA-TAG`
  block (`<span class="beta-tag">[BETA]</span>` inside the hero eyebrow).
- [ ] External profile repo `MadManJohnSmith/MadManJohnSmith`: remove the
  "taking Syncify out of beta" line in `terminal.svg` and refine the Syncify
  spotlight copy to match the official `v1.0.0` launch.
- [ ] Confirm zero remaining markers with:

```bash
git grep -n "BETA-TAG" -- ':!docs/RELEASE_NOTES_v1.0.0_DRAFT.md'
```

