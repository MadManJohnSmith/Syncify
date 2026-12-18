<div align="center">

# Syncify

**Toda tu biblioteca musical. Máxima calidad. Bajo tu control.**

Conecta Qobuz, Tidal, Spotify, Deezer, SoundCloud y Apple Music. Importa tu
biblioteca, descárgala en la mejor calidad disponible y conserva una
biblioteca local perfectamente organizada, con archivos reales, lista para
Symfonium, Plexamp o cualquier reproductor que quieras.

[English](README.md) · [Español](README.es.md)

**[⬇ Descarga la última versión](https://github.com/MadManJohnSmith/Syncify/releases/latest)**
· [Compila desde fuente](#compilar-desde-fuente) · [Documentación](docs/README.md)

> **Estado de la release (2026-12-11):** las funciones de abajo están
> publicadas en [Syncify v0.6.5](https://github.com/MadManJohnSmith/Syncify/releases/tag/v0.6.5),
> una versión de estabilización en el camino a la salida de beta. El
> enlace de descarga de arriba apunta a ella. Consulta
> [verificación y limitaciones](#verificación-y-limitaciones) para saber qué no
> está verificado en un entorno real.

[![Release](https://img.shields.io/github/v/release/MadManJohnSmith/Syncify?style=flat-square&logo=github)](https://github.com/MadManJohnSmith/Syncify/releases/latest)
[![CI](https://github.com/MadManJohnSmith/Syncify/actions/workflows/ci.yml/badge.svg)](https://github.com/MadManJohnSmith/Syncify/actions/workflows/ci.yml)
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
  correctamente etiquetado (hasta Hi-Res 24-bit/192 kHz) o MP3, verificado
  contra lo que el proveedor prometió.
- **Una biblioteca, todos los servicios.** Una sola importación reúne en una
  biblioteca deduplicada todos los servicios que conectes, y el motor
  reconoce la misma canción venga de donde venga. Marcar una pista como
  favorita dentro de Syncify es una marca **local**: tus cuentas solo se
  escriben desde la herramienta de migración, no desde la vista de biblioteca.

## ¿Qué puedes hacer con Syncify?

- **Importa tu biblioteca** de Qobuz, Tidal, Spotify, Deezer, SoundCloud,
  Apple Music, o tus **carpetas de música locales** — pistas, álbumes,
  artistas y playlists. Escanea tus archivos físicos del disco y deduplícalos
  frente a catálogos de streaming por ISRC y hash de audio, con paridad de
  puntuación de metadatos.
- **Reproduce con el reproductor integrado**: reproductor unificado centrado en
  la barra inferior con expansión de carátula al hover, y un reproductor a
  pantalla completa con letras sincronizadas (`.lrc`) con auto-desplazamiento,
  visualizador de folletos digitales (`.pdf`) y carátulas animadas.
- **Migra entre servicios**: elige origen, elige destino, revisa las
  coincidencias y transfiere. Syncify primero empareja por ISRC y después por
  título y artista, y transfiere lo que encuentra como **favoritos en la
  cuenta de destino**. Aún no reconstruye tus playlists allí.
- **Descarga con cascada de calidad estricta**: fallback cruzado sin pérdida
  (Qobuz ↔ Tidal) que prioriza calidad FLAC/CD entre servicios antes de degradar,
  imponiendo un piso mínimo estricto de 320 kbps y verificación física en disco.
- **Metadatos de nivel profesional automáticos**: artistas múltiples,
  colaboraciones y compilaciones bien resueltas, países, BPM, tonalidad y
  energía — desde MusicBrainz, AcoustID y Last.fm.
- **Letras sincronizadas como `.lrc`**, resueltas con un catálogo de 12 fuentes
  sobre 10 redes que el usuario puede reordenar, con mejora secuencial —un
  acierto de línea no oculta uno de palabra más abajo— y karaoke palabra a
  palabra en el reproductor a pantalla completa cuando la fuente trae timings
  de palabra. La evidencia de endpoints en vivo está en la
  [matriz de letras](docs/LYRICS_PROVIDER_MATRIX.md).
- **Portadas en alta resolución** (incluidas animadas) guardadas junto a tu
  música, organizadas en carpetas por artista y álbum bajo `~/Music/Syncify`.
- **Manténla sana**: deduplicación y fusión, auditorías de identidad del
  catálogo, chequeos de integridad y un pipeline de reparación con historial
  auditable.
- **Playlists inteligentes** con reglas, construidas sobre tu propia
  biblioteca.

## Cómo funciona

1. **Conecta una cuenta.** La app abre un flujo de login seguro por servicio
   (OAuth/captura de sesión en el navegador) y guarda tus credenciales
   cifradas en tu máquina.
2. **Importa.** Un motor unificado en Rust recorre la API del servicio con
   paginación, resuelve la identidad canónica de cada pista (ISRC, IDs del
   proveedor), la enriquece y la persiste transaccionalmente, con retry,
   en tu biblioteca SQLite local.
3. **Descarga.** Pipelines nativos manejan el formato de entrega de cada
   proveedor — Qobuz sirve URL directas de FLAC y Tidal entrega flujos
   segmentados que el pipeline ensambla — y escriben archivos FLAC/MP3 reales
   con metadatos, portadas y letras embebidas, y verifican que lo que
   aterrizó en disco coincide con lo prometido.
4. **Disfrútala donde quieras.** El resultado es un árbol de carpetas plano
   con archivos sidecar — sin encierro propietario. Apunta Symfonium,
   Plexamp, Roon o cualquier reproductor y funciona.

Bajo el capó: una app de escritorio **Tauri 2** (núcleo Rust + UI en Vue 3)
con IPC tipado, un motor de descarga/reparación multihilo y un esquema local
endurecido a lo largo de **130 migraciones SQL** (`src-tauri/migrations/`).
Los logins de servicios
corren por puentes Python pequeños y auditados (Playwright, Mutagen, AcoustID).

### Cómo encaja todo

Cada tarjeta es un diagrama vivo — ábrelo para pasar el ratón, arrastrar y ampliar.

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

Diagramas en español: [de la cuenta a tu música](docs/diagrams/user-journey.html) · [qué pasa cuando descargas](docs/diagrams/download-journey.html) · [tu biblioteca, cuidada](docs/diagrams/library-care.html) · [bajo el capó](docs/diagrams/architecture.html)

## Servicios soportados

| | Favoritos | Álbumes/Artistas | Playlists | Historial | Destino de migración |
|---|---|---|---|---|---|
| **Qobuz** | ✅ | ✅ | ✅ | ✅ | ✅ |
| **Tidal** | ✅ | ✅ | ✅ | ✅ | ✅ |
| **Spotify** | ✅ | ✅ | ✅ | ✅ | ✅ |
| **Deezer** | ✅ | ✅ | ✅ | — ⁽¹⁾ | ✅ |
| **SoundCloud** | ✅ | ✅ ⁽²⁾ | — ⁽¹⁾ | — ⁽¹⁾ | ✅ |
| **Apple Music** | ✅ ⁽³⁾ | ✅ ⁽³⁾ | ✅ | — | ✅ |

⁽¹⁾ La API pública del proveedor no lo expone — Syncify avisa en vez de fingir.
⁽²⁾ Se derivan del `publisher_metadata` de cada like; la API no tiene endpoint de álbumes favoritos.
⁽³⁾ Apple Music importa por su propio importador fiel al ISRC (storefront
configurable); el camino del motor unificado está documentado en la matriz
de paridad.

La matriz completa y honesta por fase vive en
[`docs/MATRIZ_PARIDAD_IMPORTACION.md`](docs/MATRIZ_PARIDAD_IMPORTACION.md).

## Instalación

Descarga la última build de la página de
[**Releases**](https://github.com/MadManJohnSmith/Syncify/releases):

| Plataforma | Archivos |
|---|---|
| **Windows** | `Syncify_*_x64-setup.exe` (instalador) · `Syncify-Windows-Portable.zip` |
| **Linux** | `*.AppImage` · `*.deb` · `Syncify-Linux-x86_64.tar.gz` (binario crudo + binarios incluidos) |

Las dos plataformas empaquetan sus propias copias de las herramientas
externas, así que una instalación reciente no tiene nada más que descargar ni
configurar:

- `ffmpeg`, `ffprobe` y `fpcalc` (Chromaprint) viajan como entradas
  `bundle.externalBin`; el AppImage de Linux lleva además los plugins mínimos
  de GStreamer, sin los que arrancaría pero no sonaría.
- Un runtime de Python privado con los puentes de servicios ya instalados, así
  que nunca se pide el Python del sistema.

Algunas funciones dependen de algo que los paquetes no pueden incluir:

- **Los logins varían por servicio.** Qobuz, Deezer, SoundCloud y Apple Music
  inician sesión en una ventana de login de la propia app (la app pide al
  sistema de ventanas que la ponga al frente; no está verificado con todos los
  gestores de ventanas). Tidal usa tu navegador del sistema: al terminar pegas la dirección
  final en la app. Spotify también usa una ventana de la app, pero necesita
  **tu propio Client ID y Client Secret de la API de Spotify** (la tarjeta de
  Spotify indica dónde ingresarlos); con ellos además muestra tu plan.
- **El AppImage necesita FUSE 2** en el sistema (Ubuntu 23.04+ lo trae como
  `libfuse2t64`). Si no arranca, ejecútalo con `--appimage-extract-and-run`, o
  usa el DEB o el tarball.
- **El audio en Linux** va por ALSA; en un sistema solo-PipeWire instala
  `pipewire-alsa` (o los plugins de ALSA).
- **En Windows**, el instalador aún no está firmado: SmartScreen puede mostrar
  una vez "Windows protegió tu PC" — elige *Más información* → *Ejecutar de
  todas formas*.

Después:

1. Corre el asistente de primera ejecución: conecta tus cuentas, elige tu
   carpeta de música, listo. Las credenciales se cifran y se guardan en la
   base de datos SQLite propia de Syncify, dentro de la carpeta de perfil de
   la app. La clave de cifrado vive en el llavero de tu sistema operativo
   cuando hay uno disponible, y si no (Linux sin sesión gráfica, sin Secret
   Service) cae a un archivo `.crypto_key` con permisos `0600` en tu carpeta de
   configuración, aparte de la base de datos: en esos Linux esa es la vía prevista, no un fallo.

> ¿Compilando desde fuente? Mira
> [`src-tauri/binaries/README.md`](src-tauri/binaries/README.md) para saber
> cómo se proveen los binarios empaquetados en builds locales de producción.

## Preguntas frecuentes

**¿Sobrevive mi biblioteca si desinstalo Syncify?**

Sí. Las descargas son archivos FLAC/MP3 en carpetas normales, con portadas y
letras `.lrc` como sidecars. Ninguna base de datos propietaria las mantiene
juntas: Symfonium, Plexamp, Roon o cualquier reproductor las lee
directamente.

**¿Dónde viven las credenciales de mis servicios?**

Cifradas dentro de la base de datos SQLite propia de Syncify, en la carpeta
de perfil de la app en tu máquina. La clave de cifrado se guarda en el
llavero de tu sistema operativo cuando hay uno disponible — el Administrador
de credenciales en Windows, el Secret Service (GNOME Keyring/KWallet) en
Linux; donde no lo hay (Linux sin sesión gráfica, sin Secret Service), la
clave cae a un archivo `.crypto_key` con permisos `0600` en tu carpeta de
configuración, aparte de la base de datos. Cada login corre en la ventana de login de la app o en tu navegador del sistema y ninguna credencial se escribe
nunca en un archivo de configuración plano.

**¿Qué calidad puedo esperar?**

El motor apunta al mejor nivel que cada servicio ofrezca (FLAC hasta Hi-Res
24-bit/192 kHz) y baja de nivel cuando ese no está. En el fallback cruzado
Qobuz→Tidal se prefiere la capa sin pérdida antes de cualquier paso con pérdida,
y un candidato por debajo de 320 kbps se rechaza en vez de escribirse. Cada
archivo se re-inspecciona en disco y se verifica contra lo que el proveedor
prometió antes de darse por bueno.

**¿Hay versión para macOS?**

No. Windows (instalador y portable) y Linux (AppImage, DEB, tarball) son las
plataformas soportadas.

**¿Puedo descargar de Spotify, Deezer, SoundCloud o Apple Music?**

De esos servicios, directamente, no. Los motores de descarga funcionan hoy
encaminando la coincidencia a una tubería nativa de entrega (Qobuz y Tidal) o,
pasando por una resolución SongLink, a un respaldo de Amazon Music; Spotify,
Deezer, SoundCloud y Apple Music no ofrecen un flujo descargable. En la
práctica la app marca qué pistas no encontraron fuente en vez de saltarlas en
silencio.

**¿Está terminada la app?**

No, y esta página no lo afirma. Syncify es previo a la 1.0, y las funciones
descritas arriba están publicadas en v0.6.5. La release no demuestra el
comportamiento en entornos reales pendiente de
[verificación y limitaciones](#verificación-y-limitaciones).

### Verificación y limitaciones

Publicada como
[v0.6.5](https://github.com/MadManJohnSmith/Syncify/releases/tag/v0.6.5)
(2026-12-11). La puerta de release solo deja existir un tag sobre una revisión
con una corrida de CI en verde, así que el tag no puede apuntar a un commit que
no la pasó; notas en
[las notas de la versión 0.6.5](docs/historico/RELEASE_NOTES_v0.6.5.md). Lo que
ni la release ni la CI en verde demuestran —cada punto con su ticket de
verificación—:

- **La sesión gráfica.** El diseño de la UI, el audio, la bandeja y MPRIS/D-Bus
  los cubre una batería automática de extremo a extremo en una sesión virtual
  (Xvfb, PipeWire y D-Bus privados), y el mantenedor ha usado la app en un
  escritorio Linux. El comportamiento que depende del gestor de ventanas (por
  ejemplo, que las ventanas de login pasen al frente) y el uso en un escritorio
  Windows no están verificados (#149).
- **La red en vivo.** El mantenedor ejercitó con cuentas reales, en Linux, el
  login de Spotify y Tidal, la sincronización de la biblioteca y las descargas
  de Tidal y Qobuz (FLAC). **Sin verificar aún con cuentas reales tras esta
  release:** Deezer, SoundCloud y Apple Music. El
  enriquecimiento de metadatos contra servicios reales (MusicBrainz, Last.fm,
  AcoustID) está ejercitado solo en parte.
- **Endpoints de letras.** El catálogo de 12 fuentes se re-verificó contra
  endpoints en vivo el 2026-11-14, sin credenciales (ver la
  [matriz de letras](docs/LYRICS_PROVIDER_MATRIX.md) §4). Las fuentes que
  dependen de credenciales y el endpoint nativo de letras de Tidal siguen sin
  confirmar (#182), y la release no ejercitó la resolución in-app contra
  servicios reales.
- **Tests de Rust ignorados.** Los 16 tests ignorados —fuera de CI porque
  necesitan red real, credenciales reales, una base SQLite de ejecución,
  almacenamiento físico o medida de tiempo real— no se han ejercitado.
- **Windows.** La comprobación cruzada del target `x86_64-pc-windows-msvc` no
  se ha ejecutado en esta máquina, aunque la CI produjo los instaladores de
  Windows.

Nada de eso lo demuestran ni la release ni la CI en verde, así que nada de eso
debe anunciarse como funcionando.

Las insignias `Release` y `CI` de arriba no informan sobre los puntos de esta
lista.

## Compilar desde fuente

Requisitos: **Rust** (estable), **Node.js 20+**, **Python 3.11+** y `ffmpeg`,
`flac` y `fpcalc` en tu `PATH`. En Linux además necesitas los paquetes nativos
que lista `scripts/install_native_deps.sh` (cabeceras de desarrollo de
WebKit2GTK/GTK, ffmpeg y el resto de herramientas de build/test); la CI los
instala con `sudo bash scripts/install_native_deps.sh`.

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

## Índice de documentación

Todo lo consultable, agrupado por lo que responde. El índice maestro es
[`docs/README.md`](docs/README.md) (la versión inglesa es
[`docs/README.en.md`](docs/README.en.md)). Los documentos marcados **EN** solo
están en inglés hoy.

### Empieza aquí

| Documento | Qué responde |
|---|---|
| [`docs/README.md`](docs/README.md) | El mapa de la documentación: qué está vigente, qué es evidencia y qué fichero es la referencia de qué |
| [`AGENTS.md`](AGENTS.md) | Mapa del repositorio para agentes: superficies, comandos deterministas, puertas y minas |
| [`GLOSSARY.md`](GLOSSARY.md) | Vocabulario de dominio: pista vs. fuente vs. edición y los dos sentidos de «migración» |
| [`CONTRIBUTING.md`](CONTRIBUTING.md) | Comandos exactos de los checks, rutas que CI ignora y cómo mantener los docs al día |

### Especificaciones de producto

| Especificación | Qué cubre |
|---|---|
| [`docs/features/auth-flow.md`](docs/features/auth-flow.md) | Flujos OAuth, PKCE y scraping de sesión; reconciliación multi-cuenta |
| [`docs/features/authentication.md`](docs/features/authentication.md) | Sonda de diagnóstico solo-debug del login de Deezer (AUTH-WV-01) |
| [`docs/features/download-pipeline.md`](docs/features/download-pipeline.md) | Cola, orquestador y motores nativos de descarga por proveedor |
| [`docs/features/track-browser.md`](docs/features/track-browser.md) | Navegador virtualizado de pistas, composable de biblioteca y panel de detalle (ADR-0025) |
| [`docs/features/library-import.md`](docs/features/library-import.md) | Algoritmos de importación, deduplicación e identidad canónica |
| [`docs/features/track-identity-review.md`](docs/features/track-identity-review.md) | Cola humana de identidades ambiguas, IPC y merge reversible |
| [`docs/features/metadata-enrichment.md`](docs/features/metadata-enrichment.md) | Enriquecimiento con MusicBrainz, Last.fm y AcoustID; worker de fondo |
| [`docs/features/lyrics.md`](docs/features/lyrics.md) | Fuentes de letras, selección, caché negativa, marcas de borrado y karaoke |
| [`docs/features/playlist-system.md`](docs/features/playlist-system.md) | Sync de playlists, posiciones canónicas, tombstones y pull |
| [`docs/features/settings-system.md`](docs/features/settings-system.md) | Ajustes jerárquicos, persistencia SQLite y reset |
| [`docs/features/backup.md`](docs/features/backup.md) | Manifest v2: export/import, secretos, reautenticación y seguridad de versión |
| [`docs/features/PLAYER_PHASE1_MPRIS.md`](docs/features/PLAYER_PHASE1_MPRIS.md) | Reproductor nativo, MediaSession y MPRIS; lo que no se ha verificado en escritorio real |

### Arquitectura y decisiones

| Documento | Qué responde |
|---|---|
| [`docs/adr/`](docs/adr/) | Los 26 ADR: identidad, alcance beta, ediciones, enrutado de descargas, contrato de sync, multi-cuenta, modelo de biblioteca y adaptadores nativos |
| [`docs/APP_FLOW.en.md`](docs/APP_FLOW.en.md) | Flujo de aplicación de extremo a extremo (**EN**) |
| [`docs/design-system.md`](docs/design-system.md) | Lenguaje visual, temas y reglas de componentes |
| [`docs/diagrams/`](docs/diagrams/) | Diagramas de arquitectura, descarga, cuidado de biblioteca y viaje de usuario (PNG + HTML interactivo) |
| [`crates/README.md`](crates/README.md) | Qué hace cada crate del workspace |

### Operación, triaje y trabajo actual

| Documento | Qué responde |
|---|---|
| [`docs/Deuda_Tecnica_y_UX.md`](docs/Deuda_Tecnica_y_UX.md) | Deuda técnica abierta y su prioridad |
| [`docs/COLA_FLUJO_DESCARGAS_PRE_BETA.md`](docs/COLA_FLUJO_DESCARGAS_PRE_BETA.md) | Cola del flujo de descargas antes de beta |
| [`docs/COLA_WEBKIT_COMPOSICION_ACELERADA.md`](docs/COLA_WEBKIT_COMPOSICION_ACELERADA.md) | Cola de composición acelerada con WebKitGTK |
| [`docs/PLAN_MEJORA_POST_BETA.md`](docs/PLAN_MEJORA_POST_BETA.md) | Plan de mejora post-beta |
| [`docs/PLAN_UNIFICACION_IMPORTACION.md`](docs/PLAN_UNIFICACION_IMPORTACION.md) | Plan de unificación de importación |
| [`docs/MATRIZ_PARIDAD_IMPORTACION.md`](docs/MATRIZ_PARIDAD_IMPORTACION.md) | Matriz viva de paridad de importación |
| [`docs/LYRICS_PROVIDER_MATRIX.md`](docs/LYRICS_PROVIDER_MATRIX.md) | La cascada de letras, auditada (**EN**) |
| [`docs/auditoria/matriz-ajustes.md`](docs/auditoria/matriz-ajustes.md) | Ledger vivo de ajustes, con evidencia y estado por fila |
| [`docs/agents/`](docs/agents/) | Issue tracker, etiquetas de triaje y reglas de documentación para agentes |

### Evidencia histórica

| Documento | Qué responde |
|---|---|
| [`docs/historico/`](docs/historico/) | Handoffs fechados, errores de pruebas, notas de rendimiento y release notes. Evidencia, **no** estado actual |
| [`docs/design-mockups/`](docs/design-mockups/) | Exploraciones visuales tempranas que informaron los temas actuales |
| [`docs/screenshots/`](docs/screenshots/) | Capturas de la aplicación usadas por el README |

### Web de producto y marca

La web de marketing vive en [`website/`](website/index.html). Es una página
estática con las mismas once paletas que la app: el selector de tema cambia el
estilo de la página, del logo y de las pantallas de la app dibujadas en ella,
que son HTML y no capturas. Cada sección es una escena a pantalla completa que
se queda fija mientras haces scroll y cambia de estado en cada paso, como el
logotipo Axis Pivot que alinea sus letras o una descarga que avanza por sus
fases. Con la reducción de movimiento activada, las secciones muestran su
estado final en una página normal.

Todos los logos, isotipos, logotipos y fuentes de marca viven en
[`brand/`](brand/README.es.md), con SVG que siguen los tokens del tema, copias
con color fijo, exportaciones PNG y una guía de cada archivo. El workflow
`pages` publica la web, la carpeta de marca y los diagramas en GitHub Pages.


## Contribuir

Las contribuciones son bienvenidas: bugs, mejoras de UI, nuevos proveedores
de letras o metadatos, más servicios, documentación. Haz fork, crea una rama
enfocada y abre un PR contra `main` — la rama de integración sobre la que
corre CI y de la que salen las releases.
[`CONTRIBUTING.md`](CONTRIBUTING.md) tiene los comandos exactos de los checks,
las rutas que CI ignora y cómo mantener los docs al día con el código.

¿Encontraste un bug? [Abre un issue](https://github.com/MadManJohnSmith/Syncify/issues)
con tu SO/versión, pasos para reproducir y logs relevantes — nunca
credenciales ni tokens personales.

## Licencia

Este repositorio no concede actualmente una licencia de uso, copia,
modificación o redistribución. Todos los derechos están reservados por sus
titulares. Antes de cualquier distribución pública se definirá y versionará
una licencia explícita.

---

<div align="center">

<sub>Sincroniza · Descarga · Organiza — <a href="README.md">English version</a></sub>

</div>
