<div align="center">

<p>
  <img src="brand/svg-fijo/syncify-lockup-horizontal.svg" alt="Syncify" height="52">
</p>

**Tu biblioteca musical. Máxima calidad. Bajo tu control.**

Unifica Qobuz, Tidal, Spotify, Deezer, SoundCloud y Apple Music en una sola
biblioteca local, descarga FLAC sin pérdida verificado desde Qobuz y Tidal, y
conserva archivos reales listos para Symfonium, Plexamp, Roon o cualquier
reproductor que prefieras.

[![Release](https://img.shields.io/github/v/release/MadManJohnSmith/Syncify?style=flat-square&logo=github)](https://github.com/MadManJohnSmith/Syncify/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/MadManJohnSmith/Syncify/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/MadManJohnSmith/Syncify/actions/workflows/ci.yml)
[![Licencia: GPL-3.0-or-later](https://img.shields.io/badge/Licencia-GPL--3.0--or--later-blue?style=flat-square)](LICENSE)
<!-- BETA-TAG:START -->
[![Estado: Beta pública](https://img.shields.io/badge/Estado-Beta%20p%C3%BAblica-b45309?style=flat-square)](#verificación-y-limitaciones)
<!-- BETA-TAG:END -->

**[Descargar última versión](https://github.com/MadManJohnSmith/Syncify/releases/latest)**
· [Sitio del producto](https://madmanjohnsmith.github.io/Syncify/)
· [Servicios](#servicios-soportados)
· [Compilar desde fuente](#compilar-desde-fuente)
· [Documentación](docs/README.md)
· [English](README.md)

**Windows** instalador y portable · **Linux** AppImage, DEB y tarball

</div>

---

![Panel de Syncify — resumen de biblioteca, fuentes por servicio y estadísticas de descarga](docs/screenshots/dashboard.png)

## Capacidades

- **Una biblioteca deduplicada:** Qobuz, Tidal, Spotify, Deezer, SoundCloud, Apple Music y carpetas locales convergen en una identidad canónica por pista (ISRC, IDs de proveedor y huella acústica). Marcar una pista como favorita dentro de Syncify es una marca **local**: tus cuentas solo se escriben desde la herramienta de migración, no desde la vista de biblioteca.
- **Descargas sin pérdida verificadas:** tuberías nativas de Qobuz y Tidal en FLAC hasta Hi-Res 24-bit/192 kHz, prioridad lossless antes de cualquier respaldo, piso estricto de 320 kbps y verificación real en disco.
- **Letras karaoke por sílaba:** cascada automática por calidad (`syllable > word > line > plain`) sobre 12 fuentes reordenables en 10 redes (LyricsPlus V2, Kugou KRC, NetEase YRC, Spotify Color, Apple Music TTML y LRCLIB, entre otras), credenciales cifradas opcionales y exportación `.lrc` (con contenido Enhanced LRC por sílaba). Detalles en la [matriz de letras](docs/LYRICS_PROVIDER_MATRIX.md).
- **Reproductor nativo en Rust:** mini-reproductor acoplado y pantalla completa con letras por sílaba o palabra, folletos digitales (`.pdf`), portadas animadas, gapless, crossfade, ReplayGain, EQ paramétrico y MPRIS/D-Bus en Linux.
- **11 temas en tiempo de ejecución:** cinco paletas estándar (`syncify`, `tinta`, `camaleon`, `consola` y `riso` en papel cálido) más seis paletas de servicio, con tinte dinámico de portada calibrado para contraste WCAG AA.
- **Salud de biblioteca y migración entre servicios:** grupos de duplicados con fusión reversible, cola de revisión de identidades (`/reviews`), edición por lotes con campos protegidos (MusicBrainz, AcoustID, Last.fm), playlists inteligentes por reglas y migración que transfiere coincidencias como **favoritos en la cuenta de destino** (aún no reconstruye tus playlists allí).

| | |
|---|---|
| ![Biblioteca — catálogo unificado en tabla](docs/screenshots/library.png) | ![Letras sincronizadas en el reproductor integrado](docs/screenshots/lyrics.png) |
| *Catálogo unificado* | *Letras sincronizadas en sidecars `.lrc`* |
| ![Descargas — cola multihilo con reintentos](docs/screenshots/downloads.png) | ![Seis servicios conectados en el onboarding](docs/screenshots/services.png) |
| *Motor de descargas multihilo* | *Un login por servicio* |

## Servicios soportados

| Servicio | Descarga sin pérdida | Favoritos | Álbumes/Artistas | Playlists | Historial | Destino de migración |
|---|---|---|---|---|---|---|
| **Qobuz** | ✓ FLAC / Hi-Res | ✓ | ✓ | ✓ | ✓ | ✓ |
| **Tidal** | ✓ FLAC / Hi-Res | ✓ | ✓ | ✓ | ✓ | ✓ |
| **Spotify** | — ⁽⁴⁾ | ✓ | ✓ | ✓ | ✓ | ✓ |
| **Deezer** | — ⁽⁴⁾ | ✓ | ✓ | ✓ | — ⁽¹⁾ | ✓ |
| **SoundCloud** | — ⁽⁴⁾ | ✓ | ✓ ⁽²⁾ | — ⁽¹⁾ | — ⁽¹⁾ | ✓ |
| **Apple Music** | — ⁽⁴⁾ | ✓ ⁽³⁾ | ✓ ⁽³⁾ | ✓ | — | ✓ |

⁽¹⁾ La API pública del proveedor no lo expone — Syncify avisa en vez de fingir.<br>
⁽²⁾ Se derivan del `publisher_metadata` de cada like; la API no ofrece endpoint de álbumes favoritos.<br>
⁽³⁾ Apple Music importa mediante su propio importador fiel al ISRC (storefront configurable); la ruta del motor unificado se documenta en la matriz de paridad.<br>
⁽⁴⁾ Estos servicios no ofrecen un flujo descargable directo. Las pistas emparejadas se enrutan a Qobuz o Tidal (o respaldo de Amazon Music vía SongLink); las pistas sin fuente se reportan explícitamente.

La matriz honesta fase por fase vive en [`docs/MATRIZ_PARIDAD_IMPORTACION.md`](docs/MATRIZ_PARIDAD_IMPORTACION.md).

## Cómo funciona

1. **Conecta una cuenta.** El login por navegador/OAuth guarda credenciales cifradas en el perfil SQLite local de Syncify.
2. **Importa.** El motor en Rust pagina cada API, resuelve la identidad canónica (ISRC, IDs de proveedor) y confirma transaccionalmente en SQLite.
3. **Descarga.** Qobuz entrega URLs directas de FLAC y Tidal sirve flujos segmentados que el pipeline ensambla; luego se escriben archivos FLAC/MP3 etiquetados con portadas y letras, verificando cada archivo en disco.
4. **Reproduce donde quieras.** Carpetas planas y sidecars sin encierro propietario — listas para Symfonium, Plexamp, Roon, Navidrome, Jellyfin o foobar2000.

Construido con **Tauri 2**, **Rust**, **Vue 3**, **SQLite** (más de **145 migraciones SQL** en `src-tauri/migrations/`) y puentes Python pequeños y auditados (Playwright, Mutagen, AcoustID).

### Diagramas interactivos de arquitectura

Haz clic en cualquier tarjeta para abrir la versión interactiva (hover, arrastre y zoom).

<table width="100%">
<tr>
  <td width="50%" valign="top">
    <a href="https://madmanjohnsmith.github.io/Syncify/docs/diagrams/user-journey.html"><img src="docs/diagrams/user-journey.png" alt="De la cuenta a tu música" width="100%"></a>
    <p align="center"><a href="https://madmanjohnsmith.github.io/Syncify/docs/diagrams/user-journey.html"><b>De la cuenta a tu música</b></a></p>
  </td>
  <td width="50%" valign="top">
    <a href="https://madmanjohnsmith.github.io/Syncify/docs/diagrams/download-journey.html"><img src="docs/diagrams/download-journey.png" alt="Qué pasa cuando descargas" width="100%"></a>
    <p align="center"><a href="https://madmanjohnsmith.github.io/Syncify/docs/diagrams/download-journey.html"><b>Qué pasa cuando descargas</b></a></p>
  </td>
</tr>
<tr>
  <td width="50%" valign="top">
    <a href="https://madmanjohnsmith.github.io/Syncify/docs/diagrams/library-care.html"><img src="docs/diagrams/library-care.png" alt="Tu biblioteca, cuidada" width="100%"></a>
    <p align="center"><a href="https://madmanjohnsmith.github.io/Syncify/docs/diagrams/library-care.html"><b>Tu biblioteca, cuidada</b></a></p>
  </td>
  <td width="50%" valign="top">
    <a href="https://madmanjohnsmith.github.io/Syncify/docs/diagrams/architecture.html"><img src="docs/diagrams/architecture.png" alt="Bajo el capó" width="100%"></a>
    <p align="center"><a href="https://madmanjohnsmith.github.io/Syncify/docs/diagrams/architecture.html"><b>Bajo el capó</b></a></p>
  </td>
</tr>
</table>

## Instalación

Descarga la última versión en [**Releases**](https://github.com/MadManJohnSmith/Syncify/releases):

| Plataforma | Archivos |
|---|---|
| **Windows** | `Syncify_*_x64-setup.exe` (instalador) · `Syncify-Windows-Portable.zip` |
| **Linux** | `*.AppImage` · `*.deb` · `Syncify-Linux-x86_64.tar.gz` |

Ambas plataformas incluyen `ffmpeg`, `ffprobe`, `fpcalc` (Chromaprint), plugins mínimos de GStreamer (AppImage en Linux) y un runtime privado de Python para los puentes de servicios — sin configuración adicional.

- **Logins por servicio:** Qobuz, Deezer, SoundCloud y Apple Music inician sesión dentro de la app. Tidal abre el navegador del sistema (pegas la URL final de redirección). Spotify usa la ventana de la app y requiere **tu propio Client ID y Client Secret de la API de Spotify**.
- **AppImage en Linux:** requiere FUSE 2 (`libfuse2t64` en Ubuntu 23.04+), o ejecuta con `--appimage-extract-and-run` (o usa el DEB/tarball).
- **Audio en Linux:** va por ALSA; en sistemas solo-PipeWire instala `pipewire-alsa`.
- **Windows SmartScreen:** el instalador aún no está firmado; elige *Más información* → *Ejecutar de todas formas*.

Las credenciales de los servicios se cifran dentro de la base de datos SQLite propia de Syncify en tu perfil local. La clave de cifrado vive en el llavero del sistema operativo (Administrador de credenciales en Windows, Secret Service en Linux) cuando está disponible, y si no cae a un archivo `.crypto_key` con permisos `0600` en tu carpeta de configuración, aparte de la base de datos. Consulta [`src-tauri/binaries/README.md`](src-tauri/binaries/README.md) para builds locales de producción.

## Preguntas frecuentes

<details>
<summary><b>¿Sobrevive mi biblioteca si desinstalo Syncify?</b></summary>

Sí. Las descargas son archivos FLAC/MP3 normales con portadas y sidecars `.lrc`. Symfonium, Plexamp, Roon, Navidrome, Jellyfin y foobar2000 los leen directamente sin encierro propietario.

</details>

<details>
<summary><b>¿Dónde viven las credenciales de mis servicios?</b></summary>

Cifradas dentro de la base de datos SQLite de Syncify en tu perfil local. La clave vive en el llavero del sistema operativo cuando está disponible; si no, cae a un archivo `.crypto_key` con permisos `0600` en tu carpeta de configuración, separado de la base de datos.

</details>

<details>
<summary><b>¿Puedo descargar directamente de Spotify, Deezer, SoundCloud o Apple Music?</b></summary>

No. Esos servicios no exponen un flujo descargable. Syncify enruta cada coincidencia hacia Qobuz o Tidal (o respaldo de Amazon Music vía SongLink) e informa explícitamente cuando no hay fuente disponible.

</details>

<details>
<summary><b>¿Qué calidad puedo esperar?</b></summary>

Hasta FLAC Hi-Res 24-bit/192 kHz cuando la cuenta y el catálogo lo permiten. En el fallback Qobuz→Tidal se priorizan capas sin pérdida antes de cualquier opción con pérdida y se rechazan candidatos bajo 320 kbps. Cada archivo se verifica en disco.

</details>

<details>
<summary><b>¿Hay versión para macOS?</b></summary>

No. Las plataformas soportadas son Windows (x64) y Linux (x86_64).

</details>
<!-- BETA-TAG:START -->
<details>
<summary><b>¿Syncify sigue en beta?</b></summary>

Sí — la última build de estabilización etiquetada es [v0.6.5](https://github.com/MadManJohnSmith/Syncify/releases/tag/v0.6.5) mientras se completa el checklist de salida de beta (borrador `v1.0.0` en [`docs/RELEASE_NOTES_v1.0.0_DRAFT.md`](docs/RELEASE_NOTES_v1.0.0_DRAFT.md)).

</details>
<!-- BETA-TAG:END -->

### Verificación y limitaciones

<!-- BETA-TAG:START -->
Última versión etiquetada: [v0.6.5](https://github.com/MadManJohnSmith/Syncify/releases/tag/v0.6.5) (2026-12-11); notas en [`docs/historico/RELEASE_NOTES_v0.6.5.md`](docs/historico/RELEASE_NOTES_v0.6.5.md).
<!-- BETA-TAG:END -->
La puerta de release solo etiqueta commits con CI en verde. Lo que ni la release ni la CI en verde demuestran:

- **Sesión gráfica:** UI, audio, bandeja y MPRIS/D-Bus corren en sesiones E2E virtuales automáticas (Xvfb, PipeWire y D-Bus privados), y el mantenedor usa la app en Linux. Los detalles dependientes del gestor de ventanas y el uso real en Windows siguen sin verificar (#149).
- **Red en vivo:** login de Spotify y Tidal, sincronización y descargas FLAC de Tidal/Qobuz se ejercitaron con cuentas reales en Linux. **Sin re-verificar con cuentas reales tras la última release:** Deezer, SoundCloud y Apple Music.
- **Endpoints de letras:** el catálogo de 12 fuentes se comprobó sin credenciales el 2026-11-14 ([matriz de letras](docs/LYRICS_PROVIDER_MATRIX.md) §4). Las fuentes que requieren credenciales y el endpoint nativo de Tidal siguen sin confirmar (#182).
- **Tests de Rust ignorados:** Los 16 tests ignorados —fuera de CI por requerir red real, credenciales, BD SQLite de ejecución, almacenamiento físico o tiempo real— no se han ejercitado.
- **Windows:** la comprobación cruzada de `x86_64-pc-windows-msvc` no se ejecuta en esta máquina, aunque la CI genera los instaladores de Windows.

## Compilar desde fuente

Requisitos: **Rust** (estable), **Node.js 20+**, **Python 3.11+** y `ffmpeg`, `flac` y `fpcalc` en `PATH`. En Linux, instala las librerías nativas listadas en `scripts/install_native_deps.sh`:

```bash
git clone https://github.com/MadManJohnSmith/Syncify.git
cd Syncify

npm install
cd ui && npm ci && cd ..

python3 -m venv .venv
source .venv/bin/activate
pip install -r scripts/requirements.txt
playwright install chromium

npm run dev     # modo desarrollo con recarga en caliente de la UI
npm run build   # build de producción para tu SO
```

## Documentación

| Documento | Propósito |
|---|---|
| [`docs/README.md`](docs/README.md) | Índice completo de documentación (inglés: [`docs/README.en.md`](docs/README.en.md)) |
| [`docs/RELEASE_NOTES_v1.0.0_DRAFT.md`](docs/RELEASE_NOTES_v1.0.0_DRAFT.md) | Borrador de notas `v1.0.0` y checklist de etiquetas beta |
| [`docs/CHECKLIST_SALIDA_BETA.md`](docs/CHECKLIST_SALIDA_BETA.md) | Checklist de escritorio para salida de beta |
| [`CHANGELOG.md`](CHANGELOG.md) | Historial de versiones (Keep a Changelog) |
| [`SECURITY.md`](SECURITY.md) | Reporte privado de vulnerabilidades y manejo de credenciales |
| [`CONTRIBUTING.md`](CONTRIBUTING.md) | Comandos de verificación, rutas de CI y puertas de docs |
| [`GLOSSARY.md`](GLOSSARY.md) | Vocabulario de dominio (pista vs. fuente vs. edición) |
| [`brand/README.es.md`](brand/README.es.md) | Logos, fuentes y tokens oficiales |
| [`website/index.html`](website/index.html) | Sitio del producto (publicado vía GitHub Pages) |

## Contribuir

Haz fork del repositorio, crea una rama enfocada y abre un PR contra `main` — la rama de integración sobre la que corre CI y de la que salen las releases. Consulta [`CONTRIBUTING.md`](CONTRIBUTING.md) para los checks obligatorios. Para bugs, usa la plantilla sin incluir credenciales ni tokens; para seguridad, consulta [`SECURITY.md`](SECURITY.md).

## Licencia

Software libre bajo la **GNU General Public License v3.0 o posterior (`GPL-3.0-or-later`)**. Consulta [`LICENSE`](LICENSE).
