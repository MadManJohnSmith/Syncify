<div align="center">

<p>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="brand/svg-fijo/syncify-lockup-horizontal.svg">
    <source media="(prefers-color-scheme: light)" srcset="brand/svg-fijo/syncify-lockup-horizontal-light.svg">
    <img alt="Syncify" src="brand/svg-fijo/syncify-lockup-horizontal.svg" height="56">
  </picture>
</p>

**Unifica tus bibliotecas de streaming y descarga FLAC sin pérdida verificado en tu escritorio.**

Software libre y de código abierto para Windows y Linux. Conecta seis servicios de streaming y carpetas locales en una sola biblioteca SQLite local-first, descarga FLAC hasta 24-bit/192 kHz desde Qobuz y Tidal, y reprodúcelo con letras sincronizadas por sílaba.

[![Release](https://img.shields.io/github/v/release/MadManJohnSmith/Syncify?style=flat-square&logo=github)](https://github.com/MadManJohnSmith/Syncify/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/MadManJohnSmith/Syncify/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/MadManJohnSmith/Syncify/actions/workflows/ci.yml)
[![Licencia: GPL-3.0-or-later](https://img.shields.io/badge/Licencia-GPL--3.0--or--later-blue?style=flat-square)](LICENSE)
<!-- BETA-TAG:START -->
[![Estado: Beta pública](https://img.shields.io/badge/Estado-Beta%20p%C3%BAblica-b45309?style=flat-square)](#verificación-y-limitaciones)
<!-- BETA-TAG:END -->

[**Descargar**](https://github.com/MadManJohnSmith/Syncify/releases/latest)
· [Sitio del producto](https://madmanjohnsmith.github.io/Syncify/)
· [Qué hace](#qué-hace)
· [Servicios soportados](#servicios-soportados)
· [Instalación](#instalación)
· [Documentación](docs/README.md)
· [English](README.md)

</div>

![Panel de Syncify con resumen de biblioteca, fuentes por servicio y estadísticas de descarga](docs/screenshots/dashboard.png)

## Para quién es

- **Quienes usan varios servicios.** Reúne pistas guardadas, álbumes, artistas y playlists de Spotify, Qobuz, Tidal, Deezer, SoundCloud, Apple Music y carpetas locales en un solo catálogo.
- **Coleccionistas offline y hi-res.** Genera carpetas FLAC/MP3 normales con etiquetas, portadas y sidecars `.lrc` listos para Symfonium, Plexamp, Roon, Navidrome, Jellyfin o foobar2000.
- **Quienes cambian de proveedor.** Empareja bibliotecas entre servicios por ISRC y metadatos, con un paso de revisión antes de escribir cambios.

## Dónde estamos

| Métrica | En el repositorio |
|---|---|
| Servicios | 6 servicios de streaming + carpetas locales |
| Cascada de letras | 12 fuentes ordenables en 10 redes |
| Temas en runtime | 11 paletas (contraste WCAG verificado, incl. `riso` en papel cálido) |
| Esquema | 145 migraciones SQLite (base WAL local) |
| Verificación automática | 401 objetivos de test Rust, 227 ficheros de test UI, 333 tests Python, 30 módulos de escenarios E2E sin red |

## Por qué Syncify

| | Syncify | Apps de streaming y herramientas en la nube |
|---|---|---|
| Costo | Gratis bajo GPL-3.0-or-later | Cuotas mensuales o límites por transferencia |
| Tus archivos | Carpetas FLAC/MP3 normales con portadas y sidecars `.lrc` | Caché con DRM o dependencia de una base de datos |
| Calidad de audio | Verificada en disco al terminar la descarga | Flujos sin verificar o recodificados |
| Datos y credenciales | Base SQLite local; sin nube de Syncify | Cuentas e historial en servidores de terceros |
| Código fuente | Abierto y auditable | Cerrado |

## Qué hace

<table>
  <tr>
    <td width="33%" align="center" valign="top">
      <img src="docs/media/syncify-verified-pipeline.gif" alt="Animación del pipeline de descargas verificadas de Syncify" width="100%">
      <br><sub><b>Descargas sin pérdida verificadas.</b> FLAC directo de Qobuz y ensamblado segmentado en Tidal hasta 24-bit/192 kHz, verificado en disco.</sub>
    </td>
    <td width="33%" align="center" valign="top">
      <img src="docs/media/syncify-karaoke-stage.gif" alt="Animación de letras karaoke sincronizadas por sílaba" width="100%">
      <br><sub><b>Letras karaoke por sílaba.</b> Cascada <code>sílabas &gt; palabra &gt; línea &gt; plano</code> en 12 fuentes, guardadas como Enhanced LRC en <code>.lrc</code>.</sub>
    </td>
    <td width="33%" align="center" valign="top">
      <img src="docs/media/syncify-themes-live.gif" alt="Animación del selector de temas en vivo de Syncify" width="100%">
      <br><sub><b>Reproductor nativo en Rust y 11 temas.</b> Audio gapless con <code>rodio + symphonia</code>, EQ, folletos, MPRIS y paletas en vivo.</sub>
    </td>
  </tr>
</table>

| Área | Destacado |
|---|---|
| **Biblioteca** | Sesiones aisladas multicuentas, importación de carpetas locales, identidad canónica (ISRC, AcoustID), navegador virtualizado para 30,000+ pistas, fusión reversible de duplicados, cola de revisión (`/reviews`), smart playlists v2 |
| **Descargas** | Motores nativos Qobuz y Tidal, reglas de edición, piso de 320 kbps, verificación de formato/bits en disco, etiquetado FLAC no destructivo, portadas HD y folletos `.pdf` |
| **Letras y metadatos** | Cascada por sílaba en 12 fuentes con credenciales opcionales cifradas, enriquecimiento MusicBrainz / Last.fm / AcoustID, BPM/tonalidad/energía y campos manuales protegidos |
| **Migración y sync** | Emparejamiento entre servicios por ISRC, revisión de coincidencias dudosas, lotes reanudables con límite de ritmo, diario de migración con deshacer best-effort y planificador solo-importación |
| **Reproductor y plataforma** | Motor nativo en Rust, pantalla completa, 11 temas, densidad Cómodo/Compacto, backup manifest v2 (sin secretos), logs estructurados y `ffmpeg`/`ffprobe`/`fpcalc` + Python privados empaquetados |

<details>
<summary>Lista completa de funciones incluidas</summary>

- **Biblioteca:** múltiples cuentas en sesiones aisladas, importación de carpetas locales, identidad canónica (ISRC, IDs de proveedor, Chromaprint/AcoustID), navegador virtualizado (pistas, álbumes, artistas, duplicados), densidad Cómodo/Compacto, fusión reversible de duplicados, cola humana de revisión (`/reviews`), cuarentena, smart playlists v2 (`AND`/`OR`), modos de conflicto en playlists remotas, push bidireccional opt-in, detector de playlists casi duplicadas y exportación M3U/M3U8.
- **Descargas:** tuberías nativas Qobuz y Tidal, contratos de selección de edición (ED-01..ED-04), enrutamiento por cuenta con derechos, concurrencia y reintentos configurables, historial de reparaciones, etiquetado VorbisComment no destructivo en FLAC (`METADATA_BLOCK_PICTURE` y recuperación de WebP animado), portadas HD y folletos `.pdf` automáticos.
- **Letras:** LyricsPlus V2, Kugou KRC, NetEase YRC, Spotify, Apple Music TTML, QQ Music, Musixmatch, LRCLIB y más; fijado de versión, marcas de borrado, credenciales opcionales cifradas en SQLite y sidecars `.lrc` con contenido Enhanced LRC.
- **Metadatos:** enriquecimiento en segundo plano (MusicBrainz, Last.fm, AcoustID), artistas multivalor, scoring de país/idioma/género, BPM/tonalidad/energía, créditos por rol, inspección de tags del contenedor y editor por lotes con campos manuales protegidos.
- **Reproductor y plataforma:** reproducción gapless, crossfade, ReplayGain, AGC, EQ paramétrico, encadenado 44.1/48/96 kHz, mini-reproductor y pantalla completa, visor de folletos `.pdf`, portadas animadas WebP/MP4, control en bandeja, MPRIS/D-Bus en Linux, recuperación de render WebKitGTK en Linux y plugins GStreamer mínimos (AppImage).

</details>

<details>
<summary>Capturas de la app</summary>

| | |
|---|---|
| ![Vista de biblioteca con tabla unificada del catálogo](docs/screenshots/library.png) | ![Vista de letras sincronizadas con el reproductor](docs/screenshots/lyrics.png) |
| *Catálogo virtualizado en todos los servicios* | *Letras sincronizadas en el reproductor y en `.lrc`* |
| ![Vista de descargas con cola multihilo](docs/screenshots/downloads.png) | ![Vista de cuentas con los seis servicios conectados](docs/screenshots/services.png) |
| *Cola multihilo con verificación y reintentos* | *Sesiones aisladas por servicio y cuenta* |

</details>

## Servicios soportados

| Servicio | Biblioteca y playlists | Descarga sin pérdida | Migración | Inicio de sesión |
|---|---|---|---|---|
| **Qobuz** | Favoritos, álbumes, artistas, playlists, historial | FLAC / Hi-Res | Origen y destino | Ventana de la app |
| **Tidal** | Favoritos, álbumes, artistas, playlists, historial | FLAC / Hi-Res | Origen y destino | Navegador del sistema (pegar URL final) |
| **Spotify** | Favoritos, álbumes, artistas, playlists, historial | Enrutada ⁽³⁾ | Origen y destino | Ventana de la app + Client ID y Secret propios |
| **Deezer** | Favoritos, álbumes, artistas, playlists | Enrutada ⁽³⁾ | Origen y destino | Ventana de la app |
| **SoundCloud** | Favoritos, álbumes derivados ⁽¹⁾ | Enrutada ⁽³⁾ | Origen y destino | Ventana de la app |
| **Apple Music** | Favoritos, álbumes, artistas ⁽²⁾, playlists | Enrutada ⁽³⁾ | Origen y destino | Ventana de la app |

⁽¹⁾ La API pública de SoundCloud no expone álbumes favoritos ni historial; los álbumes se derivan del `publisher_metadata` de cada like.<br>
⁽²⁾ Apple Music usa su propio importador fiel al ISRC con storefront configurable.<br>
⁽³⁾ Sin flujo descargable directo. Las pistas emparejadas se enrutan a Qobuz o Tidal (o respaldo de Amazon Music vía SongLink), y las que no tienen fuente se reportan explícitamente.

Detalle por fase en [`docs/MATRIZ_PARIDAD_IMPORTACION.md`](docs/MATRIZ_PARIDAD_IMPORTACION.md).

## Instalación

Descarga la última versión desde [**Releases**](https://github.com/MadManJohnSmith/Syncify/releases):

| Plataforma | Archivos |
|---|---|
| **Windows (x64)** | `Syncify_*_x64-setup.exe` (instalador), `Syncify-Windows-Portable.zip` |
| **Linux (x86_64)** | `*.AppImage`, `*.deb`, `Syncify-Linux-x86_64.tar.gz` |

Ambas versiones incluyen `ffmpeg`, `ffprobe`, `fpcalc` y un runtime de Python privado. El AppImage de Linux incluye además los plugins mínimos de GStreamer.

- **Linux AppImage:** requiere FUSE 2 (`libfuse2t64` en Ubuntu 24.04+). Como alternativa usa `--appimage-extract-and-run`, el `.deb` o el tarball.
- **Audio en Linux:** usa ALSA; instala `pipewire-alsa` en sistemas que solo usan PipeWire.
- **Windows SmartScreen:** los instaladores aún no están firmados. Elige *Más información* y luego *Ejecutar de todas formas*.
- **Credenciales:** cifradas en la base SQLite local de Syncify. La clave de cifrado vive en el llavero del sistema cuando está disponible y, cuando no, cae en un archivo `.crypto_key` (permisos `0600`, en tu carpeta de configuración de usuario, separado de la base de datos).

### Inicio rápido

1. **Instala** el instalador/portable de Windows o el AppImage/`.deb`/tarball de Linux desde Releases.
2. **Conecta una cuenta** en **Accounts** (añade Qobuz o Tidal para descargas nativas sin pérdida; Spotify pide además tu propio Client ID y Secret).
3. **Sincroniza y descarga** tus pistas guardadas en carpetas FLAC/MP3 normales con etiquetas, portadas y sidecars `.lrc`.

### Compilar desde fuente

Requiere **Rust** (estable), **Node.js 20+**, **Python 3.11+** y `ffmpeg`, `flac` y `fpcalc` en `PATH`. En Linux, instala las librerías nativas de `scripts/install_native_deps.sh`.

```bash
git clone https://github.com/MadManJohnSmith/Syncify.git
cd Syncify
npm install && (cd ui && npm ci)
python3 -m venv .venv && source .venv/bin/activate
pip install -r scripts/requirements.txt && playwright install chromium
npm run dev     # desarrollo con recarga en caliente de la UI
npm run build   # build de producción para tu SO
```

## Lo que aún falta

- **Favoritos locales y alcance de migración:** Marcar una pista como favorita en Syncify es un marcador local. Tus cuentas conectadas solo se escriben desde la herramienta de migración, no desde la vista de biblioteca. La migración entre servicios transfiere las coincidencias como favoritos en la cuenta de destino y no reconstruye tus playlists allí todavía.
- **Descargas vía Qobuz o Tidal:** Las pistas de Spotify, Deezer, SoundCloud o Apple Music solo se descargan si hay coincidencia en Qobuz, Tidal o respaldo de SongLink (ver [Servicios soportados](#servicios-soportados)).
- **Solo Windows y Linux:** Windows (x64) y Linux (x86_64). No hay compilación para macOS.

### Verificación y limitaciones

<!-- BETA-TAG:START -->
Última versión etiquetada: [v0.6.5](https://github.com/MadManJohnSmith/Syncify/releases/tag/v0.6.5) (2026-12-11); notas en [`docs/historico/RELEASE_NOTES_v0.6.5.md`](docs/historico/RELEASE_NOTES_v0.6.5.md).
<!-- BETA-TAG:END -->

La puerta de release solo etiqueta commits con CI en verde. Lo que ni una release ni la CI demuestran:

- **Sesión gráfica:** UI, audio, bandeja y MPRIS/D-Bus corren en sesiones E2E virtuales automáticas (Xvfb, PipeWire y D-Bus privados), y el mantenedor usa la app en Linux. Los detalles dependientes del gestor de ventanas y el uso real en Windows siguen sin verificar (#149).
- **Red en vivo:** inicio de sesión de Spotify y Tidal, sincronización y descargas FLAC de Tidal/Qobuz se probaron con cuentas reales en Linux. Deezer, SoundCloud y Apple Music no se han vuelto a verificar con cuentas reales tras la última release.
- **Endpoints de letras:** el catálogo de 12 fuentes se comprobó sin credenciales el 2026-11-14 ([matriz de letras](docs/LYRICS_PROVIDER_MATRIX.md) §4). Las fuentes que piden credenciales y el endpoint nativo de Tidal siguen sin confirmar (#182).
- **Tests de Rust ignorados:** Los 16 tests ignorados requieren red real, credenciales, BD SQLite de ejecución, almacenamiento físico o tiempo real y quedan fuera de la CI.
- **Windows:** la comprobación cruzada de `x86_64-pc-windows-msvc` no se ejecuta en la máquina Linux del mantenedor; la CI genera los instaladores de Windows.

## Hacia dónde va

- **Siguiente:** completar la verificación de escritorio de salida de beta ([`docs/CHECKLIST_SALIDA_BETA.md`](docs/CHECKLIST_SALIDA_BETA.md)) y publicar `v1.0.0`.
- **Más adaptadores de descarga:** re-verificación en vivo y rutas nativas en Rust para Deezer, SoundCloud y proveedores pendientes.
- **Migración y automatización:** conservar estructura de playlists entre servicios, disparadores automáticos (auto-descarga de nuevos favoritos, vigilancia de playlists) y mejoras previstas del flujo de descargas.
- **Localización:** internacionalización de la UI después de `v1.0.0`.

Alcance diferido: [`docs/PLAN_MEJORA_POST_BETA.md`](docs/PLAN_MEJORA_POST_BETA.md) y [`docs/adr/0002-alcance-beta.md`](docs/adr/0002-alcance-beta.md).

## Documentación

- [Índice de documentación](docs/README.md) (inglés: [docs/README.en.md](docs/README.en.md))
- Diagramas: [Recorrido del usuario](https://madmanjohnsmith.github.io/Syncify/docs/diagrams/user-journey.html), [Pipeline de descargas](https://madmanjohnsmith.github.io/Syncify/docs/diagrams/download-journey.html), [Cuidado de la biblioteca](https://madmanjohnsmith.github.io/Syncify/docs/diagrams/library-care.html), [Arquitectura](https://madmanjohnsmith.github.io/Syncify/docs/diagrams/architecture.html)
- [Borrador de notas v1.0.0](docs/RELEASE_NOTES_v1.0.0_DRAFT.md), [Historial de cambios](CHANGELOG.md), [Seguridad](SECURITY.md), [Guía para contribuir](CONTRIBUTING.md)
- [Glosario](GLOSSARY.md), [Crates del workspace](crates/README.md), [Assets de marca](brand/README.es.md)

## Contribuir

Abre un PR contra `main`, la rama en la que corre la CI y de la que salen las releases. Consulta [`CONTRIBUTING.md`](CONTRIBUTING.md) para los checks obligatorios, [`SECURITY.md`](SECURITY.md) para reportar vulnerabilidades en privado y [Discussions](https://github.com/MadManJohnSmith/Syncify/discussions) para dudas.

## Licencia

Copyright © 2026 Alan Daniel Salas Parada. Software libre bajo [GPL-3.0-or-later](LICENSE). Spotify, Qobuz, Tidal, Deezer, SoundCloud y Apple Music son marcas registradas de sus respectivos dueños; Syncify no está afiliado ni respaldado por ninguno de ellos.
