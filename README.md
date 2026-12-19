<div align="center">

<p>
  <img src="brand/svg-fijo/syncify-lockup-horizontal.svg" alt="Syncify" height="56">
</p>

## Stop renting your music library.

Connect Qobuz, Tidal, Spotify, Deezer, SoundCloud, and Apple Music in one
local-first desktop app. Download verified lossless FLAC up to 24-bit/192 kHz
from Qobuz and Tidal, play it with syllable-synced karaoke lyrics on a native
Rust audio engine, and own plain files that work in any player.

[![Release](https://img.shields.io/github/v/release/MadManJohnSmith/Syncify?style=flat-square&logo=github)](https://github.com/MadManJohnSmith/Syncify/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/MadManJohnSmith/Syncify/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/MadManJohnSmith/Syncify/actions/workflows/ci.yml)
[![License: GPL-3.0-or-later](https://img.shields.io/badge/License-GPL--3.0--or--later-blue?style=flat-square)](LICENSE)
<!-- BETA-TAG:START -->
[![Status: Public Beta](https://img.shields.io/badge/Status-Public%20Beta-b45309?style=flat-square)](#verification-and-limitations)
<!-- BETA-TAG:END -->

**[Download Latest Release](https://github.com/MadManJohnSmith/Syncify/releases/latest)**
· [Product Site](https://madmanjohnsmith.github.io/Syncify/)
· [Feature Showcase](#feature-showcase)
· [All Features](#everything-included)
· [Services](#supported-services)
· [Build from Source](#building-from-source)
· [Documentation](docs/README.en.md)
· [Español](README.es.md)

**Windows** installer & portable · **Linux** AppImage, DEB & tarball · **Zero cloud · Zero lock-in**

</div>

---

![Syncify dashboard — library overview, per-service sources and download statistics](docs/screenshots/dashboard.png)

## Why switch to Syncify?

Streaming services rent you access. When a license expires, a track gets
delisted, or you change providers, your collection goes with it. Syncify turns
fragmented streaming accounts into one permanent, auditable local library you
actually own.

- **Your library outlives every subscription.** Unify six streaming services
  and local music folders on canonical track identity (ISRC, provider IDs, and
  audio fingerprinting), with reversible merges and an explicit human review
  queue. Starring a track inside Syncify is a **local** marker: your connected
  accounts are only written to by the migration tool, not by the library view.
  Cross-service migration transfers matched tracks as **favorites on the
  destination account** — it does not rebuild your playlists over there yet.
- **Verified lossless files — never rented licenses.** Native Qobuz and Tidal
  pipelines fetch FLAC up to Hi-Res 24-bit/192 kHz, enforce a strict 320 kbps
  floor, and verify what actually lands on disk. Output is a plain folder tree
  ready for Symfonium, Plexamp, Roon, Navidrome, Jellyfin, or foobar2000.
- **Local-first, offline-ready, free & open source.** Licensed under
  `GPL-3.0-or-later` with zero Syncify cloud, SQLite in WAL mode, and encrypted
  credentials stored locally (OS keyring when available, with a `.crypto_key`
  fallback).

---

## Feature showcase

### 1. Verified lossless download engine

![Syncify verified download pipeline animation — resolve, download, verify, deliver](docs/media/syncify-verified-pipeline.gif)

Native pipelines handle each provider's delivery format — Qobuz serves direct
FLAC URLs and Tidal delivers segmented streams that the pipeline assembles —
then write tagged FLAC or MP3 files with embedded artwork and `.lrc` sidecars.

- Up to **Hi-Res 24-bit/192 kHz FLAC** with lossless-first cross-service fallback.
- **Original release preference** over compilations and strict **320 kbps floor**.
- **On-disk header verification** records the real format, bit depth, and sample rate.
- **Persistent multi-threaded queue** with continuous slot replenishment, retries,
  repair history, and **M3U / M3U8 export**.

### 2. Syllable-synced karaoke lyrics

![Syncify syllable-synced karaoke lyrics animation — smooth word fill across 12 sources](docs/media/syncify-karaoke-stage.gif)

Stop settling for static text or out-of-sync lines. Syncify runs a
quality-first cascade (`syllable > word > line > plain`) across **12
user-ordered sources over 10 networks** — including LyricsPlus V2, Kugou KRC,
NetEase YRC, Spotify Color Lyrics, Apple Music TTML, QQ Music, Musixmatch, and
LRCLIB.

- **Optional encrypted source credentials** loaded directly from SQLite.
- **Version pinning & deletion marks** so a preferred lyric never gets overwritten.
- **`.lrc` sidecar export** (including Enhanced LRC syllable-timed content) for
  external players. See [`docs/LYRICS_PROVIDER_MATRIX.md`](docs/LYRICS_PROVIDER_MATRIX.md).

### 3. Native Rust audio player & 11 runtime themes

![Syncify live runtime theme switcher animation across Syncify, Riso, Console, Ink, Tidal, and Spotify](docs/media/syncify-themes-live.gif)

Playback runs natively beside your files (`rodio + symphonia`) — not inside a
browser tab. Switch between **11 runtime themes** at any moment, including
warm-paper `riso`, monochrome `tinta`, amber `consola`, cover-tinted
`camaleon`, and six service palettes calibrated for WCAG AA contrast.

- **Gapless playback, crossfade, ReplayGain, AGC, and parametric EQ**.
- **Accurate sample-rate chaining** (44.1 / 48 / 96 kHz).
- **Full-screen stage** with digital `.pdf` booklets, animated WebP/MP4 covers,
  system tray controls, and **MPRIS / D-Bus** integration on Linux.

### 4. See the real desktop app

| | |
|---|---|
| ![Library — unified catalog table](docs/screenshots/library.png) | ![Word-synced lyrics with the built-in player](docs/screenshots/lyrics.png) |
| *Virtualized catalog browser across every service* | *Synced lyrics inside the app, saved as `.lrc` sidecars* |
| ![Downloads — queue with threads and retries](docs/screenshots/downloads.png) | ![Six services connected during onboarding](docs/screenshots/services.png) |
| *Multi-threaded download queue with real verification* | *One login per service, aggregated library* |

---

## Everything included

Every capability shipped in Syncify today — headline engines and everyday
power-user tools alike:

| Area | Included features |
|---|---|
| **Library & Organization** | Multi-account per service (isolated webview sessions) · Local music folder import & sync · Canonical track identity (ISRC, provider IDs, Chromaprint/AcoustID audio hash) · Virtualized browser (tracks, albums, artists, duplicates) · Instant tab switching & Cozy/Compact density toggle · Track provenance & raw tag inspector · Duplicate clusters with reversible merges · Human identity review queue (`/reviews`) · Evidence-based quarantine & recovery · Smart playlists v2 (nested `AND`/`OR` rules + live preview) · Remote playlist conflict modes (*Provider wins* / *Editable* / *Local wins*) · Opt-in two-way playlist push · Near-duplicate playlist detector · M3U / M3U8 playlist export |
| **Downloads & Audio Integrity** | Native Qobuz & Tidal lossless pipelines · Edition-selection contracts (ED-01…04) · Entitled per-account routing · Configurable concurrency & exponential backoff retries · Repair history log · Non-destructive FLAC VorbisComment tagging (`METADATA_BLOCK_PICTURE` + animated WebP recovery) · High-res & animated cover art sidecars · Automatic digital `.pdf` booklet fetching |
| **Metadata & Enrichment** | Background enrichment worker (MusicBrainz, Last.fm, AcoustID) · Multi-value artists · Country, language & genre scoring · BPM, musical key & energy metadata · Batch metadata editor with protected manual fields · Per-role credits & container tag inspection |
| **Migration & Sync** | Cross-service ISRC & metadata matching · Interactive review for ambiguous matches · Resumable rate-limited batches · Migration journal & best-effort undo · Configurable import-only sync scheduler · Single-playlist refresh without full account sweeps |
| **Player & Themes** | Native Rust engine (`rodio + symphonia`) · Docked mini-player & full-screen stage · Gapless, crossfade, ReplayGain, AGC & parametric EQ · 44.1 / 48 / 96 kHz sample-rate chaining · Virtualized 30,000+ track queue · Syllable/word/line karaoke lyrics · Digital `.pdf` booklet viewer · Animated WebP/MP4 covers · Tray & MPRIS/D-Bus controls · 11 runtime themes + dynamic cover-art tinting |
| **Backup, Security & Platform** | Backup manifest v2 (settings & account metadata, secrets excluded) · Encrypted SQLite credentials (OS keyring + mode-`0600` `.crypto_key` fallback) · 145+ SQLite migrations in WAL mode · Global quick search & keyboard shortcuts · Structured file & in-app logs viewer · Linux WebKitGTK startup rendering recovery · Bundled `ffmpeg`, `ffprobe`, `fpcalc`, GStreamer plugins (AppImage) & private Python runtime |

---

## Supported services

| Service | Lossless Download | Favorites | Albums/Artists | Playlists | History | Migration target |
|---|---|---|---|---|---|---|
| **Qobuz** | ✓ FLAC / Hi-Res | ✓ | ✓ | ✓ | ✓ | ✓ |
| **Tidal** | ✓ FLAC / Hi-Res | ✓ | ✓ | ✓ | ✓ | ✓ |
| **Spotify** | — ⁽⁴⁾ | ✓ | ✓ | ✓ | ✓ | ✓ |
| **Deezer** | — ⁽⁴⁾ | ✓ | ✓ | ✓ | — ⁽¹⁾ | ✓ |
| **SoundCloud** | — ⁽⁴⁾ | ✓ | ✓ ⁽²⁾ | — ⁽¹⁾ | — ⁽¹⁾ | ✓ |
| **Apple Music** | — ⁽⁴⁾ | ✓ ⁽³⁾ | ✓ ⁽³⁾ | ✓ | — | ✓ |

⁽¹⁾ Not exposed by the provider's public API — Syncify warns instead of pretending.<br>
⁽²⁾ Derived from each like's publisher metadata; the API has no favorites-albums endpoint.<br>
⁽³⁾ Apple Music imports through its own ISRC-faithful importer (storefront configurable); the unified-engine path is documented in the parity matrix.<br>
⁽⁴⁾ These services do not offer a direct downloadable stream. Matched tracks route to Qobuz or Tidal (or an Amazon Music fallback via SongLink); missing sources are reported explicitly.

See the row-by-row truth in [`docs/MATRIZ_PARIDAD_IMPORTACION.md`](docs/MATRIZ_PARIDAD_IMPORTACION.md).

## How it works

1. **Connect an account.** Per-service browser login/OAuth saves encrypted credentials in Syncify's local SQLite profile.
2. **Import.** The Rust engine paginates each API, resolves canonical identity (ISRC, provider IDs), and commits transactionally to SQLite.
3. **Download.** Qobuz serves direct FLAC URLs and Tidal delivers segmented streams that the pipeline assembles, then writes tagged FLAC/MP3 files with covers and lyrics and verifies each file on disk.
4. **Play anywhere.** Plain folder trees and sidecars with zero database lock-in — ready for Symfonium, Plexamp, Roon, Navidrome, Jellyfin, or foobar2000.

Built with **Tauri 2**, **Rust** (8 focused workspace crates in [`crates/`](crates/README.md)), **Vue 3**, **SQLite** (**145+ SQL migrations** under `src-tauri/migrations/`), and small audited Python bridges (Playwright, Mutagen, AcoustID).

### Interactive architecture diagrams

Click any card to open the interactive diagram (hover, pan, and zoom).

<table width="100%">
<tr>
  <td width="50%" valign="top">
    <a href="https://madmanjohnsmith.github.io/Syncify/docs/diagrams/user-journey.en.html"><img src="docs/diagrams/user-journey.en.png" alt="From account to music" width="100%"></a>
    <p align="center"><a href="https://madmanjohnsmith.github.io/Syncify/docs/diagrams/user-journey.en.html"><b>From account to music</b></a></p>
  </td>
  <td width="50%" valign="top">
    <a href="https://madmanjohnsmith.github.io/Syncify/docs/diagrams/download-journey.en.html"><img src="docs/diagrams/download-journey.en.png" alt="What a download does" width="100%"></a>
    <p align="center"><a href="https://madmanjohnsmith.github.io/Syncify/docs/diagrams/download-journey.en.html"><b>What a download does</b></a></p>
  </td>
</tr>
<tr>
  <td width="50%" valign="top">
    <a href="https://madmanjohnsmith.github.io/Syncify/docs/diagrams/library-care.en.html"><img src="docs/diagrams/library-care.en.png" alt="Your library, cared for" width="100%"></a>
    <p align="center"><a href="https://madmanjohnsmith.github.io/Syncify/docs/diagrams/library-care.en.html"><b>Your library, cared for</b></a></p>
  </td>
  <td width="50%" valign="top">
    <a href="https://madmanjohnsmith.github.io/Syncify/docs/diagrams/architecture.en.html"><img src="docs/diagrams/architecture.en.png" alt="Under the hood" width="100%"></a>
    <p align="center"><a href="https://madmanjohnsmith.github.io/Syncify/docs/diagrams/architecture.en.html"><b>Under the hood</b></a></p>
  </td>
</tr>
</table>

## Installation

Grab the latest build from [**Releases**](https://github.com/MadManJohnSmith/Syncify/releases):

| Platform | Files |
|---|---|
| **Windows** | `Syncify_*_x64-setup.exe` (installer) · `Syncify-Windows-Portable.zip` |
| **Linux** | `*.AppImage` · `*.deb` · `Syncify-Linux-x86_64.tar.gz` |

Both platforms bundle `ffmpeg`, `ffprobe`, `fpcalc` (Chromaprint), minimal GStreamer plugins (Linux AppImage), and a private Python runtime for service bridges — no extra setup required.

- **Logins differ by service:** Qobuz, Deezer, SoundCloud, and Apple Music sign in inside Syncify's window. Tidal signs in through your system browser (paste the final redirect URL back). Spotify uses the app's window and requires **your own Spotify API Client ID and Client Secret**.
- **Linux AppImage:** needs FUSE 2 (`libfuse2t64` on Ubuntu 24.04+), or run with `--appimage-extract-and-run` (or use the DEB/tarball).
- **Linux audio:** uses ALSA; on PipeWire-only systems install `pipewire-alsa`.
- **Windows SmartScreen:** installers are not code-signed yet; choose *More info* → *Run anyway*.

Service credentials are encrypted inside Syncify's SQLite database in your local app profile. The encryption key lives in your OS keyring (Windows Credential Manager or Linux Secret Service) when available, and falls back to a `.crypto_key` file (mode `0600`, in your user config folder, apart from the database) when it is not. See [`src-tauri/binaries/README.md`](src-tauri/binaries/README.md) for local production builds.

## FAQ

<details>
<summary><b>Does my library survive uninstalling Syncify?</b></summary>

Yes. Downloads are plain FLAC/MP3 files in normal folders with covers and `.lrc` sidecars. Symfonium, Plexamp, Roon, Navidrome, Jellyfin, and foobar2000 read them directly with no lock-in.

</details>

<details>
<summary><b>Where do my service credentials live?</b></summary>

Encrypted inside Syncify's SQLite database in your app profile. The encryption key is kept in your OS keyring when available; otherwise it falls back to a `.crypto_key` file with `0600` permissions in your user config folder, kept apart from the database.

</details>

<details>
<summary><b>Can I download directly from Spotify, Deezer, SoundCloud, or Apple Music?</b></summary>

No. Those services do not expose a downloadable stream. Syncify routes matched tracks to Qobuz or Tidal (or an Amazon Music fallback via SongLink) and explicitly reports any track with no available source.

</details>

<details>
<summary><b>What quality can I expect?</b></summary>

Up to Hi-Res 24-bit/192 kHz FLAC when the account and catalog support it. On Qobuz→Tidal cross-service fallback, lossless tiers are tried before lossy ones, and anything below 320 kbps is rejected. Every file is verified on disk.

</details>

<details>
<summary><b>Is there a macOS build?</b></summary>

No. Windows (x64) and Linux (x86_64) are the supported platforms.

</details>
<!-- BETA-TAG:START -->
<details>
<summary><b>Is Syncify still in beta?</b></summary>

Yes — the latest tagged stabilization build is [v0.6.5](https://github.com/MadManJohnSmith/Syncify/releases/tag/v0.6.5) while the final beta-exit checklist runs (`v1.0.0` draft notes in [`docs/RELEASE_NOTES_v1.0.0_DRAFT.md`](docs/RELEASE_NOTES_v1.0.0_DRAFT.md)).

</details>
<!-- BETA-TAG:END -->

### Verification and limitations

<!-- BETA-TAG:START -->
Latest tagged build: [v0.6.5](https://github.com/MadManJohnSmith/Syncify/releases/tag/v0.6.5) (2026-12-11); notes in [`docs/historico/RELEASE_NOTES_v0.6.5.md`](docs/historico/RELEASE_NOTES_v0.6.5.md).
<!-- BETA-TAG:END -->
The release gate only tags commits with green CI. What neither the release nor green CI proves:

- **Graphical session:** UI, audio, tray, and MPRIS/D-Bus run in automated virtual E2E sessions (Xvfb, private PipeWire and D-Bus), and the maintainer uses the app on Linux. Window-manager quirks and real Windows desktop usage remain unverified (#149).
- **Live network paths:** Spotify and Tidal sign-in, sync, and Tidal/Qobuz FLAC downloads were exercised with real accounts on Linux. **Not yet re-verified with real accounts after the latest release:** Deezer, SoundCloud, and Apple Music.
- **Lyrics endpoints:** The 12-source catalog was probed without credentials on 2026-11-14 ([lyrics matrix](docs/LYRICS_PROVIDER_MATRIX.md) §4). Credential-dependent sources and Tidal's native lyrics endpoint remain unconfirmed (#182).
- **Ignored Rust tests:** The 16 ignored tests — requiring live network, credentials, runtime SQLite DBs, physical storage, or wall-clock timing — are excluded from CI.
- **Windows:** Cross-checks for `x86_64-pc-windows-msvc` are not run on this host, though CI builds the Windows installers.

## Building from source

Requirements: **Rust** (stable), **Node.js 20+**, **Python 3.11+**, and `ffmpeg`, `flac`, and `fpcalc` on `PATH`. On Linux, install the native libraries listed in `scripts/install_native_deps.sh`:

```bash
git clone https://github.com/MadManJohnSmith/Syncify.git
cd Syncify

npm install
cd ui && npm ci && cd ..

python3 -m venv .venv
source .venv/bin/activate
pip install -r scripts/requirements.txt
playwright install chromium

npm run dev     # development with hot UI reload
npm run build   # production bundle for your OS
```

## Documentation

| Document | Purpose |
|---|---|
| [`docs/README.en.md`](docs/README.en.md) | Complete documentation index (Spanish: [`docs/README.md`](docs/README.md)) |
| [`docs/RELEASE_NOTES_v1.0.0_DRAFT.md`](docs/RELEASE_NOTES_v1.0.0_DRAFT.md) | Draft `v1.0.0` release notes and beta-tag removal checklist |
| [`docs/CHECKLIST_SALIDA_BETA.md`](docs/CHECKLIST_SALIDA_BETA.md) | Desktop beta-exit walkthrough checklist (ES) |
| [`CHANGELOG.md`](CHANGELOG.md) | Version history (Keep a Changelog) |
| [`SECURITY.md`](SECURITY.md) | Private vulnerability reporting & credential storage |
| [`CONTRIBUTING.md`](CONTRIBUTING.md) | Verification commands, CI paths, and docs gates |
| [`GLOSSARY.md`](GLOSSARY.md) | Domain vocabulary (track vs. source vs. edition) |
| [`brand/README.md`](brand/README.md) | Official logos, fonts, and design tokens |
| [`website/index.html`](website/index.html) | Product site (published via GitHub Pages) |

## Contributing

Fork the repository, create a focused branch, and open a PR against `main` — the integration branch CI runs on and releases are cut from. See [`CONTRIBUTING.md`](CONTRIBUTING.md) for required checks. For bugs, use the issue template without credentials or tokens; for security issues, see [`SECURITY.md`](SECURITY.md).

If Syncify helps you take back control of your music, consider starring the repository or opening a thread in [Discussions](https://github.com/MadManJohnSmith/Syncify/discussions).

## License

Free software under the **GNU General Public License v3.0 or later (`GPL-3.0-or-later`)**. See [`LICENSE`](LICENSE).
