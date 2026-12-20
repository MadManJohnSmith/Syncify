<div align="center">

<p>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="brand/svg-fijo/syncify-lockup-horizontal.svg">
    <source media="(prefers-color-scheme: light)" srcset="brand/svg-fijo/syncify-lockup-horizontal-light.svg">
    <img alt="Syncify" src="brand/svg-fijo/syncify-lockup-horizontal.svg" height="56">
  </picture>
</p>

**Unify your streaming libraries and download verified lossless FLAC on desktop.**

Free and open source for Windows and Linux. Connects six streaming services and local folders in one local-first SQLite library, downloads FLAC up to 24-bit/192 kHz from Qobuz and Tidal, and plays it with syllable-synced lyrics.

[![Release](https://img.shields.io/github/v/release/MadManJohnSmith/Syncify?style=flat-square&logo=github)](https://github.com/MadManJohnSmith/Syncify/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/MadManJohnSmith/Syncify/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/MadManJohnSmith/Syncify/actions/workflows/ci.yml)
[![License: GPL-3.0-or-later](https://img.shields.io/badge/License-GPL--3.0--or--later-blue?style=flat-square)](LICENSE)
<!-- BETA-TAG:START -->
[![Status: Public Beta](https://img.shields.io/badge/Status-Public%20Beta-b45309?style=flat-square)](#verification-and-limitations)
<!-- BETA-TAG:END -->

[**Download**](https://github.com/MadManJohnSmith/Syncify/releases/latest)
· [Product site](https://madmanjohnsmith.github.io/Syncify/)
· [What it does](#what-it-does)
· [Supported services](#supported-services)
· [Install](#install)
· [Documentation](docs/README.en.md)
· [Español](README.es.md)

</div>

![Syncify dashboard showing library overview, per-service sources, and download statistics](docs/screenshots/dashboard.png)

## Who it's for

- **Listeners split across services.** Keep saved tracks, albums, artists, and playlists from Spotify, Qobuz, Tidal, Deezer, SoundCloud, Apple Music, and local folders in one searchable catalog.
- **Offline and hi-res collectors.** Build plain FLAC/MP3 folders with tags, covers, and `.lrc` sidecars ready for Symfonium, Plexamp, Roon, Navidrome, Jellyfin, or foobar2000.
- **People switching providers.** Match saved libraries across services by ISRC and metadata with an explicit review step before writing changes.

## Where it stands

| Metric | Live in repo |
|---|---|
| Services | 6 streaming services + local folders |
| Lyrics cascade | 12 user-ordered sources across 10 networks |
| Runtime themes | 11 palettes (WCAG-checked contrast, incl. warm-paper `riso`) |
| Schema | 145 SQLite migrations (local WAL database) |
| Automated checks | 401 Rust test targets, 226 UI test files, 333 Python tests, 30 offline E2E scenario modules |

## Why Syncify?

| | Syncify | Streaming apps and cloud transfer tools |
|---|---|---|
| Cost | Free under GPL-3.0-or-later | Monthly fees or per-transfer limits |
| Your files | Plain FLAC/MP3 folders with artwork and `.lrc` sidecars | Cached DRM streams or database lock-in |
| Audio quality | Verified on disk after download | Unverified or re-encoded streams |
| Data and credentials | Local SQLite database; no Syncify cloud | Accounts and history on third-party servers |
| Source code | Open and auditable | Closed |

## What it does

<table>
  <tr>
    <td width="33%" align="center" valign="top">
      <img src="docs/media/syncify-verified-pipeline.gif" alt="Syncify verified download pipeline animation" width="100%">
      <br><sub><b>Verified lossless downloads.</b> Direct FLAC from Qobuz and segmented Tidal assembly up to 24-bit/192 kHz, verified on disk.</sub>
    </td>
    <td width="33%" align="center" valign="top">
      <img src="docs/media/syncify-karaoke-stage.gif" alt="Syncify syllable-synced karaoke lyrics animation" width="100%">
      <br><sub><b>Syllable-synced karaoke lyrics.</b> <code>syllable &gt; word &gt; line &gt; plain</code> cascade across 12 sources, saved as Enhanced LRC <code>.lrc</code> files.</sub>
    </td>
    <td width="33%" align="center" valign="top">
      <img src="docs/media/syncify-themes-live.gif" alt="Syncify runtime theme switcher animation" width="100%">
      <br><sub><b>Native Rust player &amp; 11 themes.</b> Gapless <code>rodio + symphonia</code> playback, EQ, booklets, MPRIS, and live palettes.</sub>
    </td>
  </tr>
</table>

| Area | Highlights |
|---|---|
| **Library** | Multi-account isolated sessions, local folder import, canonical identity (ISRC, AcoustID), virtualized 30,000+ track browser, reversible duplicate merges, review queue (`/reviews`), smart playlists v2 |
| **Downloads** | Native Qobuz and Tidal engines, edition-selection rules, 320 kbps floor, format/bit-depth verification on disk, non-destructive FLAC tagging, HD covers, `.pdf` booklets |
| **Lyrics & Metadata** | 12-source syllable-first cascade with encrypted optional credentials, MusicBrainz / Last.fm / AcoustID enrichment, BPM/key/energy, protected manual fields |
| **Migration & Sync** | Cross-service ISRC matching, ambiguous-match review, resumable rate-limited batches, migration journal with best-effort undo, import-only sync scheduler |
| **Player & Platform** | Native Rust audio engine, full-screen stage, 11 themes, Cozy/Compact density, backup manifest v2 (no secrets), structured logs, bundled `ffmpeg`/`ffprobe`/`fpcalc` and Python runtime |

<details>
<summary>Full list of included features</summary>

- **Library:** multi-account isolated sessions, local folder import, canonical identity (ISRC, provider IDs, Chromaprint/AcoustID), virtualized browser (tracks, albums, artists, duplicates), Cozy/Compact density, reversible duplicate merges, human review queue (`/reviews`), quarantine, smart playlists v2 (`AND`/`OR`), remote playlist conflict modes, opt-in two-way playlist push, near-duplicate playlist detector, M3U/M3U8 export.
- **Downloads:** native Qobuz and Tidal pipelines, edition-selection contracts (ED-01..ED-04), entitled account routing, configurable concurrency and retries, repair history, non-destructive FLAC VorbisComment tagging (`METADATA_BLOCK_PICTURE` + animated WebP recovery), high-res covers, automatic `.pdf` booklets.
- **Lyrics:** LyricsPlus V2, Kugou KRC, NetEase YRC, Spotify, Apple Music TTML, QQ Music, Musixmatch, LRCLIB, and more; version pinning, deletion marks, optional SQLite-encrypted credentials, and `.lrc` sidecars with Enhanced LRC timing.
- **Metadata:** background enrichment (MusicBrainz, Last.fm, AcoustID), multi-value artists, country/language/genre scoring, BPM/key/energy, per-role credits, raw container tag inspection, batch editor with protected manual fields.
- **Player & Platform:** gapless playback, crossfade, ReplayGain, AGC, parametric EQ, 44.1/48/96 kHz sample-rate chaining, mini-player and full-screen stage, `.pdf` booklet viewer, animated WebP/MP4 covers, tray controls, MPRIS/D-Bus on Linux, Linux WebKitGTK startup rendering recovery, minimal GStreamer plugins (AppImage).

</details>

<details>
<summary>Desktop screenshots</summary>

| | |
|---|---|
| ![Library view showing unified catalog table](docs/screenshots/library.png) | ![Lyrics view with word-synced playback](docs/screenshots/lyrics.png) |
| *Virtualized catalog browser across every service* | *Synced lyrics inside the player and as `.lrc` sidecars* |
| ![Downloads view with multi-threaded queue](docs/screenshots/downloads.png) | ![Accounts view showing connected streaming services](docs/screenshots/services.png) |
| *Multi-threaded queue with verification and retries* | *Isolated logins per service and account* |

</details>

## Supported services

| Service | Library & playlists | Lossless download | Migration | Sign-in |
|---|---|---|---|---|
| **Qobuz** | Favorites, albums, artists, playlists, history | FLAC / Hi-Res | Source & target | In-app window |
| **Tidal** | Favorites, albums, artists, playlists, history | FLAC / Hi-Res | Source & target | System browser (paste redirect URL) |
| **Spotify** | Favorites, albums, artists, playlists, history | Routed ⁽³⁾ | Source & target | In-app window + own API Client ID & Secret |
| **Deezer** | Favorites, albums, artists, playlists | Routed ⁽³⁾ | Source & target | In-app window |
| **SoundCloud** | Favorites, derived albums ⁽¹⁾ | Routed ⁽³⁾ | Source & target | In-app window |
| **Apple Music** | Favorites, albums, artists ⁽²⁾, playlists | Routed ⁽³⁾ | Source & target | In-app window |

⁽¹⁾ SoundCloud's public API has no favorites-albums or history endpoints; albums come from each like's publisher metadata.<br>
⁽²⁾ Apple Music uses its own ISRC-faithful importer with a configurable storefront.<br>
⁽³⁾ No direct downloadable stream. Matched tracks route to Qobuz or Tidal (or an Amazon Music fallback via SongLink), and tracks without a source are reported explicitly.

Full per-stage status: [`docs/MATRIZ_PARIDAD_IMPORTACION.md`](docs/MATRIZ_PARIDAD_IMPORTACION.md).

## Install

Download from [**Releases**](https://github.com/MadManJohnSmith/Syncify/releases):

| Platform | Files |
|---|---|
| **Windows (x64)** | `Syncify_*_x64-setup.exe` (installer), `Syncify-Windows-Portable.zip` |
| **Linux (x86_64)** | `*.AppImage`, `*.deb`, `Syncify-Linux-x86_64.tar.gz` |

Both builds bundle `ffmpeg`, `ffprobe`, `fpcalc`, and a private Python runtime. The Linux AppImage also bundles minimal GStreamer plugins.

- **Linux AppImage:** requires FUSE 2 (`libfuse2t64` on Ubuntu 24.04+). Alternatively run with `--appimage-extract-and-run`, or use the `.deb` or tarball.
- **Linux audio:** uses ALSA; install `pipewire-alsa` on PipeWire-only systems.
- **Windows SmartScreen:** installers are not code-signed yet. Choose *More info*, then *Run anyway*.
- **Credentials:** encrypted inside Syncify's local SQLite database. The encryption key lives in your OS keyring when available, and falls back to a `.crypto_key` file (mode `0600`, in your user config folder, separate from the database) when it is not.

### Quick start

1. **Install** the Windows setup/portable or Linux AppImage/`.deb`/tarball from Releases.
2. **Connect an account** in **Accounts** (add Qobuz or Tidal for native lossless downloads; Spotify also asks for your own API Client ID & Secret).
3. **Sync and download** your saved tracks into plain FLAC/MP3 folders with embedded tags, covers, and `.lrc` sidecars.

### Building from source

Requires **Rust** (stable), **Node.js 20+**, **Python 3.11+**, and `ffmpeg`, `flac`, and `fpcalc` on `PATH`. On Linux, install the native libraries listed in `scripts/install_native_deps.sh`.

```bash
git clone https://github.com/MadManJohnSmith/Syncify.git
cd Syncify
npm install && (cd ui && npm ci)
python3 -m venv .venv && source .venv/bin/activate
pip install -r scripts/requirements.txt && playwright install chromium
npm run dev     # development with hot UI reload
npm run build   # production bundle for your OS
```

## Known gaps

- **Local stars and migration scope:** Starring a track in Syncify is a local marker. Connected accounts are only written to by the migration tool, not by the library view. Cross-service migration transfers matched tracks as favorites on the destination account and does not rebuild your playlists there yet.
- **Downloads need Qobuz or Tidal:** Tracks from Spotify, Deezer, SoundCloud, or Apple Music only download when matched on Qobuz, Tidal, or SongLink fallback (see [Supported services](#supported-services)).
- **Desktop platforms:** Windows (x64) and Linux (x86_64) only. No macOS build.

### Verification and limitations

<!-- BETA-TAG:START -->
Latest tagged build: [v0.6.5](https://github.com/MadManJohnSmith/Syncify/releases/tag/v0.6.5) (2026-12-11); notes in [`docs/historico/RELEASE_NOTES_v0.6.5.md`](docs/historico/RELEASE_NOTES_v0.6.5.md).
<!-- BETA-TAG:END -->

The release gate only tags commits with green CI. What neither a release nor green CI proves:

- **Graphical session:** UI, audio, tray, and MPRIS/D-Bus run in automated virtual E2E sessions (Xvfb, private PipeWire and D-Bus), and the maintainer uses the app on Linux. Window-manager quirks and real Windows desktop usage remain unverified (#149).
- **Live network paths:** Spotify and Tidal sign-in, sync, and Tidal/Qobuz FLAC downloads were exercised with real accounts on Linux. Deezer, SoundCloud, and Apple Music have not been re-verified with real accounts after the latest release.
- **Lyrics endpoints:** The 12-source catalog was probed without credentials on 2026-11-14 ([lyrics matrix](docs/LYRICS_PROVIDER_MATRIX.md) §4). Credential-dependent sources and Tidal's native lyrics endpoint remain unconfirmed (#182).
- **Ignored Rust tests:** The 16 ignored tests require live network, credentials, runtime SQLite DBs, physical storage, or wall-clock timing and are excluded from CI.
- **Windows builds:** Cross-checks for `x86_64-pc-windows-msvc` do not run on the maintainer's Linux host; CI builds the Windows installers.

## Where it's headed

- **Next:** finish the desktop beta-exit walkthrough ([`docs/CHECKLIST_SALIDA_BETA.md`](docs/CHECKLIST_SALIDA_BETA.md)) and cut `v1.0.0`.
- **More download adapters:** live re-verification and native Rust download paths for Deezer, SoundCloud, and remaining providers.
- **Richer migration and automation:** preserving playlist structure across services, automatic triggers (auto-download new favorites, playlist watchers), and planned download-flow upgrades.
- **Localization:** UI internationalization after `v1.0.0`.

Deferred scope: [`docs/PLAN_MEJORA_POST_BETA.md`](docs/PLAN_MEJORA_POST_BETA.md) and [`docs/adr/0002-alcance-beta.md`](docs/adr/0002-alcance-beta.md).

## Documentation

- [Documentation index](docs/README.en.md) (Spanish: [docs/README.md](docs/README.md))
- Diagrams: [User journey](https://madmanjohnsmith.github.io/Syncify/docs/diagrams/user-journey.en.html), [Download pipeline](https://madmanjohnsmith.github.io/Syncify/docs/diagrams/download-journey.en.html), [Library care](https://madmanjohnsmith.github.io/Syncify/docs/diagrams/library-care.en.html), [Architecture](https://madmanjohnsmith.github.io/Syncify/docs/diagrams/architecture.en.html)
- [Draft v1.0.0 release notes](docs/RELEASE_NOTES_v1.0.0_DRAFT.md), [Changelog](CHANGELOG.md), [Security](SECURITY.md), [Contributing](CONTRIBUTING.md)
- [Glossary](GLOSSARY.md), [Workspace crates](crates/README.md), [Brand assets](brand/README.md)

## Contributing

Open a PR against `main`, the branch CI runs on and releases are cut from. See [`CONTRIBUTING.md`](CONTRIBUTING.md) for required checks, [`SECURITY.md`](SECURITY.md) for private vulnerability reporting, and [Discussions](https://github.com/MadManJohnSmith/Syncify/discussions) for questions.

## License

Copyright © 2026 Alan Daniel Salas Parada. Free software under [GPL-3.0-or-later](LICENSE). Spotify, Qobuz, Tidal, Deezer, SoundCloud, and Apple Music are trademarks of their respective owners; Syncify is not affiliated with or endorsed by any of them.
