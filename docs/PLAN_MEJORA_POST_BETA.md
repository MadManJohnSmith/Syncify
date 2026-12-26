# Plan de mejora post-beta — registro de funcionalidades diferidas

**Estado:** lista de espera post-beta; ningún ítem se empieza antes de cerrar el beta.
**Última revisión:** 2026-11-16 (reconciliado contra el cierre de la serie SB de
ajustes/backup y los flujos de documentación cerrados).

**Propósito:** que ninguna funcionalidad estudiada y decidida como diferida se pierda.
La decisión de alcance vive en `docs/adr/0002-alcance-beta.md`; los ítems que esa
decisión excluye del beta están enumerados, con evidencia, en este fichero.

**Cómo se usa este fichero.** Es una lista de espera, no una cola de trabajo: **ninguno
de estos ítems se empieza mientras el beta no esté cerrado** (ver `adr/0002-alcance-beta.md`
§4 para la condición exacta). Cuando el beta se cierre, este fichero se consume por
prioridad, no por orden de aparición.

**Estado de cada ítem:** `registrado` = anotado, sin tocar. Un ítem pasa a `en curso`
solo cuando alguien abre trabajo real sobre él. Desde la reconciliación de 2026-11-05
añaden tres estados: `cubierto` (un flujo cerrado lo tiene en spec/tickets), `parcial`
(una parte está cubierta y otra queda en espera) y `en espera` (sin ningún trabajo
relacionado).

**Nota sobre las evidencias:** todas las citas de código se verificaron el 2026-10-12
contra el árbol de trabajo, y se re-verificaron el 2026-10-25: los ítems marcados
`registrado` siguen sin implementar. Un ítem con evidencia "no usado" significa que el código o
los datos existen pero nadie los consume —esos son los más baratos de todo el fichero,
y están marcados con `◆`.

**Nota sobre los IDs:** los `C-01…C-06` y `D-01/D-02` de este fichero son **su propio
espacio de nombres** y no coinciden con los `C-xx` cerrados ni los `D-xx` abiertos de
`docs/Deuda_Tecnica_y_UX.md`. Cita siempre el fichero junto al ID.

---

## Reconciliación (2026-11-05)

Cruce de este registro contra los nueve flujos de documentación cerrados (sync #64,
cuentas #83, biblioteca #96, descargas #111, reproductor #130, playlists #152,
migración #164, letras #176, ajustes/backup #195):

- **A-01** cuarentena → #72 (T08); complementan #77 y spec #64.
- **A-02** huella de playlist → spec #64 y adaptadores #66–#68.
- **A-03** `incremental_sync` → retirado por decisión de spec #64; la retirada efectiva la ejecutó #197 (SB02, 2026-11-12).
- **A-04** parcial: el manual está cubierto (#114, #122, #148); falta el disparador automático.
- **A-05** en espera (sin watcher ni feed de lanzamientos).
- **A-06** parcial: el insumo está en #161 (PL08); faltan disparador y `is_owned`.
- **A-07** parcial: búsqueda de catálogo #141–#146 y favoritos #147; falta el feed de novedades.
- **A-08** parcial: capacidades tipadas #66–#68 y perfiles #69; falta la declaración en UI.
- **B-01** → #135 (P04). **B-02** → #133 (P02) + verificación real #149 (P18). **B-03** → #138 (P07). **B-04** → #147 (P16). **B-05** → #141–#146 (P10–P15; S194 revocado en spec #130). **B-06** → #136–#140 (P05–P09) y #138.
- **C-01** parcial: subsumida por la búsqueda de catálogo; el atajo por ítem no tiene ticket. **C-02** parcial: resolver por evidencia #116 (D04); la cascada ISRC explícita no tiene ticket. **C-03** parcial: Deezer #123 (D11, fuera del plan desde el 2026-12-24, ver la enmienda de ADR-0009), SoundCloud #124 (D12), Amazon parcial #125/#126; JioSaavn, YouTube Music y Apple Music Audio sin nada. **C-04** en espera. **C-05** en espera y **C-06** descartada por Alan el 2026-12-26 (sus ajustes muertos quedan ocultos por #197).
- **D-01** y **D-02** en espera.
- **E-01** parcial: GUI/audio/MPRIS #149 (P18), descargas reales #127 (D15), letras #178/#194; falta reducir la lista del README como tarea única. **E-02** en espera.

**Espera post-beta real:** A-05, C-04, C-05, D-01, D-02, E-02, más los residuales
parciales (disparadores A-04/A-06, feed A-07, declaración UI A-08, atajo C-01, cascada
C-02, C-03 para JioSaavn/YouTube Music/Apple Music Audio).

## Reconciliación (2026-11-16)

Cierre del flujo AJUSTES/BACKUP (#195): la serie SB está completa y fusionada en
`dev` — SB00 #196 (PR #287: defaults únicos en `settings_defaults.rs` y reset
completo único en backend), SB02 #197 (PR #281: huérfanos ocultos e interruptor
`incremental_sync` retirado), SB01 #199 (PR #288: cada dato en una sola
superficie), SB03 #198 (PR #289: flags de escritura, reimportado, apariciones y
Last.fm cableados; paridad de fábrica con la migración 0105), SB04 #200 (PR
#292: manifest v2 de export con ajustes y cuentas sin secretos), SB05 #201 (PR
#297: import con reautenticación por cuenta, fallo seguro ante versiones
futuras y tratamiento del artista centinela). Cierre documental: #202.

- **A-03** sigue `cubierto`: la retirada efectiva (#197) y la paridad del
  comportamiento ya constan arriba; nada nuevo.
- **A-04** sigue `parcial`: el ajuste sigue retirado de la superficie (fila
  SB02-R2 de la matriz); el disparador sigue siendo la pieza que falta.
- **B-03** sigue `cubierto` por el flujo del reproductor (P07): los ajustes
  `replay_gain_mode` y `target_loudness_lufs` quedaron **visibles** por
  decisión del ADR-0019 (decisión 2) — son del reproductor, no huérfanos del
  flujo de ajustes.
- **C-05** y **C-06** siguen `en espera`: sus ajustes siguen ocultos con fila de
  reapertura en `docs/auditoria/matriz-ajustes.md` (SB02-H8 y SB02-H2/H3);
  ocultar no cierra la feature, la reapertura sigue siendo post-beta.
- **E-01** sigue `parcial` y avanza: la re-verificación de endpoints de letras
  de las 12 fuentes se ejecutó y quedó registrada (LY00 #178, cerrado por PR
  #290 el 2026-11-15, evidencia fechada en `docs/LYRICS_PROVIDER_MATRIX.md`
  §4); además los cuatro documentos de `docs/features/` que conservaban
  narrativa sin re-derivar se re-derivaron contra el árbol (PR #291, D-04).
  Falta: reducir la lista del README como tarea única (LY16 #194, abierto) y
  lo ya anotado (GUI/audio/MPRIS #149, descargas reales #127).

**Espera post-beta real tras este cierre:** sin cambios respecto a la
reconciliación de 2026-11-05 — A-05, C-04, C-05, C-06, D-01, D-02, E-02 y los
residuales parciales ya listados.

---

## Grupo A — Sincronización continua y biblioteca espejo

_A-01 · `cubierto` · **Motor de delta real (borrados y pertenencia).** La
sincronización hoy es unidireccional de acumulación: cada brazo recorre los endpoints
del proveedor y hace upsert, pero **ninguna línea borra una fila local porque el
proveedor ya no la devuelve**. No hay tumbas, ni cursor, ni tabla de snapshot. Evidencia:
las únicas sentencias `DELETE FROM` del repo son borrados locales iniciados por el
usuario (`src/commands/playlists.rs:117`, `:128`, `:164`, `:213`, `:349`) y drops de
migración. Consecuencias concretas: una canción que se quita de favoritos en el proveedor
sigue marcada como favorita para siempre; un track que sale de una playlist remota se
queda en `playlist_tracks`. **Diseño obligatorio:** no borrar nunca una fila de catálogo
(dispara `ON DELETE CASCADE` y podría llevarse por delante audio ya descargado). El
patrón es diff de pertenencia → tabla de "ya no está en el proveedor" → sugerencia en la
UI, es decir cuarentena, no borrado.

_A-02 · `cubierto` · **`snapshot_id` en huella de contenido.** La columna existe desde
`src-tauri/migrations/0048_playlist_sync.sql:11` y **nunca se escribe ni se lee** en
ningún sitio del árbol. El plan es escribir un hash ordenado de los IDs de track del
proveedor: si la huella no cambió, saltar la expansión track a track entera. Hoy cada
sincronización re-enriquece todos los tracks de todas las playlists aunque no haya
cambiado nada. Es el ítem con mejor relación coste/beneficio de todo este fichero: cambio
de schema cero, y reduce trabajo en vez de añadirlo. `◆`_

_A-03 · `cubierto` · **`incremental_sync` — interruptor muerto.** El ajuste se
persiste, se expone en la UI de ajustes y se pasa al motor de importación
(`src-tauri/src/settings.rs:249-269`, `commands/types.rs:499`, `models.rs:54`)… y
**ningún código lo lee para decidir qué sincronizar**. La sincronización siempre es un
recorrido completo. Es un no-op de punta a punta: o se implementa (encima de A-02), o se
retira el ajuste para que deje de mentir en la UI. `◆`_

_A-04 · `parcial` · **`auto_download_favorites` — el motor sin disparador.** El
ajuste se retiró de la superficie en #197 (SB02, 2026-11-12): ni onboarding ni UI
exponen ya la KV, que queda huérfana sin lectores hasta que el disparador exista.
El motor de encolado de favoritos con guardrails sigue en el backend; lo que no
existe es el disparador. Encadenamiento recomendado: primero modo
propuesta/notificación, después auto-encolado opt-in; al conectarlo, re-exponer el
ajuste (fila SB02-R2 de la matriz). `◆`_

_A-05 · `en espera` · **Auto-descarga por artista seguido.** No hay watcher de
nuevos lanzamientos. La condición natural es: sigue a X → sale álbum → se encola la
descarga o se notifica. Depende de A-04 (mismo motor de disparo) y de A-01 (para saber
qué artistas se siguen de verdad, no solo los guardados en la app).

Afinado con Alan el 2026-12-25 (llamada; dijo que es «un muy buen inicio»). Cómo se
haría: revisar la discografía de los artistas seguidos y compararla con lo que ya se
conoce; la calidad sale de Ajustes; todo apagado al inicio, con opción por artista; aviso
cuando baje algo; el motor de ediciones evita duplicar un sencillo que luego sale en un
álbum (se junta). Alan pidió elegir **el nivel** (tipos de lanzamiento: solo álbumes,
álbumes y EPs, o todo, con sencillos y colaboraciones) y **la frecuencia** (diaria,
semanal o manual), las dos ajustables por artista. Solo plan: no se construye ni se abre
issue hasta que Alan termine de afinar el plan.

_A-06 · `parcial` · **Auto-descarga por cambios en playlist.** Al igual que A-05 pero
por playlist: seguidas, automáticas, o de terceros que cambian solas. Nota de diseño:
hoy las playlists propias y las seguidas **son indistinguibles**; `owner_id` se guarda
pero nunca se compara con la identidad de la cuenta. La derivación ya es posible
(`is_owned = owner_id == external_user_id`), solo falta el campo calculado.

Afinado con Alan el 2026-12-25 (llamada). Se activa por playlist, propia o de alguien más,
cada una con su frecuencia, y lo nuevo se baja solo. Si quitan una canción de la playlist,
sale del .m3u8 pero el archivo no se borra del disco. Alan agregó poder activarlo para
**todas las playlists a la vez**, con un solo interruptor y pudiendo excluir alguna, y que
antes de prenderlo muestre cuánto va a pesar. Si las playlists nuevas entran solas lo
**elige el usuario**. Solo plan: no se construye ni se abre issue todavía.

_A-07 · `parcial` · **Avisos de novedades / pantalla de descubrimiento.** No existe
ninguna pantalla de "explorar" ni avisos de lanzamientos. Como referencia de formato (no
de producto): SpotiFLAC resuelve esto con un feed de lanzamientos semanales
(`lib/providers/weekly_releases_provider.dart`) más pantalla de artistas favoritos
(`lib/screens/favorite_artists_screen.dart`), ambos con pull-to-refresh manual.

Afinado con Alan el 2026-12-25 (llamada; dijo que sí a la pantalla de novedades y
«Adelante» a sumar lo siguiente). Pantalla con lo que va saliendo de sus artistas:
- Lista por fecha, lo más nuevo arriba, con escuchar, agregar y descargar desde ahí.
- Un relanzamiento o una deluxe no sale como algo nuevo: el motor de ediciones lo pega al
  álbum que ya tiene, como «nueva edición».
- Filtros por tipo (álbum, EP, sencillo), igual que los niveles por artista de A-05.
- Marcar lo ya visto y lo ya descargado, para no revisar lo mismo dos veces.
- Sección de próximos lanzamientos: lo ya anunciado, con su fecha.
- Recopilaciones, en vivo y remixes apagados por defecto.
- Lo que no esté en sus servicios o en su región sale atenuado, con el servicio donde sí está.
- Contador pequeño en el menú con lo nuevo sin ver.
Por verificar antes de diseñar: si algún servicio o MusicBrainz expone de verdad fechas de
lanzamientos anunciados y disponibilidad entre servicios y regiones. Solo plan.

_A-09 · `idea` · **Reproductor sobre el catálogo completo y playlists semanales.** Visión
que Alan describió en llamada el 2026-12-25 (anotada por el asistente de voz, no es cita
textual): un reproductor sobre todo el catálogo, no solo lo importado, que combine lo
mejor de cada servicio, con auto-descarga (A-04 a A-06) y playlists semanales
personalizadas al estilo «For You». Alan eligió el 2026-12-26 tres playlists semanales:
novedades de los artistas que sigue, una mezcla diaria y favoritas olvidadas (dependen del
historial de B-07). Sin diseño todavía; solo plan, sin issue.

_A-08 · `parcial` · **Registro de capacidades por proveedor.** El botón "Sincronizar"
miente en los proveedores que no permiten escritura o carecen del concepto: Qobuz y
Deezer no permiten escribir favoritos; SoundCloud solo like/unlike; Apple Music no tiene
concepto de favoritos (la biblioteca *es* el favorito, documentado en
`src-tauri/src/services/apple_music.rs:1127`); Deezer no expone historial de escucha
(`src-tauri/src/service.rs:6892`). Hay que declarar capacidad por proveedor para que la
UI deje de prometer lo imposible. Ninguna API permite simetría completa, en ningún
proveedor: esto es límite del ecosistema, no deuda nuestra.

### Dejar una cuenta en ceros (idea del 2026-12-25, después de la beta)

Alan, en llamada: «Quiero poder dejar en ceros una cuenta. Por ejemplo, si tiene una
cuenta de Spotify, de Qobuz, bueno, de cualquier servicio que soportemos. Que pueda
eliminar toda su biblioteca, todos sus artistas, todas sus canciones favoritas, todos los
álbumes, todas las playlists, para dejarlo totalmente vacío, como si fuera una cuenta
nueva.» Lo puso después de cerrar la beta. Solo registrado; no se construye todavía.

Propuestas abiertas, no aceptadas aún: respaldo automático antes, para poder restaurar;
confirmación fuerte (escribir el nombre de la cuenta); declarar por servicio qué se puede
borrar, porque no todos lo permiten (en Spotify una playlist ajena solo se deja de seguir).
Es la acción más peligrosa de la app: borra en el servicio, no solo en Syncify.

---

## Grupo B — Reproductor para ser app principal

_B-01 · `cubierto` · **Atajos de teclado de reproducción.** El composable existe
(`ui/src/composables/useKeyboardShortcuts.ts`) pero **no contiene ni un binding de
reproducción**: ni play/pausa, ni siguiente, ni anterior, ni volumen. Es P0 de este
grupo y cuesta muy poco. `◆` (el andamio ya está; solo hay que colgar los handlers)._

_B-02 · `cubierto` · **Verificar MPRIS en sesión gráfica real.** La integración existe
en código pero **nunca se ha comprobado en una sesión gráfica real con D-Bus**
(`docs/README.md:16` lo declara explícitamente sin verificar). Sin esa verificación, las
teclas multimedia del sistema probablemente no lleguen fuera de la ventana en primer
plano. Un usuario no puede dejar la app abierta todo el día si no responde a las teclas
del teclado. Es P0 junto a B-01 por ser verificable en una sesión, no por ser código. `◆`_

_B-03 · `cubierto` · **ReplayGain aplicado en reproducción.** Se calcula ReplayGain
2.0 / EBU R128 completo y **se escribe en los tags**
(`src-tauri/src/download/audio_inspector.rs:10-23`, `:465-488`)… y **nadie lo lee al
reproducir**: cero coincidencias de `replaygain` en `commands/playback.rs` ni en
`usePlayer.ts`. Para una herramienta de audio Hi-Res es una lástima. Ruta barata:
Web Audio GainNode alrededor del `<audio>` que ya existe, usando el valor del tag. `◆`_

_B-04 · `cubierto` · **Las dos rejillas de favoritos que existen pero no se ven.** El
backend está completo y funcional —`get_favorites_albums`
(`src-tauri/src/commands/favorites.rs:346`) y `get_favorites_artists`
(`favorites.rs:503`)— y las envolturas de API existen (`ui/src/api/library.ts:420`,
`:428`, exportadas en `:1362-1363`), pero **no hay un solo sitio de llamada en ninguna
vista ni componente**. Los datos existen, no se muestran. Coste muy bajo, y de paso
alimenta A-05 y A-07. `◆`_

_B-05 · `cubierto` · **Búsqueda en proveedores (descubrimiento).** La búsqueda actual
es **solo local**: todo el filtrado es SQL con `LIKE` sobre SQLite
(`src-tauri/src/commands/search.rs:117-129`, `:180`, `:251`); no hay ninguna consulta a
API de proveedores. No se puede descubrir música que no se posee ya. Depende de decidir
primero si el descubrimiento entra en el reproductor (es decir, si se revoca el veredicto
S194) o se resuelve con el sheet de "buscar en otro servicio" (ver C-01).

_B-06 · `cubierto` · **Características de motor de reproducción:** gapless, crossfade,
ecualizador y normalización en reproducción. Ninguno existe. B-03 es el prerrequisito
natural de la normalización.

_B-07 · `idea` · **Historial de escucha como base de mixes, favoritas olvidadas, radar y
estadísticas.** Alan dijo que sí en llamada el 2026-12-25 a guardar su historial en local y,
de forma opcional, mandarlo a ListenBrainz o Last.fm, con estadísticas como un resumen del
año; pidió mejorarlo. Hoy ya existe una parte: `tracks.play_count`, `tracks.last_played` y
`playback_listens` (migración 0091) cuentan una escucha por sesión a partir de 30 s, solo
de pistas locales. Last.fm solo se usa para etiquetas; no hay envío de escuchas ni
ListenBrainz. Mejoras que Alan escuchó y a las que respondió «Sigue mejorándolo» (rumbo
aceptado, sin cerrar): distinguir escuchas completas de saltos; contar juntas las ediciones de una misma canción; importar el historial pasado
(por verificar qué permiten Spotify, Last.fm y ListenBrainz; la API de Spotify puede dar
solo lo muy reciente y hacer falta su archivo de exportación); el historial se queda en
local, con modo privado y opción de borrarlo. Aceptado por Alan («Adelante», 2026-12-25):
traer lo que se escucha en Symfonium a través de ListenBrainz o Last.fm (por verificar si
Symfonium lo admite); excluir canciones o sesiones enteras de los mixes; exportar el
historial. Solo plan, sin issue.

---

## Grupo C — Más fuentes y ecosistema de plugins

_C-01 · `parcial` · **Sheet de "buscar este mismo ítem en otro servicio".** De
SpotiFLAC (`lib/services/cross_extension_share_service.dart`): en cualquier ítem, un
atajo para buscarlo en los demás proveedores. Es la pieza de descubrimiento más barata
del catálogo y conecta directamente con el fallback por ISRC de C-02. Además es
compatible con el veredicto S194: no abre el catálogo completo, solo resuelve el ítem
que ya tienes.

_C-02 · `parcial` · **Cascada de fallback por ISRC multi-fuente.** SpotiFLAC resuelve
un track por ISRC en Deezer cuando la fuente original falla. Syncify ya busca por ISRC
(`src-tauri/src/services/deezer.rs:975`) pero solo la usa como metadata, y su fallback
actual es una única dependencia externa Python (`src-tauri/src/download/amazon.rs:226`).
Esto multiplica el valor de cada descargador nuevo: cada fuente sumada se convierte en
respaldo de todas las demás.

Orden decidido con Alan el 2026-12-25 (llamada, «Sí»): en este grupo va primero C-01 junto
con C-02, es decir, si una descarga falla, buscar la misma canción en otro servicio y
usarlo de respaldo, **sin cambiar nunca la explícita por la limpia**. Los plugins (C-04) y
los descargadores nuevos (C-03) quedan para después. Solo plan, sin issue.

_C-03 · `parcial` · **Seis descargadores nuevos** (en orden de valor estudiado;
**la descarga de Deezer salió del plan el 2026-12-24**, ver la enmienda de
ADR-0009: aporta unas 83 pistas exclusivas en la biblioteca del dueño):
Deezer (el más barato de todos: el cliente ARL completo ya existe,
`src-tauri/src/services/deezer.rs:167`; solo falta la resolución del stream), SoundCloud
(OAuth token, likes y playlists ya resueltos, `services/soundcloud.rs:312-370`; solo
falta el endpoint de stream), JioSaavn (API pública, sin auth, AAC), YouTube Music
(pool más grande para librerías incompletas, pero el más frágil por InnerTube), Amazon
(nativo, sustituyendo el relay Python actual; es el que más deuda técnica arrastra), y
Apple Music Audio (Widevine/ALAC sobre m3u8; requiere descifrado serio). **Nota de
contexto que evita redescubrirlo:** SpotiFLAC anuncia 12 fuentes pero **solo 7
descargan audio** —Spotify Web, Apple Music, Bugs, Melon y Genie son solo metadata y
búsqueda— y de esos 7, tres pasan por relés de terceros (Deezer y Qobuz por proxy;
Amazon por `zarz.moe`). El gap real es 3 descargadores frente a 7, no frente a 12.

_C-04 · `en espera` · **Sistema de extensiones/plugins estilo SpotiFLAC.** Runtime JS,
contenedor `.sflx`, tienda con verificación SHA-256. **Es arquitectura nueva, no un
hueco que rellenar**: es construir una plataforma. Registrado con sus tres piezas
reutilizables por si algún día se hace —el contenedor ZIP endurecido
(módulo externo de SpotiFLAC rust_backend/crates/extensions/src/package.rs, parseo del directorio central con
ZIP64, límite de 2048 entradas y rechazo de symlinks), el flujo de registro con SHA-256
verificado, y el modelo de capacidades por host en lugar de APIs globales— más la
advertencia de que **el SHA-256 protege integridad pero no intención**: un registro
malicioso puede servir un plugin válidamente firmado que robe tokens de usuario.

_C-05 · `en espera` · **Proxy de red.** El ajuste `use_proxy`/`proxy_url` existe en la
configuración pero **ningún código lo consume**: no está implementado, a diferencia del
proxy real que SpotiFLAC aplica en su política de red
(módulo externo de SpotiFLAC rust_backend/crates/network/src/policy.rs). Pendiente de decidir si es deuda que se
paga en beta (es ajuste visible que no hace nada) o va a este grupo.

_C-06 · `descartado` · **Transcodificación de formato de salida.** Descartada por Alan el
2026-12-26 (llamada: «no quiero conversión, quítala»). No se construye. Contexto que se
tenía: no existía ruta que convirtiera el formato descargado.

---

## Grupo D — Versión Android

_D-01 · `en espera` · **Port a Android.** Hito propio, posterior al beta, posterior
también a estabilizar el alcance de escritorio. Nota de contexto: la app ya fue
construida para Android desde el inicio en algunos aspectos —los tests de paridad de
tags con Symfonium (`tests/symfonium_tag_parity_test.rs`,
`tests/symfonium_visibility_contract_test.rs`) y el doble etiquetado BPM/TEMPO y
LABEL/RECORDLABEL "para compatibilidad total con reproductores Android"
(`docs/auditoria/procesos-y-carpetas-bitacora.md:118`) existen precisamente por esto.
Lo que no existe es ningún plan, ni checkout, ni configuración de build móvil.

Afinado con Alan el 2026-12-25 (llamada): quiere **los dos modos**, que funcione
independiente o como compañero de su computadora. Aceptado («De acuerdo, continúa
mejorando el plan»): empezar por el modo compañero y después el independiente. En modo compañero el teléfono navega la
biblioteca de la computadora, controla la reproducción, manda descargas a la computadora
y guarda sin conexión las playlists que se elijan. Para el independiente, pasar a Rust poco
a poco solo lo que necesitan las descargas. Por verificar: las descargas dependen de
puentes en Python que no corren tal cual en Android (conteo rápido: unas 3,200 líneas en
los puentes y unas 7,000 en `scripts/services`; los requisitos incluyen playwright y
librosa, que en Android necesitan otra solución). Aceptado también («Sí, está bien»):
emparejar teléfono y computadora con un código QR y aceptar solo equipos
emparejados; elegir la calidad de lo que se copia al teléfono; como Alan ya reproduce en
Symfonium, centrar el compañero en descargas, catálogo y Reviews más que en ser otro
reproductor. Propuestas sobre la conexión, aún no aceptadas: varias rutas (red local, VPN como
Tailscale) usando la más rápida; lista de equipos emparejados, con aprobación de los nuevos
y opción de revocar; varias computadoras, sin que una apagada bloquee la app. No se propone
un relé en la nube propio para Syncify. Alan dijo que sí y que lo quiere «casi más
completo»: se busca sincronización completa entre todos sus equipos.

**Una biblioteca repartida entre equipos** (Alan, 2026-12-25): si al descargar en una
computadora no hay espacio suficiente, que ofrezca pasarlo a otra computadora o al
teléfono, y que la música se vaya a donde se va a escuchar. Su ejemplo: una computadora
con 500 GB y 300 usables, una biblioteca de más de 700 GB, y otro equipo con 1 TB y 800
libres. Esto cambia la propuesta anterior de que una computadora sea la fuente que guarda
todo: puede que ningún equipo tenga la biblioteca entera.

Aceptado («sí», 2026-12-25): avisar del espacio antes de empezar; destino por playlist
o por artista; ver en qué equipo está cada pista; cola de espera cuando el equipo destino
está apagado. Alan agregó la opción de **mover todo a un solo equipo**, y pidió aprovechar
más opciones y funciones de ese estilo. Aceptado («Sí», 2026-12-25): aviso en el teléfono cuando una descarga termina, falla
o necesita una decisión en Reviews; buscar en todos los equipos a la vez; espacio libre de
cada equipo a la vista; trabajos programados que corren cuando vuelve un equipo apagado.
Aceptado («Adelante, continuemos», 2026-12-25): correr en segundo plano como servicio
(bandeja); datos en caché legibles sin conexión y marcados como no actuales; que una pista
falte en un equipo nunca prueba que se borró, así que nunca se borra en otro. Aún no
aceptadas: reconectar por la última ruta que funcionó y pasar a una mejor sin cortar; retomar la sync desde un cursor ligado
al id de la base de datos, para detectar una copia restaurada; nunca repetir acciones
solas al reconectar, que sean idempotentes; detectar equipos que suelen estar apagados y no esperarlos; avisar de disco
bajo; preferencia por equipo (preferido, normal, solo manual) para el destino de las
descargas. Por decidir: sin un servidor de avisos push en la nube, con conexión directa o
Tailscale los avisos en el teléfono bloqueado pueden llegar tarde (inferido).
Propuestas anteriores aún no aceptadas: cada equipo ve en vivo biblioteca, favoritos, playlists,
historial y cola de descargas; los cambios hechos sin conexión se aplican al reconectar
(hace falta una regla de conflictos); fuera de casa por una VPN como Tailscale, sin
servidor propio en la nube. Solo plan, sin issue.

_D-02 · `en espera` · **Almacenamiento y servicio en primer plano para móvil.** SAF /
scoped storage, notificación de descarga persistente, y comportamiento en segundo plano.
Es el trabajo real de D-01, no un extra: es lo que hace que un descargador funcione en
móvil.

---

## Grupo E — Verificación y deuda que condiciona todo lo anterior

_E-01 · `parcial` · **Verificación real que el README declara pendiente.** El README
excluye expresamente de su evidencia de release el login en vivo, el enriquecimiento, las
descargas, la resolución de letras y la comprobación real de GUI/audio/tray/MPRIS
(§"Verification and limitations" de `README.md`/`README.es.md`). Nada de lo anterior debe darse por bueno sin estalista
reducida. Avance 2026-11-15: la re-verificación de endpoints de letras (LY00 #178,
PR #290) se ejecutó y registró en `docs/LYRICS_PROVIDER_MATRIX.md`; la reducción de la
lista del README sigue abierta en LY16 (#194). Relacionado: el handoff advierte de no fiarse de los "verificado" de las
bitácoras de carril donde el carril no pudo ejecutar (`docs/historico/HANDOFF-2026-10-11.md:295-297`).

_E-02 · `registrado` · **Windows: target de compilación y D-Bus/MPRIS en máquina real.**
Hoy bloqueado en esta máquina (`docs/historico/HANDOFF-2026-10-11.md:6`). Es prerrequisito de B-02
y de cualquier promesa de release multiplataforma.

Estado al 2026-12-26: en main ya están el instalador de Windows
(`.github/workflows/build-windows.yml`), las pruebas de Rust y de la UI en `windows-latest`
(`ci.yml`) y el E2E con WebView2 (`e2e.yml`). Solo falta probarlo en una PC real con
Windows; Alan dijo que el instalador lo generará él después.

_E-03 · `resuelto` · **Commitear el árbol de trabajo.** 21 entradas sin commitear
(16 modificadas, 5 nuevas), incluyendo el importador de dumps de MusicBrainz
(`src-tauri/src/services/mb_dump_import.rs`, 374 líneas) que está registrado en
`services/mod.rs:21` pero sin flujo web/UI conectado. El handoff lo marcaba como el paso
más urgente por riesgo de pérdida el 2026-10-11 y sigue siéndolo el 2026-10-12. **Nota:
esto está en el beta, no aquí; aparece en este grupo solo para que no se pierda la
referencia.** *(Resuelto: el árbol se commiteó; el commit del handoff quedó registrado
en el cierre de 2026-10-11. La entrada sobrevive solo como referencia.)*

_E-04 · `parcialmente consumido` · **Vaciar la cola de triaje de pruebas manuales del 2026-10-11**
(`docs/historico/Errores-Pruebas-2026-10-11.md`). *(Actualizado 2026-10-25: Q-04/Q-06/Q-07/Q-09/Q-12/Q-15/Q-16 HECHO con pruebas, Q-02/Q-03 resueltos después; siguen abiertos Q-13, Q-14 y Q-17.)* El caso general de
overlays flotantes frente a la `.status-bar` no se ha comprobado visualmente. Al igual
que E-03, es alcance beta y se lista aquí únicamente como referencia viva.

---

## Grupo F — Capa de decisiones tipadas (ADR-0026)

Registrado el 2026-11-30. El diseño completo, con estado, preguntas, línea base y
criterio de adopción por familia, está en `docs/features/decisiones-tipadas.md`.
Las piezas deterministas `DT-A`…`DT-C` son alcance beta por la enmienda del
2026-11-30 de ADR-0002 y no aparecen aquí. `DT-D` y `DT-E` pasan a este grupo si
el cierre no va holgado.

_F-01 · `registrado` · **Fase 1 — puerto de decisiones y primeras familias.** `DT-P1`
(puerto, motor local, endpoint en la red del usuario, modo sombra) y las familias
`DT-00` (duplicados en zona gris), `DT-01` (ordenar colas de revisión) y `DT-02`
(artistas homónimos). Prerrequisito: las decisiones humanas conservadas por `DT-C`.
Aceptado por Alan el 2026-12-26 («Sí»): empezar en **modo sombra**. El modelo local sugiere
sin cambiar nada y se compara con lo que Alan decide, para duplicados, artistas que se
llaman igual y el orden de Reviews.

_F-02 · `registrado` · **Fase 2 — motor alojado y familias de catálogo.** `DT-P2`
(API key en keyring, consentimiento por familia, estimación y tope de coste,
caché) y las familias `DT-03` (variantes de versión), `DT-04` (impostores antes
de descargar) y `DT-06` (normalización de géneros).

_F-03 · `registrado` · **Fase 3 — calidad de biblioteca.** `DT-05` (letras basura),
`DT-07` (limpieza de etiquetas), `DT-08` (reordenar búsqueda), `DT-09` (lo que no
es música) y `DT-10` (explicit/clean sin marca del proveedor).

_F-04 · `registrado` · **Fase 4 — exploratorias.** `DT-11` (playlists en lenguaje
natural sobre las reglas v2 de ADR-0013), `DT-12` (radio local), `DT-13` (estado
de ánimo; depende de medidas de energía y BPM del motor de audio, ADR-0011) y
`DT-14` (asistente de reporte).

