<div align="center">

<p>
  <img src="brand/svg-fijo/syncify-lockup-horizontal.svg" alt="Syncify" height="52">
</p>

**Your entire music library. Maximum quality. Under your control.**

Connect Qobuz, Tidal, Spotify, Deezer, SoundCloud and Apple Music. Import
your library, download it in the best quality available, and keep a
perfectly organized local library of real files, ready for Symfonium,
Plexamp, Roon or any player you love.

[English](README.md) · [Español](README.es.md)

**[⬇ Download Latest Release](https://github.com/MadManJohnSmith/Syncify/releases/latest)**
· [Product Site](https://madmanjohnsmith.github.io/Syncify/)
· [Build from Source](#building-from-source)
· [Documentation](docs/README.en.md)

> **Release status (2026-12-19):** The latest published build is
> [Syncify v0.6.5](https://github.com/MadManJohnSmith/Syncify/releases/tag/v0.6.5),
> a stabilization release on the way out of beta (`v1.0.0` draft notes in
> [`docs/RELEASE_NOTES_v1.0.0_DRAFT.md`](docs/RELEASE_NOTES_v1.0.0_DRAFT.md)).
> See [verification and limitations](#verification-and-limitations) for what has
> not been verified in a real environment.

[![Release](https://img.shields.io/github/v/release/MadManJohnSmith/Syncify?style=flat-square&logo=github)](https://github.com/MadManJohnSmith/Syncify/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/MadManJohnSmith/Syncify/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/MadManJohnSmith/Syncify/actions/workflows/ci.yml)
[![License: GPL-3.0-or-later](https://img.shields.io/badge/License-GPL--3.0--or--later-blue?style=flat-square)](LICENSE)
[![Tauri v2](https://img.shields.io/badge/Tauri-v2-24C8D8?style=flat-square&logo=tauri&logoColor=white)](https://tauri.app/)
[![Rust Core](https://img.shields.io/badge/Rust-Core%20Engine-DEA584?style=flat-square&logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![Vue 3](https://img.shields.io/badge/Vue.js-v3-4FC08D?style=flat-square&logo=vue.js&logoColor=white)](https://vuejs.org/)
[![TailwindCSS](https://img.shields.io/badge/Tailwind-v4-38B2AC?style=flat-square&logo=tailwindcss&logoColor=white)](https://tailwindcss.com/)
[![SQLite](https://img.shields.io/badge/SQLite-WAL%20Mode-003B57?style=flat-square&logo=sqlite&logoColor=white)](https://www.sqlite.org/)

**Windows** installer & portable · **Linux** AppImage, DEB & tarball

</div>

---

## See it in action

![Syncify dashboard — library overview, per-service sources and download statistics](docs/screenshots/dashboard.png)

| | |
|---|---|
| ![Library — your entire catalog in one table](docs/screenshots/library.png) | ![Word-synced lyrics with the built-in player](docs/screenshots/lyrics.png) |
| *Your whole catalog, unified* | *Synced lyrics, saved as .lrc sidecars* |
| ![Downloads — queue with threads and retries](docs/screenshots/downloads.png) | ![Six services connected during onboarding](docs/screenshots/services.png) |
| *A download engine you control* | *One login per service, everything stays in sync* |

---

## Why Syncify?

Streaming services rent you your music. If you leave — or a service loses a
license, or a track gets delisted — your library goes with it. Syncify flips
that: it turns "your" catalog into *your* catalog.

- **Leave any service without leaving your music behind.** Import your
  favorites, albums, artists and playlists — plus purchases and listening
  history where the provider exposes them — then migrate to another service,
  or download it and own it outright. Coverage is not identical on every
  provider; the [import-parity matrix](docs/MATRIZ_PARIDAD_IMPORTACION.md)
  has the row-by-row truth.
- **Own real files, not licenses.** Downloads land as properly tagged FLAC
  (up to Hi-Res 24-bit/192 kHz) or MP3, verified on disk against what the
  provider promised.
- **One library, every service.** One import folds every service you connect
  into a single deduplicated library that knows when two services carry the
  same song. Starring a track inside Syncify is a **local** marker: your
  accounts are only written to by the migration tool, not by the library view.

## Key capabilities

- **Unified multi-service import:** Qobuz, Tidal, Spotify, Deezer, SoundCloud,
  Apple Music, and **local music folders** — tracks, albums, artists and
  playlists. Physical files match against streaming catalogs via ISRC and audio
  hash with unified metadata scoring.
- **Verified download cascade:** native lossless pipelines (Qobuz ↔ Tidal)
  prefer FLAC/CD quality across providers before stepping down, enforcing a
  strict 320 kbps floor and physical file verification.
- **Syllable-level karaoke lyrics:** quality-first automatic cascade
  (`syllable > word > line > plain`) across 12 user-ordered sources over 10
  networks — including LyricsPlus V2, Kugou KRC, NetEase YRC, Spotify Color,
  Apple Music TTML and LRCLIB — with optional encrypted source credentials and
  `.lrc` sidecar export (including Enhanced LRC syllable-timed content). Details live in the
  [lyrics matrix](docs/LYRICS_PROVIDER_MATRIX.md).
- **Native audio player:** docked mini-player plus a full-screen player with
  smooth syllable/word-synced lyrics, digital booklet (`.pdf`) viewing,
  animated covers, gapless playback, crossfade, ReplayGain and EQ.
- **11 runtime themes:** five standard palettes (`syncify`, `tinta`, `camaleon`,
  `consola`, and warm-paper `riso`) plus six service palettes, with dynamic
  cover-art tinting adjusted automatically for WCAG AA contrast.
- **Cross-service migration:** match tracks by ISRC first, then title and
  artist, review uncertain items, and transfer matched tracks as **favorites on
  the destination account**. It does not rebuild your playlists over there yet.
- **Rich metadata & library health:** multi-value artists, countries, BPM, key
  and energy from MusicBrainz, AcoustID and Last.fm; high-res (and animated)
  covers saved beside your music under `~/Music/Syncify`; duplicate clusters
  with reversible merges, identity review queue (`/reviews`), integrity checks,
  and rule-based smart playlists.

## How it works

1. **Connect an account.** The app opens a secure login flow per service
   (browser-based OAuth/session capture) and stores your credentials
   encrypted on your machine.
2. **Import.** A unified Rust engine walks the service API with pagination,
   resolves every track's canonical identity (ISRC, provider IDs), enriches
   it, and persists it transactionally into your local SQLite library.
3. **Download.** Native pipelines handle each provider's delivery format —
   Qobuz hands out direct FLAC URLs, Tidal delivers segmented streams that the
   pipeline assembles — then write real FLAC/MP3 files with metadata, covers
   and lyrics embedded, and verify what landed on disk.
4. **Enjoy anywhere.** The result is a plain folder tree with sidecar files —
   no proprietary database lock-in. Point Symfonium, Plexamp, Roon or any
   player at it and it just works.

Under the hood: a **Tauri 2** desktop app (Rust core + Vue 3 UI) with a typed
IPC layer, a multi-threaded download/repair engine, and a local schema hardened
across **145+ SQL migrations** (`src-tauri/migrations/`). Service logins and
fingerprinting run through small audited Python bridges (Playwright, Mutagen,
AcoustID).

### Interactive architecture diagrams

Click any card to open the interactive diagram (hover, pan and zoom).

<table width="100%">
<tr>
  <td width="50%" valign="top">
    <a href="https://madmanjohnsmith.github.io/Syncify/docs/diagrams/user-journey.en.html"><img src="docs/diagrams/user-journey.en.png" alt="From account to music" width="100%"></a>
    <p align="center"><a href="https://madmanjohnsmith.github.io/Syncify/docs/diagrams/user-journey.en.html"><b>From account to music</b></a> — what Syncify actually does for you</p>
  </td>
  <td width="50%" valign="top">
    <a href="https://madmanjohnsmith.github.io/Syncify/docs/diagrams/download-journey.en.html"><img src="docs/diagrams/download-journey.en.png" alt="What happens when you download a song" width="100%"></a>
    <p align="center"><a href="https://madmanjohnsmith.github.io/Syncify/docs/diagrams/download-journey.en.html"><b>What a download does</b></a> — from your service to your disk, step by step</p>
  </td>
</tr>
<tr>
  <td width="50%" valign="top">
    <a href="https://madmanjohnsmith.github.io/Syncify/docs/diagrams/library-care.en.html"><img src="docs/diagrams/library-care.en.png" alt="How Syncify takes care of your library" width="100%"></a>
    <p align="center"><a href="https://madmanjohnsmith.github.io/Syncify/docs/diagrams/library-care.en.html"><b>Your library, cared for</b></a> — sync, order and recovery on its own</p>
  </td>
  <td width="50%" valign="top">
    <a href="https://madmanjohnsmith.github.io/Syncify/docs/diagrams/architecture.en.html"><img src="docs/diagrams/architecture.en.png" alt="Under the hood" width="100%"></a>
    <p align="center"><a href="https://madmanjohnsmith.github.io/Syncify/docs/diagrams/architecture.en.html"><b>Under the hood</b></a> — how the pieces fit (for the curious)</p>
  </td>
</tr>
</table>

## Supported services

| Service | Favorites | Albums/Artists | Playlists | History | Migration target |
|---|---|---|---|---|---|
| **Qobuz** | ✅ | ✅ | ✅ | ✅ | ✅ |
| **Tidal** | ✅ | ✅ | ✅ | ✅ | ✅ |
| **Spotify** | ✅ | ✅ | ✅ | ✅ | ✅ |
| **Deezer** | ✅ | ✅ | ✅ | — ⁽¹⁾ | ✅ |
| **SoundCloud** | ✅ | ✅ ⁽²⁾ | — ⁽¹⁾ | — ⁽¹⁾ | ✅ |
| **Apple Music** | ✅ ⁽³⁾ | ✅ ⁽³⁾ | ✅ | — | ✅ |

⁽¹⁾ Not exposed by the provider's public API — Syncify warns instead of pretending.
⁽²⁾ Derived from each like's publisher metadata; the API has no favorites-albums endpoint.
⁽³⁾ Apple Music imports through its own ISRC-faithful importer (storefront configurable); the unified-engine path is documented in the parity matrix.

The full, honest per-phase matrix lives in
[`docs/MATRIZ_PARIDAD_IMPORTACION.md`](docs/MATRIZ_PARIDAD_IMPORTACION.md).

## Installation

Grab the latest build from the
[**Releases**](https://github.com/MadManJohnSmith/Syncify/releases) page:

| Platform | Files |
|---|---|
| **Windows** | `Syncify_*_x64-setup.exe` (installer) · `Syncify-Windows-Portable.zip` |
| **Linux** | `*.AppImage` · `*.deb` · `Syncify-Linux-x86_64.tar.gz` (raw binary + bundled binaries) |

Both platforms bundle their own copies of the external tools (`ffmpeg`,
`ffprobe`, `fpcalc` / Chromaprint, plus minimal GStreamer plugins in the Linux
AppImage and a private Python runtime for the service bridges), so a fresh
install needs nothing extra to fetch or configure.

A few platform notes:

- **Login flows differ per service.** Qobuz, Deezer, SoundCloud and Apple Music
  sign in inside the app's own login window. Tidal signs in through your
  system browser (paste the final redirect address back into the app). Spotify
  uses the app's window and requires **your own Spotify API Client ID and
  Client Secret**.
- **The AppImage needs FUSE 2** on the host (Ubuntu 23.04+ ships it as
  `libfuse2t64`). If it refuses to start, run `--appimage-extract-and-run`, or
  use the DEB or tarball instead.
- **Audio on Linux** goes through ALSA; on a PipeWire-only system install
  `pipewire-alsa` (or the ALSA plugins).
- **On Windows**, the installer is not code-signed yet: SmartScreen may show
  "Windows protected your PC" once — choose *More info* → *Run anyway*.

Credentials are encrypted and stored in Syncify's own SQLite database inside
the app profile folder. The encryption key lives in your OS keyring when one is
available, and falls back to a `.crypto_key` file (mode `0600`, in your user
config folder, apart from the database) when it is not.

> Building from source? See
> [`src-tauri/binaries/README.md`](src-tauri/binaries/README.md) for how the
> bundled binaries are provided to local production builds.

## FAQ

**Does my library survive uninstalling Syncify?**
Yes. Downloads are plain FLAC/MP3 files in normal folders with covers and `.lrc`
sidecars. Symfonium, Plexamp, Roon or any player reads them directly with no
lock-in.

**Where do my service credentials live?**
Encrypted inside Syncify's own SQLite database in your local app profile. The
encryption key is kept in your OS keyring (Windows Credential Manager or Linux
Secret Service) when available; otherwise it falls back to a `.crypto_key` file
with `0600` permissions in your user config folder, kept apart from the
database. No credential is ever written to a plain config file.

**What quality can I expect?**
The engine targets the best tier each service offers (FLAC up to Hi-Res
24-bit/192 kHz) and steps down when unavailable. On a Qobuz→Tidal cross-service
fallback the lossless tier is preferred before any lossy step, and candidates
below 320 kbps are rejected. Every file is verified on disk before it counts as
done.

**Can I download from Spotify, Deezer, SoundCloud or Apple Music?**
Not directly from those services. The download engines route a match to a
native delivery pipeline (Qobuz and Tidal) or an Amazon Music fallback via
SongLink; Spotify, Deezer, SoundCloud and Apple Music serve no downloadable
stream. Tracks with no available source are reported explicitly instead of
being skipped silently.

**Is there a macOS version?**
No. Windows (installer and portable) and Linux (AppImage, DEB, tarball) are the
supported platforms.

**Is Syncify pre-1.0?**
Right now yes — v0.6.5 is the latest tagged stabilization build while the final
beta-exit checklist runs. See
[verification and limitations](#verification-and-limitations).

### Verification and limitations

Released as
[v0.6.5](https://github.com/MadManJohnSmith/Syncify/releases/tag/v0.6.5)
(2026-12-11). The release gate only allows a tag on a commit with green CI;
notes live in [the v0.6.5 release notes](docs/historico/RELEASE_NOTES_v0.6.5.md).
What neither the release nor green CI proves:

- **Graphical session:** UI layout, audio, tray and MPRIS/D-Bus are covered by
  an automated E2E suite in a virtual session (Xvfb, private PipeWire and
  D-Bus), and the maintainer uses the app on Linux. Window-manager-dependent
  behaviour and real Windows desktop usage are not verified (#149).
- **Live network paths:** Spotify and Tidal sign-in, library sync, and Tidal /
  Qobuz FLAC downloads were exercised with real accounts on Linux. **Not yet
  verified with real accounts after this release:** Deezer, SoundCloud and Apple
  Music. External metadata enrichment is only partly exercised.
- **Lyrics endpoints:** The 12-source catalogue was re-verified against live
  endpoints on 2026-11-14 without credentials
  ([lyrics matrix](docs/LYRICS_PROVIDER_MATRIX.md) §4). Credential-dependent
  sources and Tidal's native lyrics endpoint remain unconfirmed (#182).
- **Ignored Rust tests:** The 16 ignored tests — kept out of CI because they
  need live network, real credentials, a runtime SQLite database, physical
  storage or wall-clock timing — have not been exercised.
- **Windows:** Cross-check for `x86_64-pc-windows-msvc` has not been run on
  this machine, although Windows installers are produced by CI.

## Building from source

Requirements: **Rust** (stable), **Node.js 20+**, **Python 3.11+**, and
`ffmpeg`, `flac` and `fpcalc` on your `PATH`. On Linux, install the native
dependencies listed in `scripts/install_native_deps.sh`:

```bash
git clone https://github.com/MadManJohnSmith/Syncify.git
cd Syncify

# Tauri CLI (repo root) + frontend dependencies
npm install
cd ui && npm ci && cd ..

# Python bridges (service logins, metadata, fingerprinting)
python3 -m venv .venv
source .venv/bin/activate
pip install -r scripts/requirements.txt
playwright install chromium

# Run in development (with hot UI reload)
npm run dev

# Production build (installer for your OS)
npm run build
```

## Documentation

The full index of current specs, ADRs, living matrices and historical evidence
lives in [`docs/README.en.md`](docs/README.en.md) (Spanish:
[`docs/README.md`](docs/README.md)).

| Document | Purpose |
|---|---|
| [`docs/README.en.md`](docs/README.en.md) | Complete documentation map (feature specs, 26 ADRs, living queues) |
| [`docs/RELEASE_NOTES_v1.0.0_DRAFT.md`](docs/RELEASE_NOTES_v1.0.0_DRAFT.md) | Draft release notes and pre-tag checklist for exiting beta |
| [`docs/CHECKLIST_SALIDA_BETA.md`](docs/CHECKLIST_SALIDA_BETA.md) | Desktop beta-exit walkthrough checklist (**ES**) |
| [`CHANGELOG.md`](CHANGELOG.md) | Version history following Keep a Changelog |
| [`SECURITY.md`](SECURITY.md) | Private vulnerability reporting and credential storage summary |
| [`CONTRIBUTING.md`](CONTRIBUTING.md) | Check commands, CI paths, and documentation gates |
| [`GLOSSARY.md`](GLOSSARY.md) | Domain vocabulary (track vs. source vs. edition) |
| [`AGENTS.md`](AGENTS.md) | Repository map for coding agents |
| [`brand/README.md`](brand/README.md) | Official Syncify logos, isotypes, fonts and design tokens |
| [`website/index.html`](website/index.html) | Interactive product site (published via GitHub Pages) |

## Contributing

Contributions are welcome. Fork the repo, create a focused branch, and open a
PR against `main` — the integration branch CI runs on and releases are cut
from. See [`CONTRIBUTING.md`](CONTRIBUTING.md) for exact check commands.

Found a bug? [Open an issue](https://github.com/MadManJohnSmith/Syncify/issues)
using the bug template — never include personal credentials or tokens. For
security vulnerabilities, follow [`SECURITY.md`](SECURITY.md).

## License

Syncify is free software licensed under the
**GNU General Public License v3.0 or later (`GPL-3.0-or-later`)**. See
[`LICENSE`](LICENSE) for the full text.

---

<div align="center">

<sub>Sync · Download · Organize — <a href="README.es.md">Versión en español</a></sub>

</div>
