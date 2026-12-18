<div align="center">

# Syncify

**Your entire music library. Maximum quality. Under your control.**

Connect Qobuz, Tidal, Spotify, Deezer, SoundCloud and Apple Music. Import
your library, download it in the best quality available, and keep a
perfectly organized local library of real files, ready for Symfonium,
Plexamp, or any player you love.

[English](README.md) · [Español](README.es.md)

**[⬇ Download the latest release](https://github.com/MadManJohnSmith/Syncify/releases/latest)**
· [Build from source](#building-from-source) · [Documentation](docs/README.en.md)

> **Release status (2026-12-11):** The features below are released in
> [Syncify v0.6.5](https://github.com/MadManJohnSmith/Syncify/releases/tag/v0.6.5),
> a stabilisation release on the way out of beta. The download link above
> points to it. See [verification and limitations](#verification-and-limitations)
> for what has not been verified in a real environment.

[![Release](https://img.shields.io/github/v/release/MadManJohnSmith/Syncify?style=flat-square&logo=github)](https://github.com/MadManJohnSmith/Syncify/releases/latest)
[![CI](https://github.com/MadManJohnSmith/Syncify/actions/workflows/ci.yml/badge.svg)](https://github.com/MadManJohnSmith/Syncify/actions/workflows/ci.yml)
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
  (up to Hi-Res 24-bit/192 kHz) or MP3, verified against what the provider
  promised.
- **One library, every service.** One import folds every service you connect
  into a single deduplicated library that knows when two services carry the
  same song. Starring a track inside Syncify is a **local** marker: your
  accounts are only written to by the migration tool, not by the library view.

## What can you do with it?

- **Import your library** from Qobuz, Tidal, Spotify, Deezer, SoundCloud,
  Apple Music, or your **local music folders** — tracks, albums, artists,
  playlists. Match and deduplicate your physical disk files with streaming
  catalogs via ISRC and audio hash, keeping a unified metadata score.
- **Listen with the built-in player**: unified audio player docked in the
  bottom status bar with expand-on-hover album art, plus a full-screen player
  view featuring auto-scrolling synced lyrics (`.lrc`), digital booklet (`.pdf`)
  viewing, and animated cover display.
- **Migrate between services**: pick a source, pick a destination, review the
  matches, transfer. Syncify matches on ISRC first, then title and artist, and
  transfers what it matches as **favorites on the destination account**. It
  does not rebuild your playlists over there yet.
- **Download with a strict quality cascade**: cross-service lossless fallback
  (Qobuz ↔ Tidal) prioritizes FLAC/CD quality across providers before stepping
  down, enforcing a strict 320 kbps minimum floor with physical file verification.
- **Get professional-grade metadata automatically**: multi-value artists,
  collaborations, compilations handled correctly, countries, BPM, musical
  key and energy — from MusicBrainz, AcoustID and Last.fm.
- **Synced lyrics as `.lrc` sidecars**, resolved through a user-ordered
  catalogue of 12 sources over 10 networks with sequential upgrade — a
  line-synced hit never hides a word-synced one further down — and
  word-by-word karaoke in the full-screen player when the source carries word
  timings. The live-endpoint evidence is in the
  [lyrics matrix](docs/LYRICS_PROVIDER_MATRIX.md).
- **High-resolution covers** (including animated ones) saved next to your
  music, organized in artist/album folders under `~/Music/Syncify`.
- **Keep it healthy**: duplicate detection and merge, catalog identity
  audits, integrity checks and a repair pipeline with full audit history.
- **Smart playlists** with rule-based filters, built on your own library.

## How it works

1. **Connect an account.** The app opens a secure login flow per service
   (browser-based OAuth/session capture) and stores your credentials
   encrypted on your machine.
2. **Import.** A unified Rust engine walks the service API with pagination,
   resolves every track's canonical identity (ISRC, provider IDs), enriches
   it, and persists it transactionally, with retry, into your local
   SQLite library.
3. **Download.** Native pipelines handle each provider's delivery format —
   Qobuz hands out direct FLAC URLs, Tidal delivers segmented streams that the
   pipeline assembles — then write real FLAC/MP3 files with the metadata,
   covers and lyrics embedded, and verify what landed on disk matches what
   was promised.
4. **Enjoy anywhere.** The result is a plain folder tree with sidecar files
   — no proprietary database lock-in. Point Symfonium, Plexamp, Roon or any
   player at it and it just works.

Under the hood: a **Tauri 2** desktop app (Rust core + Vue 3 UI) with a typed
IPC layer, a multi-threaded download/repair engine, and a local schema
hardened across **130 SQL migrations** (`src-tauri/migrations/`). Service
logins run through small
audited Python bridges (Playwright, Mutagen, AcoustID).

### How it comes together

Each card below is a live diagram — click one to open the interactive version,
where you can hover, pan and zoom.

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

English diagrams: [from account to music](docs/diagrams/user-journey.en.html) · [what a download does](docs/diagrams/download-journey.en.html) · [your library, cared for](docs/diagrams/library-care.en.html) · [under the hood](docs/diagrams/architecture.en.html)

## Supported services

| | Favorites | Albums/Artists | Playlists | History | Migration target |
|---|---|---|---|---|---|
| **Qobuz** | ✅ | ✅ | ✅ | ✅ | ✅ |
| **Tidal** | ✅ | ✅ | ✅ | ✅ | ✅ |
| **Spotify** | ✅ | ✅ | ✅ | ✅ | ✅ |
| **Deezer** | ✅ | ✅ | ✅ | — ⁽¹⁾ | ✅ |
| **SoundCloud** | ✅ | ✅ ⁽²⁾ | — ⁽¹⁾ | — ⁽¹⁾ | ✅ |
| **Apple Music** | ✅ ⁽³⁾ | ✅ ⁽³⁾ | ✅ | — | ✅ |

⁽¹⁾ Not exposed by the provider's public API — Syncify warns instead of pretending.
⁽²⁾ Derived from each like's publisher metadata; the API has no favorites-albums endpoint.
⁽³⁾ Apple Music imports through its own ISRC-faithful importer (storefront
configurable); the unified-engine path is documented in the parity matrix.

The full, honest per-phase matrix lives in
[`docs/MATRIZ_PARIDAD_IMPORTACION.md`](docs/MATRIZ_PARIDAD_IMPORTACION.md).

## Installation

Grab the latest build from the
[**Releases**](https://github.com/MadManJohnSmith/Syncify/releases) page:

| Platform | Files |
|---|---|
| **Windows** | `Syncify_*_x64-setup.exe` (installer) · `Syncify-Windows-Portable.zip` |
| **Linux** | `*.AppImage` · `*.deb` · `Syncify-Linux-x86_64.tar.gz` (raw binary + bundled binaries) |

Both packages bundle their own copies of the external tools, so a fresh
install has nothing extra to fetch or configure:

- `ffmpeg`, `ffprobe` and `fpcalc` (Chromaprint) travel as `bundle.externalBin`
  entries; the Linux AppImage also carries the minimum GStreamer plugins, without
  which it would launch but make no sound.
- A private Python runtime with the service bridges already installed, so the
  user's Python is never needed.

A few features rely on something the packages cannot bundle:

- **Logins differ per service.** Qobuz, Deezer, SoundCloud and Apple Music sign
  in inside a login window of the app itself (the app asks the window system to
  bring it to the front; that is not verified under every window manager). Tidal signs in through your system browser: after logging in you paste
  the final address back into the app. Spotify uses the app's own window too,
  but needs **your own Spotify API Client ID and Client Secret** (the Spotify
  card tells you where to enter them); with them it also shows your plan.
- **The AppImage needs FUSE 2** on the host (Ubuntu 23.04+ ships it as
  `libfuse2t64`). If it refuses to start, run it with
  `--appimage-extract-and-run`, or use the DEB or the tarball instead.
- **Audio on Linux** goes through ALSA; on a PipeWire-only system install
  `pipewire-alsa` (or the ALSA plugins).
- **On Windows**, the installer is not code-signed yet: SmartScreen may show
  "Windows protected your PC" once — choose *More info* → *Run anyway*.

1. Run the first-run wizard: connect your accounts, pick your music folder,
   done. Credentials are encrypted and stored in Syncify's own SQLite
   database, inside the app profile folder. The encryption key lives in your
   OS keyring when one is available, and falls back to a `.crypto_key` file
   (mode `0600`, in your user config folder, apart from the database) when it
   is not. On Linux without a Secret
   Service (headless, minimal window manager) that file fallback is what you
   get, by design.

> Building from source? See
> [`src-tauri/binaries/README.md`](src-tauri/binaries/README.md) for how the
> bundled binaries are provided to local production builds.

## FAQ

**Does my library survive uninstalling Syncify?**

Yes. Downloads are plain FLAC/MP3 files in normal folders, with covers and
`.lrc` lyrics as sidecars. No proprietary database holds them together, so
Symfonium, Plexamp, Roon or any player reads them directly.

**Where do my service credentials live?**

Encrypted inside Syncify's own SQLite database, in the app profile folder on
your machine. The encryption key is kept in your operating system's keyring
when one is available — the Windows Credential Manager on Windows, the Secret
Service (GNOME Keyring/KWallet) on Linux; where it is not (headless Linux, no
Secret Service), the key falls back to a `.crypto_key` file with `0600`
permissions in your user config folder, kept apart from the database. Each login runs in the app's own login window or your system browser,
and no credential is ever written to a plain config file.

**What quality can I expect?**

The engine targets the best tier each service offers (FLAC up to Hi-Res
24-bit/192 kHz) and steps down when a tier is unavailable. On a Qobuz→Tidal
cross-service fallback the lossless tier is preferred before any lossy step,
and a candidate below 320 kbps is rejected rather than written. Every file is
re-inspected on disk and verified against what the provider promised before
it counts as done.

**Is there a macOS version?**

No. Windows (installer and portable) and Linux (AppImage, DEB, tarball) are
the supported platforms.

**Can I download from Spotify, Deezer, SoundCloud or Apple Music?**

Not directly from those services. The download engines currently work by
routing a match to a native delivery pipeline (Qobuz and Tidal) or, via a
SongLink resolution step, to an Amazon Music fallback; Spotify, Deezer,
SoundCloud and Apple Music serve no downloadable stream. In practice the app
notes which tracks found no source instead of silently skipping them.

**Is the app finished?**

No, and this page does not claim so. Syncify is pre-1.0, and the features
above are released in v0.6.5. The release does not establish the real-world
behaviour listed under [verification and limitations](#verification-and-limitations).

### Verification and limitations

Released as
[v0.6.5](https://github.com/MadManJohnSmith/Syncify/releases/tag/v0.6.5)
(2026-12-11). The release gate only lets a tag exist on a SHA with a green CI
run, so the tag cannot point to a commit that failed it; notes in
[the v0.6.5 release notes](docs/historico/RELEASE_NOTES_v0.6.5.md). What the
release and the green CI do **not** prove — each item tracked as its own
verification ticket:

- **The graphical session.** UI layout, audio, tray and MPRIS/D-Bus are covered
  by an automated end-to-end suite in a virtual session (Xvfb, private
  PipeWire and D-Bus), and the maintainer has used the app on a Linux desktop.
  Window-manager-dependent behaviour (for instance login windows coming to the
  front) and any Windows desktop use have not been verified (#149).
- **Live network paths.** The maintainer exercised Spotify and Tidal sign-in,
  library sync and Tidal and Qobuz downloads (FLAC) with real accounts on
  Linux. **Not yet verified with real accounts after this release:** Deezer,
  SoundCloud and Apple Music. Provider enrichment against real
  services (MusicBrainz, Last.fm, AcoustID) is only partly exercised.
- **Lyrics endpoints.** The 12-source catalogue was re-verified against live
  endpoints on 2026-11-14, without credentials (see the
  [lyrics matrix](docs/LYRICS_PROVIDER_MATRIX.md) §4). The credential-dependent
  sources and Tidal's native lyrics endpoint remain unconfirmed (#182), and the
  released build did not exercise in-app resolution against real services.
- **Ignored Rust tests.** The 16 ignored tests — kept out of CI because they
  need live network, real credentials, a runtime SQLite database, physical
  storage or wall-clock timing — have not been exercised.
- **Windows.** The cross-check for the `x86_64-pc-windows-msvc` target has not
  been run on this machine, although Windows installers were produced by CI.

None of that is proven by the release or by the green CI above, so none of it
should be advertised as working.

The `Release` and `CI` badges above carry no information about the items in
this list.

## Building from source

Requirements: **Rust** (stable), **Node.js 20+**, **Python 3.11+**, and
`ffmpeg`, `flac` and `fpcalc` on your `PATH`. On Linux you also need the native
packages listed in `scripts/install_native_deps.sh` (WebKit2GTK/GTK dev headers,
ffmpeg and the rest of the build/test tooling); CI installs them with
`sudo bash scripts/install_native_deps.sh`.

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

## Documentation index

Everything consultable, grouped by what it answers. The master index is
[`docs/README.en.md`](docs/README.en.md) (the Spanish one is
[`docs/README.md`](docs/README.md)). Docs marked **ES** are Spanish-only today.

### Start here

| Document | What it answers |
|---|---|
| [`docs/README.en.md`](docs/README.en.md) | The documentation map: what is current, what is evidence, and which file is the reference for what |
| [`AGENTS.md`](AGENTS.md) | Repository map for agents: surfaces, deterministic commands, gates and mines |
| [`GLOSSARY.md`](GLOSSARY.md) | Domain vocabulary: track vs. source vs. edition, and the two meanings of “migration” |
| [`CONTRIBUTING.md`](CONTRIBUTING.md) | Exact check commands, CI paths, and how to keep docs in step with code |

### Product and feature specs

| Spec | What it covers |
|---|---|
| [`docs/features/auth-flow.md`](docs/features/auth-flow.md) | OAuth, PKCE and session-scraping login flows; multi-account reconciliation |
| [`docs/features/authentication.md`](docs/features/authentication.md) | The debug-only Deezer login diagnostic probe (AUTH-WV-01) |
| [`docs/features/download-pipeline.md`](docs/features/download-pipeline.md) | Queue, orchestrator and native per-provider download engines |
| [`docs/features/track-browser.md`](docs/features/track-browser.md) | Virtualized track browser, library composable and detail panel (ADR-0025) |
| [`docs/features/library-import.md`](docs/features/library-import.md) | Import algorithms, deduplication and canonical track identity |
| [`docs/features/track-identity-review.md`](docs/features/track-identity-review.md) | The human queue for ambiguous identities, IPC and the reversible merge |
| [`docs/features/metadata-enrichment.md`](docs/features/metadata-enrichment.md) | MusicBrainz, Last.fm and AcoustID enrichment and the background worker |
| [`docs/features/lyrics.md`](docs/features/lyrics.md) | Lyrics sources, selection, negative cache, deletion marks and karaoke |
| [`docs/features/playlist-system.md`](docs/features/playlist-system.md) | Playlist sync, canonical positions, tombstones and pull reconciliation |
| [`docs/features/settings-system.md`](docs/features/settings-system.md) | Hierarchical settings, SQLite persistence and reset semantics |
| [`docs/features/backup.md`](docs/features/backup.md) | Backup manifest v2: export/import, secrets, reauthentication and version safety |
| [`docs/features/PLAYER_PHASE1_MPRIS.md`](docs/features/PLAYER_PHASE1_MPRIS.md) | Native player, MediaSession and MPRIS; what is not verified in a real desktop session |

### Architecture and decisions

| Document | What it answers |
|---|---|
| [`docs/adr/`](docs/adr/) | The 26 architecture decision records: identity, beta scope, editions, download routing, sync contract, multi-account, library model and native adapters |
| [`docs/APP_FLOW.en.md`](docs/APP_FLOW.en.md) | End-to-end application flow |
| [`docs/design-system.md`](docs/design-system.md) | Visual language, themes and component rules |
| [`docs/diagrams/`](docs/diagrams/) | Architecture, download journey, library care and user-journey diagrams (PNG + interactive HTML) |
| [`crates/README.md`](crates/README.md) | What each workspace crate does |

### Operations, triage and current work

| Document | What it answers |
|---|---|
| [`docs/Deuda_Tecnica_y_UX.md`](docs/Deuda_Tecnica_y_UX.md) | Open technical debt and its priority (**ES**) |
| [`docs/COLA_FLUJO_DESCARGAS_PRE_BETA.md`](docs/COLA_FLUJO_DESCARGAS_PRE_BETA.md) | Download-flow queue before beta (**ES**) |
| [`docs/COLA_WEBKIT_COMPOSICION_ACELERADA.md`](docs/COLA_WEBKIT_COMPOSICION_ACELERADA.md) | WebKitGTK accelerated-composition queue (**ES**) |
| [`docs/PLAN_MEJORA_POST_BETA.md`](docs/PLAN_MEJORA_POST_BETA.md) | Post-beta improvement plan (**ES**) |
| [`docs/PLAN_UNIFICACION_IMPORTACION.md`](docs/PLAN_UNIFICACION_IMPORTACION.md) | Import-unification plan (**ES**) |
| [`docs/MATRIZ_PARIDAD_IMPORTACION.md`](docs/MATRIZ_PARIDAD_IMPORTACION.md) | Living import-parity matrix (**ES**) |
| [`docs/LYRICS_PROVIDER_MATRIX.md`](docs/LYRICS_PROVIDER_MATRIX.md) | The lyrics cascade, audited |
| [`docs/auditoria/matriz-ajustes.md`](docs/auditoria/matriz-ajustes.md) | The living adjustments ledger, with evidence and status per row (**ES**) |
| [`docs/agents/`](docs/agents/) | Issue tracker, triage labels and domain-doc rules for agents |

### Historical evidence

| Document | What it answers |
|---|---|
| [`docs/historico/`](docs/historico/) | Dated handoffs, test-error logs, performance notes and release notes. Evidence, **not** current state |
| [`docs/design-mockups/`](docs/design-mockups/) | Early visual explorations that informed the current themes |
| [`docs/screenshots/`](docs/screenshots/) | Application screenshots used by the README |

### Product site and brand

The marketing site lives in [`website/`](website/index.html). It is a static
page with the same eleven palettes as the app: the theme picker restyles the
page, the logo and the app screens drawn on it, which are plain HTML rather
than screenshots. Each section is a full-screen scene that stays in place
while you scroll and changes state at each step, such as the Axis Pivot
logotype aligning its letters or a download moving through its phases. With
reduced motion turned on, the sections show their final state in a normal
page.

Every logo, isotype, logotype and brand font lives in [`brand/`](brand/README.md),
with SVGs that follow the theme tokens, fixed-colour copies, PNG exports and a
guide to each file. The `pages` workflow publishes the site, the brand folder
and the diagrams to GitHub Pages.


## Contributing

Contributions are welcome: bugs, UI improvements, new lyrics or metadata
providers, more services, docs. Fork the repo, create a focused branch, and
open a PR against `main` — the integration branch CI runs on and releases are
cut from. [`CONTRIBUTING.md`](CONTRIBUTING.md) has the exact check commands,
the paths CI ignores, and how to keep the docs in step with the code.

Found a bug? [Open an issue](https://github.com/MadManJohnSmith/Syncify/issues)
with your OS/version, steps to reproduce, and relevant logs — never personal
credentials or tokens.

## License

This repository does not currently grant a license for use, copying,
modification or redistribution. All rights are reserved by their holders.
An explicit license will be defined and versioned before any public
distribution.

---

<div align="center">

<sub>Sincroniza · Descarga · Organiza — <a href="README.es.md">Versión en español</a></sub>

</div>
