# 14 · Full Screen Player — inventario

Fuente: `14-full-screen-player.html`. Código: `ui/src/components/player/FullscreenPlayer.vue`, `LyricsPane.vue`, `NowPlayingNavButton.vue`, `components/shell/SidebarPlayerDock.vue`, `composables/usePlayer.ts`, `composables/playerPlaybackStatus.ts`, `api/player.ts`.

## 1 Estructura
- Fondo inmersivo: portada difuminada a pantalla completa.
- Header (`min-h-14 bg-neutral/85 backdrop-blur-md border-b`): botón "Back to Library" (`keyboard_arrow_down`); selector de vista en píldora (`rounded-full p-1`, tabs `px-3 py-1 text-[11px]`, activa `bg-accent border-primary/50`): "Lyrics Stage" · "Track Metadata" · "Playback Queue (24)" · "Digital Booklet" (punto "Booklet available"); a la derecha modo de fondo "Animated" (`auto_awesome`) y `fullscreen` ("Window fullscreen").
- Escenario: en Lyrics Stage, héroe a la izquierda (portada, chip "Now Playing · Track 03", h1 título, "Kiasmos · Blurred EP · 2017", chips `graphic_eq` "FLAC 24-bit / 96kHz", "WASAPI Exclusive", "DR11 · -6.1 dB") y letra a la derecha. Metadata y Queue abren un panel lateral derecho sobre la letra; Booklet reemplaza el escenario.
- Pie: tarjeta de metadatos sin caja (en Metadata, Queue y Booklet) + dock flotante en píldora (`max-w-[780px] rounded-full bg-surface/85 backdrop-blur-xl border-white/10 shadow-2xl px-7 py-3`): izquierda tiempo 01:42 + shuffle + repeat; centro anterior (36px) / play (44px `bg-primary`, icono 24px) / siguiente + barra de posición `h-1`; derecha mute + volumen `w-20` + duración 02:56.

## 2 Estados (copy)
- Letra sincronizada: líneas pasadas atenuadas, línea activa 30–36px bold con palabras ya cantadas en `text-secondary` y pendientes `text-text-primary/45`, "Instrumental break", próximas.
- Queue vacía: "No upcoming tracks in the queue."
- Fila activa de cola: `equalizer` + "Playing".
- Repeat: "Repeat: All" (activo `bg-accent/40`, icono relleno).
- Estados de `states-modals` que aplican aquí: P.1 "Plain Text Fallback · No timestamps"; P.2 "No lyrics available for this track / No embedded or cached lyrics found in local tags or LRCLIB." + "Search for lyrics now"; P.3 "Buffering 24-bit / 96kHz FLAC stream... · Qobuz CDN · 14.2 MB/s"; P.4 "Playback queue is idle / Select a track or album to begin playback" + "Open Library"; P.6 "Varmints — Digital Booklet.pdf" + "Open"; 1.23 Booklet Fallback "The embedded viewer could not render this PDF. Open it with your system viewer." + "Open in system viewer"; 2.5 toast "AudioDeviceError: …" + "Copy" / "Details".

## 3 Paneles / modales
- **Track Metadata & Signal Path** (chip "Bit-Perfect", `close` "Close panel"): *Release & Credits* (Title, Artist, Album, Track / Disc "3 / 12 · Disc 1", Release Date, Label, Composers); *Identifiers & Audio* (ISRC, UPC / EAN, Bitrate / Rate, Bit Depth, Dynamic Range, BPM / Key, Output Device "RME ADI-2 DAC"); *Sources & Local File* (Qobuz/Tidal/Deezer con bits · kHz · "Score NN"; "Local File Location (64.2 MB · 18 tags)" + ruta).
- **Up Next in Queue (24)**: "Clear upcoming", `close`; filas nº · título · "artista · álbum" · duración · `close` "Remove from queue".
- **Digital Booklet**: barra (`picture_as_pdf`, "Kiasmos — Blurred EP (Digital Booklet).pdf", "6 Pages · 14.8 MB", página anterior/siguiente "1 / 6", `zoom_in` "100%", "Open Externally"); riel de miniaturas (01 Cover … 06 Mastering); páginas apiladas con scroll.

## 4 Iconos (21)
auto_awesome, chevron_left, chevron_right, close, equalizer, fullscreen, graphic_eq, info, keyboard_arrow_down, lyrics, menu_book, open_in_new, pause, picture_as_pdf, queue_music, repeat, shuffle, skip_next, skip_previous, volume_up, zoom_in.
Faltan en el diseño los de código: `album`, `push_pin` (versión fijada), `refresh` (recargar letra), `music_off`, `search`, `my_location` ("Back to current line"), `repeat_one`, `volume_off` / `volume_mute`, `play_arrow`, y del estado de reproducción `error`, `cloud_off`.

## 5 Datos vs código
### (a) Falta en el diseño
- Metadatos reales sin sitio (`FullscreenPlayer.vue:462-640`): Album Artist, Genre, Duration, Explicit, Added from, Downloaded from, Track/Album/Release MBID, File disambiguator, Format, Sample rate, File size, Downloaded at, Cover type; ruta con `select-all`.
- Panel de letra: etiqueta de calidad/tipo (`lyricsQualityLabel`), "Source: …", versión fijada (`push_pin`, "Pinned version: shown regardless of quality"), "Refresh lyrics", "Searching for lyrics...", palabra a palabra con clic para saltar (`LyricsPane.vue:56-63`), "Back to current line", velocidad de reproducción (`playbackRate`, `playerSetRate`).
- Estados del botón principal (`playerPlaybackStatus.ts:66-73`): Nothing playing, Loading…, Buffering… (spinner), Finished: play again, Playback error: detalle, Source unavailable (`cloud_off`). El dock del diseño solo tiene play/pause.
- Repeat de tres estados (No repeat / Repeat all / Repeat one) y Mute/Unmute.
- Cola virtualizada con contador "N pending" y filas sin metadatos "Track #id". (`usePlayer.moveEntry` existe para reordenar, pero el panel aún no lo usa; el diseño tampoco lo muestra.)
- Booklet ausente: "No Digital Booklet / This album has no downloaded digital booklet (booklet.pdf)."
- Cierre con Esc ("Close player (Esc)").
### (b) Sobra en el diseño
- "WASAPI Exclusive", "Bit-Perfect", Output Device, Dynamic Range "DR11": no hay datos ni comandos (sin dispositivo de salida ni análisis DR en `api/player.ts`).
- Composers: existe en Metadata/ajustes (`api/metadata.ts`), pero el reproductor no lo carga; habría que añadirlo al modelo del panel.
- Visor PDF propio (miniaturas, página X / Y, zoom): el código usa un `iframe` (`FullscreenPlayer.vue` ~l.679) con fallback; no hay número de páginas ni tamaño.
- "Clear upcoming": `usePlayer.clearQueue()` existe (`usePlayer.ts:1406`) pero vacía toda la cola; confirmar si debe conservar la pista actual.
- Número de pista "Now Playing · Track 03" y "Score" por fuente: Score sí existe (`qualityScore`); nº de pista sí (Track / Disc).
### (c) Nombres distintos
- Tabs: "Lyrics Stage / Track Metadata / Playback Queue (24) / Digital Booklet" vs código "Lyrics / Metadata / Queue (N) / Booklet".
- Header: "Back to Library" vs "Full Player · Syncify Hi-Fi Player" + `close` "Close player".
- Secciones: "Release & Credits / Identifiers & Audio / Sources & Local File" vs "Track Metadata / Identifiers and Audio / Sources and Quality / Local File".
- "Up Next in Queue (24)" vs "Playback Queue · N pending"; vacío "No upcoming tracks in the queue." vs "No more tracks in the queue".
- Fondo "Animated / Static HD": mismos nombres en código (bien).

## 6 Recomendación
1. Adoptar el layout (héroe + letra, panel lateral para Metadata/Queue, dock en píldora) en `FullscreenPlayer.vue`; usar los nombres del diseño para tabs y secciones (son más claros) y actualizar tests.
2. El dock debe pintar todos los estados de `describePlaybackStatus` (spinner, error con texto copiable, unavailable) y repeat de 3 estados.
3. Panel de metadatos: secciones del diseño con TODOS los campos reales; quitar chips WASAPI/Bit-Perfect/DR/Output Device salvo que se añada backend.
4. Mantener controles de letra reales (fuente, pin, refresh, velocidad, "Back to current line") dentro de Lyrics Stage; el diseño debe hacerles sitio.
5. Booklet: mantener iframe + fallback; el visor con miniaturas es una mejora aparte (requiere renderizar PDF, p. ej. pdf.js).
6. Errores de audio: toast persistente con "Copy" y "Details" (patrón 2.5 de `states-modals.md`).
