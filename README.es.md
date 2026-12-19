<div align="center">

<p>
  <img src="brand/svg-fijo/syncify-lockup-horizontal.svg" alt="Syncify" height="52">
</p>

**Toda tu biblioteca musical. Máxima calidad. Bajo tu control.**

Conecta Qobuz, Tidal, Spotify, Deezer, SoundCloud y Apple Music. Importa tu
biblioteca, descárgala en la mejor calidad disponible y conserva una
biblioteca local perfectamente organizada, con archivos reales, lista para
Symfonium, Plexamp, Roon o cualquier reproductor que quieras.

[English](README.md) · [Español](README.es.md)

**[⬇ Descargar última versión](https://github.com/MadManJohnSmith/Syncify/releases/latest)**
· [Sitio del producto](https://madmanjohnsmith.github.io/Syncify/)
· [Compilar desde fuente](#compilar-desde-fuente)
· [Documentación](docs/README.md)

> **Estado de la release (2026-12-19):** la última versión publicada es
> [Syncify v0.6.5](https://github.com/MadManJohnSmith/Syncify/releases/tag/v0.6.5),
> una versión de estabilización en el camino a la salida de beta (borrador de
> notas `v1.0.0` en
> [`docs/RELEASE_NOTES_v1.0.0_DRAFT.md`](docs/RELEASE_NOTES_v1.0.0_DRAFT.md)).
> Consulta [verificación y limitaciones](#verificación-y-limitaciones) para
> saber qué no está verificado en un entorno real.

[![Release](https://img.shields.io/github/v/release/MadManJohnSmith/Syncify?style=flat-square&logo=github)](https://github.com/MadManJohnSmith/Syncify/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/MadManJohnSmith/Syncify/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/MadManJohnSmith/Syncify/actions/workflows/ci.yml)
[![Licencia: GPL-3.0-or-later](https://img.shields.io/badge/Licencia-GPL--3.0--or--later-blue?style=flat-square)](LICENSE)
[![Tauri v2](https://img.shields.io/badge/Tauri-v2-24C8D8?style=flat-square&logo=tauri&logoColor=white)](https://tauri.app/)
[![Rust Core](https://img.shields.io/badge/Rust-Core%20Engine-DEA584?style=flat-square&logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![Vue 3](https://img.shields.io/badge/Vue.js-v3-4FC08D?style=flat-square&logo=vue.js&logoColor=white)](https://vuejs.org/)
[![TailwindCSS](https://img.shields.io/badge/Tailwind-v4-38B2AC?style=flat-square&logo=tailwindcss&logoColor=white)](https://tailwindcss.com/)
[![SQLite](https://img.shields.io/badge/SQLite-WAL%20Mode-003B57?style=flat-square&logo=sqlite&logoColor=white)](https://www.sqlite.org/)

**Windows** instalador y portable · **Linux** AppImage, DEB y tarball

</div>

---

## Véalo en acción

![Panel de Syncify — resumen de biblioteca, fuentes por servicio y estadísticas de descarga](docs/screenshots/dashboard.png)

| | |
|---|---|
| ![Library — todo tu catálogo en una tabla](docs/screenshots/library.png) | ![Letras sincronizadas con el reproductor integrado](docs/screenshots/lyrics.png) |
| *Todo tu catálogo, unificado* | *Letras sincronizadas, guardadas como .lrc* |
| ![Downloads — cola con hilos y reintentos](docs/screenshots/downloads.png) | ![Seis servicios conectados en el onboarding](docs/screenshots/services.png) |
| *Un motor de descargas que controlas* | *Un login por servicio, todo queda sincronizado* |

---

## ¿Por qué Syncify?

Los servicios de streaming te alquilan la música. Si te vas — o el servicio
pierde una licencia, o quitan una pista — tu biblioteca se va contigo. Syncify
le da la vuelta: convierte "tu" catálogo en *tu* catálogo.

- **Cambia de servicio sin dejar tu música atrás.** Importa tus favoritos,
  álbumes, artistas y playlists — más compras e historial de escucha cuando el
  proveedor los expone — y migra a otro servicio, o descárgalo y sé dueño de
  verdad. La cobertura no es idéntica en todos los proveedores; la
  [matriz de paridad de importación](docs/MATRIZ_PARIDAD_IMPORTACION.md) tiene
  la verdad servicio por servicio.
- **Archivos reales, no licencias.** Las descargas quedan como FLAC
  correctamente etiquetado (hasta Hi-Res 24-bit/192 kHz) o MP3, verificado en
  disco contra lo que el proveedor prometió.
- **Una biblioteca, todos los servicios.** Una sola importación reúne en una
  biblioteca deduplicada todos los servicios que conectes, y el motor reconoce
  la misma canción venga de donde venga. Marcar una pista como favorita dentro
  de Syncify es una marca **local**: tus cuentas solo se escriben desde la
  herramienta de migración, no desde la vista de biblioteca.

## Capacidades principales

- **Importación unificada multi-servicio:** Qobuz, Tidal, Spotify, Deezer,
  SoundCloud, Apple Music y **carpetas de música locales** — pistas, álbumes,
  artistas y playlists. Los archivos físicos se emparejan contra catálogos de
  streaming por ISRC y hash de audio con puntuación unificada de metadatos.
- **Cascada de descarga verificada:** tuberías nativas sin pérdida (Qobuz ↔
  Tidal) que priorizan FLAC/CD entre proveedores antes de degradar, imponiendo
  un piso estricto de 320 kbps y verificación física en disco.
- **Letras karaoke por sílaba:** cascada automática guiada por calidad
  (`syllable > word > line > plain`) con 12 fuentes reordenables por el usuario
  sobre 10 redes — incluyendo LyricsPlus V2, Kugou KRC, NetEase YRC, Spotify
  Color, Apple Music TTML y LRCLIB — con credenciales opcionales cifradas y
  exportación de sidecars `.lrc` (con formato Enhanced LRC por sílaba). Detalles en la
  [matriz de letras](docs/LYRICS_PROVIDER_MATRIX.md).
- **Reproductor de audio nativo:** mini-reproductor integrado y pantalla
  completa con letras fluidas por sílaba o palabra, folletos digitales (`.pdf`),
  carátulas animadas, reproducción gapless, crossfade, ReplayGain y EQ.
- **11 temas en runtime:** cinco paletas estándar (`syncify`, `tinta`,
  `camaleon`, `consola` y `riso` en papel cálido) más seis paletas de
  servicio, con tinte dinámico de portada ajustado automáticamente para
  contraste WCAG AA.
- **Migración entre servicios:** empareja pistas primero por ISRC y luego por
  título y artista, revisa coincidencias dudosas y transfiere lo encontrado como
  **favoritos en la cuenta de destino**. Aún no reconstruye tus playlists allí.
- **Metadatos y salud de biblioteca:** artistas múltiples, países, BPM,
  tonalidad y energía desde MusicBrainz, AcoustID y Last.fm; portadas en alta
  resolución (y animadas) bajo `~/Music/Syncify`; detección de duplicados con
  fusión reversible, cola de revisión de identidades (`/reviews`), chequeos de
  integridad y playlists inteligentes por reglas.

## Cómo funciona

1. **Conecta una cuenta.** La app abre un flujo de login seguro por servicio
   (OAuth/captura de sesión en el navegador) y guarda tus credenciales cifradas
   en tu máquina.
2. **Importa.** Un motor unificado en Rust recorre la API del servicio con
   paginación, resuelve la identidad canónica de cada pista (ISRC, IDs del
   proveedor), la enriquece y la persiste transaccionalmente en tu biblioteca
   SQLite local.
3. **Descarga.** Pipelines nativos manejan el formato de entrega de cada
   proveedor — Qobuz sirve URL directas de FLAC y Tidal entrega flujos
   segmentados que el pipeline ensambla — escriben archivos FLAC/MP3 reales con
   metadatos, portadas y letras embebidas, y verifican lo escrito en disco.
4. **Disfrútala donde quieras.** El resultado es un árbol de carpetas plano
   con archivos sidecar — sin encierro propietario. Apunta Symfonium, Plexamp,
   Roon o cualquier reproductor y funciona.

Bajo el capó: una app de escritorio **Tauri 2** (núcleo Rust + UI en Vue 3) con
IPC tipado, un motor multihilo de descarga/reparación y un esquema local
endurecido a lo largo de **más de 145 migraciones SQL**
(`src-tauri/migrations/`). Los logins de servicios y el fingerprinting corren
por puentes Python pequeños y auditados (Playwright, Mutagen, AcoustID).

### Diagramas interactivos de arquitectura

Haz clic en cualquier tarjeta para abrir la versión interactiva (hover,
arrastre y zoom).

<table width="100%">
<tr>
  <td width="50%" valign="top">
    <a href="https://madmanjohnsmith.github.io/Syncify/docs/diagrams/user-journey.html"><img src="docs/diagrams/user-journey.png" alt="De la cuenta a tu música" width="100%"></a>
    <p align="center"><a href="https://madmanjohnsmith.github.io/Syncify/docs/diagrams/user-journey.html"><b>De la cuenta a tu música</b></a> — lo que Syncify hace por ti</p>
  </td>
  <td width="50%" valign="top">
    <a href="https://madmanjohnsmith.github.io/Syncify/docs/diagrams/download-journey.html"><img src="docs/diagrams/download-journey.png" alt="Qué pasa cuando descargas una canción" width="100%"></a>
    <p align="center"><a href="https://madmanjohnsmith.github.io/Syncify/docs/diagrams/download-journey.html"><b>Qué pasa cuando descargas</b></a> — de tu servicio a tu disco, paso a paso</p>
  </td>
</tr>
<tr>
  <td width="50%" valign="top">
    <a href="https://madmanjohnsmith.github.io/Syncify/docs/diagrams/library-care.html"><img src="docs/diagrams/library-care.png" alt="Cómo Syncify cuida tu biblioteca" width="100%"></a>
    <p align="center"><a href="https://madmanjohnsmith.github.io/Syncify/docs/diagrams/library-care.html"><b>Tu biblioteca, cuidada</b></a> — sincronización, orden y recuperación solos</p>
  </td>
  <td width="50%" valign="top">
    <a href="https://madmanjohnsmith.github.io/Syncify/docs/diagrams/architecture.html"><img src="docs/diagrams/architecture.png" alt="Bajo el capó" width="100%"></a>
    <p align="center"><a href="https://madmanjohnsmith.github.io/Syncify/docs/diagrams/architecture.html"><b>Bajo el capó</b></a> — cómo encajan las piezas (para los curiosos)</p>
  </td>
</tr>
</table>

## Servicios soportados

| Servicio | Favoritos | Álbumes/Artistas | Playlists | Historial | Destino de migración |
|---|---|---|---|---|---|
| **Qobuz** | ✅ | ✅ | ✅ | ✅ | ✅ |
| **Tidal** | ✅ | ✅ | ✅ | ✅ | ✅ |
| **Spotify** | ✅ | ✅ | ✅ | ✅ | ✅ |
| **Deezer** | ✅ | ✅ | ✅ | — ⁽¹⁾ | ✅ |
| **SoundCloud** | ✅ | ✅ ⁽²⁾ | — ⁽¹⁾ | — ⁽¹⁾ | ✅ |
| **Apple Music** | ✅ ⁽³⁾ | ✅ ⁽³⁾ | ✅ | — | ✅ |

⁽¹⁾ La API pública del proveedor no lo expone — Syncify avisa en vez de fingir.
⁽²⁾ Se derivan del `publisher_metadata` de cada like; la API no tiene endpoint de álbumes favoritos.
⁽³⁾ Apple Music importa por su propio importador fiel al ISRC (storefront configurable); el camino del motor unificado está documentado en la matriz de paridad.

La matriz completa y honesta por fase vive en
[`docs/MATRIZ_PARIDAD_IMPORTACION.md`](docs/MATRIZ_PARIDAD_IMPORTACION.md).

## Instalación

Descarga la última build en la página de
[**Releases**](https://github.com/MadManJohnSmith/Syncify/releases):

| Plataforma | Archivos |
|---|---|
| **Windows** | `Syncify_*_x64-setup.exe` (instalador) · `Syncify-Windows-Portable.zip` |
| **Linux** | `*.AppImage` · `*.deb` · `Syncify-Linux-x86_64.tar.gz` (binario crudo + binarios incluidos) |

Ambas plataformas empaquetan sus propias herramientas externas (`ffmpeg`,
`ffprobe`, `fpcalc` / Chromaprint, además de los plugins mínimos de GStreamer
en el AppImage de Linux y un runtime privado de Python para los puentes de
servicios), así que una instalación nueva no necesita pasos extra.

Notas por plataforma:

- **Los logins varían por servicio.** Qobuz, Deezer, SoundCloud y Apple Music
  inician sesión en una ventana propia de la app. Tidal usa tu navegador del
  sistema (pegas la dirección final de redirección en la app). Spotify usa una
  ventana de la app y necesita **tu propio Client ID y Client Secret de la API
  de Spotify**.
- **El AppImage necesita FUSE 2** en el sistema (Ubuntu 23.04+ lo trae como
  `libfuse2t64`). Si no arranca, usa `--appimage-extract-and-run`, o instala el
  DEB o el tarball.
- **El audio en Linux** va por ALSA; en un sistema solo-PipeWire instala
  `pipewire-alsa` (o los plugins de ALSA).
- **En Windows**, el instalador aún no está firmado: SmartScreen puede mostrar
  "Windows protegió tu PC" una vez — elige *Más información* → *Ejecutar de
  todas formas*.

Las credenciales se cifran y se guardan en la base de datos SQLite propia de
Syncify dentro de la carpeta de perfil de la app. La clave de cifrado vive en
el llavero de tu sistema operativo cuando hay uno disponible, y si no (Linux
sin sesión gráfica, sin Secret Service) cae a un archivo `.crypto_key` con
permisos `0600` en tu carpeta de configuración, aparte de la base de datos.

> ¿Compilando desde fuente? Mira
> [`src-tauri/binaries/README.md`](src-tauri/binaries/README.md) para saber
> cómo se proveen los binarios empaquetados en builds locales de producción.

## Preguntas frecuentes

**¿Sobrevive mi biblioteca si desinstalo Syncify?**
Sí. Las descargas son archivos FLAC/MP3 en carpetas normales, con portadas y
letras `.lrc` como sidecars. Symfonium, Plexamp, Roon o cualquier reproductor
las lee directamente sin encierro propietario.

**¿Dónde viven las credenciales de mis servicios?**
Cifradas dentro de la base de datos SQLite propia de Syncify en tu perfil
local. La clave de cifrado vive en el llavero del sistema operativo
(Administrador de credenciales en Windows, Secret Service en Linux) cuando está
disponible; si no, cae a un archivo `.crypto_key` con permisos `0600` en tu
carpeta de configuración, aparte de la base de datos. Ninguna credencial se
escribe nunca en un archivo de configuración plano.

**¿Qué calidad puedo esperar?**
El motor apunta al mejor nivel que cada servicio ofrezca (FLAC hasta Hi-Res
24-bit/192 kHz) y baja de nivel si no está disponible. En el fallback cruzado
Qobuz→Tidal se prefiere la capa sin pérdida antes de cualquier paso con pérdida,
y se rechazan candidatos por debajo de 320 kbps. Cada archivo se verifica en
disco antes de darse por bueno.

**¿Puedo descargar de Spotify, Deezer, SoundCloud o Apple Music?**
De esos servicios, directamente, no. Los motores de descarga encaminan cada
coincidencia a una tubería nativa de entrega (Qobuz y Tidal) o a un respaldo de
Amazon Music vía SongLink; Spotify, Deezer, SoundCloud y Apple Music no
ofrecen un flujo descargable. Las pistas sin fuente se informan explícitamente
en vez de saltarse en silencio.

**¿Hay versión para macOS?**
No. Windows (instalador y portable) y Linux (AppImage, DEB, tarball) son las
plataformas soportadas.

**¿Syncify sigue en beta?**
Actualmente sí — v0.6.5 es la última build de estabilización etiquetada mientras
corre el checklist final de salida de beta. Consulta
[verificación y limitaciones](#verificación-y-limitaciones).

### Verificación y limitaciones

Publicada como
[v0.6.5](https://github.com/MadManJohnSmith/Syncify/releases/tag/v0.6.5)
(2026-12-11). La puerta de release solo permite un tag sobre un commit con CI
en verde; notas en
[las notas de la versión 0.6.5](docs/historico/RELEASE_NOTES_v0.6.5.md). Lo
que ni la release ni la CI en verde demuestran:

- **Sesión gráfica:** UI, audio, bandeja y MPRIS/D-Bus están cubiertos por una
  batería E2E automática en sesión virtual (Xvfb, PipeWire y D-Bus privados), y
  el mantenedor usa la app en Linux. El comportamiento que depende del gestor
  de ventanas y el uso real en escritorio Windows no están verificados (#149).
- **Red en vivo:** se ejercitaron con cuentas reales en Linux el login de
  Spotify y Tidal, la sincronización de biblioteca y las descargas FLAC de
  Tidal y Qobuz. **Sin verificar aún con cuentas reales tras esta release:**
  Deezer, SoundCloud y Apple Music. El enriquecimiento externo está ejercitado
  solo en parte.
- **Endpoints de letras:** el catálogo de 12 fuentes se re-verificó contra
  endpoints en vivo el 2026-11-14 sin credenciales
  ([matriz de letras](docs/LYRICS_PROVIDER_MATRIX.md) §4). Las fuentes que
  dependen de credenciales y el endpoint nativo de letras de Tidal siguen sin
  confirmar (#182).
- **Tests de Rust ignorados:** Los 16 tests ignorados —fuera de CI porque
  necesitan red real, credenciales reales, una base SQLite de ejecución,
  almacenamiento físico o medida de tiempo real— no se han ejercitado.
- **Windows:** la comprobación cruzada de `x86_64-pc-windows-msvc` no se ha
  ejecutado en esta máquina, aunque la CI produce los instaladores de Windows.

## Compilar desde fuente

Requisitos: **Rust** (estable), **Node.js 20+**, **Python 3.11+** y `ffmpeg`,
`flac` y `fpcalc` en tu `PATH`. En Linux, instala las dependencias nativas que
lista `scripts/install_native_deps.sh`:

```bash
git clone https://github.com/MadManJohnSmith/Syncify.git
cd Syncify

# CLI de Tauri (raíz del repo) + dependencias del frontend
npm install
cd ui && npm ci && cd ..

# Puentes Python (logins de servicios, metadatos, fingerprinting)
python3 -m venv .venv
source .venv/bin/activate
pip install -r scripts/requirements.txt
playwright install chromium

# Modo desarrollo (con recarga en caliente de la UI)
npm run dev

# Build de producción (instalador para tu SO)
npm run build
```

## Documentación

El índice completo de especificaciones vigentes, ADRs, matrices vivas y
evidencia histórica está en [`docs/README.md`](docs/README.md) (versión en
inglés: [`docs/README.en.md`](docs/README.en.md)).

| Documento | Propósito |
|---|---|
| [`docs/README.md`](docs/README.md) | Mapa completo de documentación (specs, 26 ADR, colas vivas) |
| [`docs/RELEASE_NOTES_v1.0.0_DRAFT.md`](docs/RELEASE_NOTES_v1.0.0_DRAFT.md) | Borrador de notas de versión y checklist previo a la `v1.0.0` |
| [`docs/CHECKLIST_SALIDA_BETA.md`](docs/CHECKLIST_SALIDA_BETA.md) | Recorridos de escritorio para salir de beta |
| [`CHANGELOG.md`](CHANGELOG.md) | Historial de versiones siguiendo Keep a Changelog |
| [`SECURITY.md`](SECURITY.md) | Reporte privado de vulnerabilidades y manejo de credenciales |
| [`CONTRIBUTING.md`](CONTRIBUTING.md) | Comandos de verificación, rutas de CI y puertas de documentación |
| [`GLOSSARY.md`](GLOSSARY.md) | Vocabulario de dominio (pista vs. fuente vs. edición) |
| [`AGENTS.md`](AGENTS.md) | Mapa del repositorio para agentes |
| [`brand/README.es.md`](brand/README.es.md) | Logos, isotipos, fuentes y tokens oficiales de Syncify |
| [`website/index.html`](website/index.html) | Sitio interactivo del producto (publicado vía GitHub Pages) |

## Contribuir

Las contribuciones son bienvenidas. Haz fork, crea una rama enfocada y abre un
PR contra `main` — la rama de integración sobre la que corre CI y de la que
salen las releases. Mira [`CONTRIBUTING.md`](CONTRIBUTING.md) para los comandos
exactos.

¿Encontraste un bug? [Abre un issue](https://github.com/MadManJohnSmith/Syncify/issues)
con la plantilla de bugs — nunca incluyas credenciales ni tokens. Para
vulnerabilidades de seguridad, sigue [`SECURITY.md`](SECURITY.md).

## Licencia

Syncify es software libre licenciado bajo la
**GNU General Public License v3.0 o posterior (`GPL-3.0-or-later`)**. Consulta
[`LICENSE`](LICENSE) para el texto completo.

---

<div align="center">

<sub>Sincroniza · Descarga · Organiza — <a href="README.md">English version</a></sub>

</div>
