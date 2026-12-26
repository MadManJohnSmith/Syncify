# Decisiones tipadas: duplicados, colas de revisión y calidad de biblioteca

**Estado de revisión:** 2026-11-30 (actualizado 2026-12-25) — `DT-A`, `DT-B`
y `DT-C` implementados. Las rutas citadas se verificaron
contra `main` (`95818e9`). La decisión de arquitectura y alcance es ADR-0026, y
lo diferido está registrado en `docs/PLAN_MEJORA_POST_BETA.md`, grupo F.

La beta determinista está completa: `DT-B` añade «Not duplicates» con su
registro reversible (migración 0165) y `DT-C` la retención verificada y la
exportación de las decisiones humanas.

## La regla

**El modelo da la señal y el código decide.** Un *decision model* recibe un
estado ya estructurado y preguntas atómicas, y devuelve probabilidades. Nada de
lo que responde ejecuta una acción. Las fusiones, descargas, borrados y
confirmaciones de identidad siguen siendo de una regla determinista o de una
persona (ADR-0026, decisión 2).

## Corte de alcance

| Cuándo | Qué | IDs |
|---|---|---|
| Antes de cerrar la beta | Piezas deterministas, sin modelo | `DT-A`, `DT-B`, `DT-C` |
| Antes, solo con holgura | Deterministas, más grandes | `DT-D`, `DT-E` |
| En cualquier momento, fuera de la app | Banco de medición | `DT-M` |
| Post-beta, fase 1 | Infraestructura y primeras familias | `DT-P1`, `DT-00`, `DT-01`, `DT-02` |
| Post-beta, fase 2 | Motor alojado y familias de catálogo | `DT-P2`, `DT-03`, `DT-04`, `DT-06` |
| Post-beta, fase 3 | Calidad de biblioteca | `DT-05`, `DT-07`, `DT-08`, `DT-09`, `DT-10` |
| Post-beta, fase 4 | Exploratorias | `DT-11`, `DT-12`, `DT-13`, `DT-14` |

Una fase se cierra con su medición antes de empezar la siguiente.

---

## Estado: versión determinista (2026-12-25)

El dueño pidió construir #526–#529 y #532 sin esperar a las fases post-beta
(24 dic: «no, realizarlos»), con medios locales y gratuitos. Lo construido son
**reglas fijas, sin modelo**: son la línea base que un *decision model* tendría
que superar con el protocolo de abajo. No hay puerto de decisiones (`DT-P1`),
ni modo sombra, ni preguntas `noul`/`choice`.

| Familia | Qué hay | Qué falta |
|---|---|---|
| `DT-04` | Karaoke, tributo, acelerado/ralentizado y «clean» no pedidos no se fijan por búsqueda de texto (Qobuz y Tidal); con ISRC no cambia nada. La descarga falla en vez de ir a una cola de revisión propia. | La marca explícita del proveedor, y el modelo |
| `DT-05` | Relleno/anuncios, traducción declarada y `[ti:]` de otra canción, como señal en Reviews → Quality | «¿Es de esta canción?» sin etiqueta que lo diga |
| `DT-06` | `tracks.genre_family` (taxonomía fija, versión 1) junto a `genre`; `get_top_genres` agrupa por ella. Ninguna pantalla la muestra todavía. | Modelo para los géneros sin familia |
| `DT-07` | «feat.», calificadores neutros, mayúsculas, «Track 01» y «Unknown Artist» en Reviews → Quality; aceptar cambia el título del catálogo, no las etiquetas del fichero | Modelo |
| `DT-10` | Palabras fuertes (inglés y español) en la letra proponen marcar la pista como explícita | Otros idiomas; el modo familiar |

Las decisiones humanas quedan en `library_signal_decisions`. Las reglas viven en
`crates/syncify-core-domain/src/library_signals.rs`.

---

## Registro de decisiones (2026-12-25)

El dueño pidió los andamios para que un modelo futuro aprenda de las decisiones
manuales sin volver a pedirlas, sin avisos ni pasos extra, con una mención
mínima (una línea en Settings → Advanced, con «Delete») y todo en el equipo.

- **Formato:** tabla `decision_log` (0164): `family`, `subject_id`, `decision`,
  `shown` (JSON de lo que se veía), `rules_version`, `recorded_at`. No depende
  de ningún modelo: cambiar de modelo solo pide recalcular.
- **Qué entra:** señales de Reviews → Quality, identidades, contradicciones de
  metadatos, entregas dudosas, playlists duplicadas, fusiones de pistas (y
  deshacer) y correcciones a mano. Lo ya decidido se copió al migrar; de las
  señales antiguas solo quedaba la huella de lo mostrado.
- **Muestra sin marcar:** hasta 200 pistas sin señal (`unflagged`), sin
  etiqueta. No miden por sí solas lo que las reglas se saltan: alguien o algo
  tendrá que etiquetarlas.
- **Enchufe:** `DecisionModel` en `src-tauri/src/services/decision_log.rs`. Hoy
  solo cuenta: un tipo de señal descartado 9 de cada 10 veces (mínimo 10) va al
  final de la lista. Nunca oculta ni decide.
- **Borrar:** vacía `decision_log`; la biblioteca y las revisiones resueltas no
  cambian.
- **Falta:** idioma y escritura por ejemplo, la zona de duda de cada familia, y
  el modelo.

---

## Auditoría del plan de integración de un modelo (2026-12-25)

Revisión pedida por el dueño antes de integrar un *decision model*. Cuatro
bloqueos y sus cambios mínimos, aprobados por el dueño el 2026-12-25 y todavía
sin implementar. Cada punto dice si es un hecho (comprobado en `main`,
`d6a8091`) o una inferencia.

**Veredicto.** La arquitectura es buena (puerto con «ninguno» por defecto, la
señal no ejecuta nada, abstención sin sustituto, calibración por versión). El
plan todavía no sirve para lo que se quiere: un modelo que **complemente** a las
reglas en los casos dudosos y en cualquier idioma.

### Bloqueos antes de integrar

**Decisión del dueño (2026-12-25): aprobados los cuatro cambios mínimos.**

1. Zona de duda por familia y muestra aleatoria en sombra de casos «seguros».
2. Corpus pre-registrado de casos dudosos, sin tocar los pre-registros
   congelados.
3. Registro de los candidatos descartados en DT-04, etiquetado de una muestra de
   pistas sin señal y cierre de `DT-B` (#516) y `DT-C` (#517).
4. Escritura e idioma guardados con cada señal, umbral por grupo y abstención
   sin muestra suficiente.

Las piezas deterministas de la beta, `DT-B` («no es duplicado») y `DT-C`
(conservación verificada y exportación JSONL de solo lectura), quedan aprobadas
para implementarse antes de cerrar la beta. El puerto del modelo y el modo
sombra (`DT-P1` / Jev) siguen siendo post-beta.

1. **No existe el complemento.** *Hecho:* el protocolo de adopción compara el
   modelo contra la regla, caso por caso entero; ninguna familia define qué es
   un caso dudoso, cuándo se consulta al modelo ni qué pasa si discrepan.
   *Cambio mínimo:* por familia, escribir (a) la zona de duda de la regla
   (falta un dato, escritura no latina, calificador desconocido, duración en el
   límite), (b) que el modelo solo se consulta ahí y solo ordena o avisa, y (c)
   una muestra aleatoria de casos «seguros» en sombra, porque los errores en
   los que la regla está segura no llegarían nunca al modelo.
2. **El criterio de adopción mide lo que no toca.** *Hecho:* en DT-M la regla da
   AUC 0.972 en 34 pares de validación y el modelo 0.955; la diferencia pareada
   [−0.115, 0.064] no distingue. Para adoptar hay que superar 0.972 en el total.
   *Inferencia:* un complemento útil en pocos casos casi no puede demostrarlo
   así. *Cambio mínimo:* pre-registrar un corpus nuevo de **casos dudosos** y
   contar aciertos ganados y errores introducidos sobre la regla. Los
   pre-registros ya congelados no se tocan.
3. **No hay etiquetas para medirlo.** *Hecho:* `library_signal_decisions` solo
   guarda lo que la regla ya señaló (no se puede saber lo que se le escapa);
   un impostor descartado en DT-04 deja un aviso en el log y ninguna decisión;
   DT-06 no tiene revisión humana; `DT-B` (#516) y `DT-C` (#517) siguen
   abiertos. Borrar una pista borra sus decisiones en cascada (fusionarlas no:
   se mueven). *Cambio mínimo:* antes del puerto, registrar los candidatos
   descartados, etiquetar también una muestra de lo no señalado y cerrar `DT-C`.
4. **El idioma no está en el plan.** *Hecho:* ni el estado, ni el protocolo, ni
   los pre-registros separan por idioma o escritura. *Publicado, no medido
   aquí:* en [XDecideBench](https://arxiv.org/pdf/2611.01370) un umbral de
   riesgo del 5 % ajustado en inglés sube a 7.8–12.4 % en alemán y francés, y
   empeora en idiomas con poca presencia en la web. *Cambio mínimo:* guardar
   escritura e idioma con cada señal; umbral por grupo; sin muestra suficiente,
   el modelo se abstiene. Orientación: para afirmar «menos del 5 % de error»
   con 95 % de confianza hacen falta unas 60 decisiones sin un solo fallo, por
   grupo y familia. Los idiomas raros se quedarán en «sin señal».

### Fallos de las reglas actuales (línea base)

Comprobados ejecutando las funciones de
`crates/syncify-core-domain/src/library_signals.rs` con casos inventados. El
dueño pidió corregirlos el mismo día: las filas de la tabla quedan corregidas y
con pruebas, salvo la última (otros idiomas, «f**k» y «la verga del barco»).
La tabla describe cómo estaba antes. Importan también para el modelo: una línea base con fallos
evitables lo hace parecer mejor de lo que es.

| Caso | Qué pasaba |
|---|---|
| «Song (2019 Version)», «(Version)» | Propone quitarlo: puede borrar que es una regrabación, que el dueño quiere separada |
| «Song (Explicit)» | Propone quitarlo y no marca la pista como explícita: se pierde el dato |
| «ABBA MAMMA MIA», «AC DC LIVE», «DNA MIC DROP» | Propone «Abba», «Ac Dc», «Dna» |
| Disco original llamado «Tribute», descarga de Tidal sin ISRC | Se rechaza como tributo: Tidal compara sin saber el álbum pedido |
| «(Cover)», «(8-Bit Version)», «(Lullaby Rendition)», «(Pista Instrumental)», «Homenaje a…», «(カラオケ)», «(Spedup)» | No se detectan como impostores |
| Letra que repite un verso 8 veces o más y nada más | Señal de «relleno» |
| `[ti:]` romanizado o con apóstrofo tipográfico | Señal de «letra de otra canción» |
| «cabrón» con la tilde descompuesta (NFD) | No cuenta como explícita |
| «f**k», alemán, francés, portugués | No cuentan; «la verga del barco» sí |

Por lectura del código, sin ejecutar: aceptar un título limpio en Reviews cambia
`tracks.title`, pero el enriquecimiento de un sync posterior vuelve a escribir
el título del proveedor (`UPDATE_PISTA_SQL` en
`src-tauri/src/services/enrichment.rs`, solo quita el «feat.») y la decisión ya
guardada impide que la señal reaparezca. Corregido: el sync y el
enriquecimiento ya no pisan un título aceptado.

Límites que quedan de esa corrección: un verso repetido solo se perdona si es el
título exacto; no se comparan dos `[ti:]` de escrituras distintas, así que una
letra ajena en otra escritura no se señala; y al fusionar duplicados, un título
aceptado en la pista absorbida también congela el título de la que queda.

### Supuestos decisivos y mejoras opcionales

- **Motor local.** El plan lo da por hecho sin nombrar modelo. Hoy hay
  candidatos publicados (p. ej. `laya:multilingual` en
  [Ollaya](https://github.com/ollaya-dev/ollaya), 322M, CPU), sin probar aquí ni
  revisar su licencia. Elegirlo y medirlo es parte de `DT-P1`.
- **Motor alojado gratuito.** La
  [página de OpenCode Zen](https://opencode.ai/docs/en/zen) presenta
  `jev-1.13-free` como disponible por tiempo limitado y no describe qué hace con
  sus datos. No sirve de base para la app sin aclararlo. El alias puede cambiar
  de modelo detrás y la calibración por versión no lo vería.
- **Letras como estado** (DT-05, DT-10). Es texto de terceros: puede sesgar la
  respuesta y sale de la máquina con un motor alojado. Conviene enviar el
  mínimo y decirlo en el consentimiento.
- **Casos para el corpus de duda** (sin probar): mismo título y distinto
  artista, clásica (movimientos e intérpretes), popurrís y mezclas de DJ, pistas
  ocultas, mono/estéreo, ediciones regionales, instrumental sin decirlo en el
  título, biblioteca con varias escrituras para el mismo artista, títulos vacíos
  o basura.
- **Opcional:** usar el protocolo de audio de `DT-M` como segunda opinión donde
  el texto no alcanza (directo y estudio sin calificador).

### Orden sugerido

1. ~~Corregir los fallos de la tabla y la reversión del título.~~ Hecho.
2. `DT-C`, registro de descartes y muestra etiquetada por escritura.
3. Definir zonas de duda y pre-registrar.
4. Puerto, motor local y sombra (`DT-P1`).

---

## Ideas propuestas y triaje (2026-12-25)

El dueño pidió sumar estas quince ideas y triarlas. **Son ideas: nada se
construye con este apartado** y el reparto es una recomendación, no una
decisión. «Tipada» es un modelo de decisiones como los de este spec.

### Primero: útiles sin esperar al modelo

| # | Idea | Qué necesita | Cuidado |
|---|---|---|---|
| 3 | Limpiar metadatos (artista con «feat.» u otro idioma) | Reglas, ya en DT-07; otros idiomas, tipada | — |
| 4 | Aprender de lo que siempre se descarta en Reviews | Contar `library_signal_decisions`; sin modelo | Local |
| 6 | Elegir la mejor fuente por calidad real | Análisis espectral en Rust (`symphonia` ya se usa; `rustfft`) | Solo se mide el audio ya obtenido, no antes de descargar; másters antiguos pueden dar falsos positivos |
| 7 | Detectar descargas malas (cortada, silencio, otra canción) | Análisis de audio y reglas; hay base en el recorte de silencios | «Otra canción» pide huella acústica, que se consulta a un servicio externo |
| 13 | Proponer quitar lo que se salta a los diez segundos | Registrar saltos (hoy `playback_listens` solo guarda escuchas contadas) | El historial no sale del equipo |

### Después

| # | Idea | Qué necesita | Cuidado |
|---|---|---|---|
| 1 | Misma grabación entre servicios con nombres distintos | Tipada (DT-00); antes, los cuatro bloqueos de la auditoría | Con motor alojado salen títulos |
| 2 | Versiones sin etiquetar (directo, remaster, cover) | Tipada (DT-03) y, donde el texto no alcance, audio | Igual que la 1 |
| 5 | Playlists a partir de una frase | Tipada (DT-11) sobre géneros y décadas; «tranquilo» pide medir energía; frases libres, un modelo generativo | La frase sale si el motor es alojado |
| 8 | Alternativa más cercana al sincronizar playlists | La 1 resuelta, y siempre preguntar | Busca en servicios externos |
| 9 | Avisar de una edición mejor | Consultas al catálogo y reglas; sin modelo | Consultas a los servicios |
| 10 | Adivinar el ánimo y armar la cola | Energía y tempo del audio (DT-13) | El ánimo es un dato sensible: opcional y solo local |
| 11 | Marcar coro y versos, saltar al coro | Repeticiones en letra sincronizada; tipada o audio solo si no basta | Letra fuera del equipo si es alojado |
| 12 | Árbol de originales, covers, samples y remixes | Relaciones de MusicBrainz; no es un modelo. Cobertura incompleta | Consultas externas |
| 15 | Modo DJ: punto exacto de mezcla | Análisis de audio: hay crossfade y tempo, faltan los golpes | Local; opcional |

### Descartar (como función con modelo)

| # | Idea | Por qué |
|---|---|---|
| 14 | Reconstruir álbumes que nunca salieron | No hay respuesta correcta con la que medirlo y pediría un modelo generativo. Una playlist ordenada por fecha cubre parte sin modelo |

### Licencias del análisis de audio

Syncify es **GPL-3.0** (`LICENSE`). `aubio` es GPL-3.0, así que usarlo no obliga a
cambiar de licencia. [Essentia](https://essentia.upf.edu/licensing_information.html)
es AGPL-3.0, combinable con GPL-3.0, pero esa parte sigue bajo AGPL y sus
modelos preentrenados son CC BY-NC-SA (no comerciales). No es asesoría legal.
No se ha medido cuánto tarda analizar una pista.

---

## Antes de cerrar la beta (deterministas)

### DT-A — `title_matches` no confirma por subcadena

> **Estado (2026-12-08): implementado.** `title_matches`
> (`src-tauri/src/download/qobuz.rs`) ya exige límites de palabra; los tests de
> #515 cubren «Love»/«Lovely», «One»/«Someone», los remasters y el caso CJK.

**Problema.** `title_matches` en `src-tauri/src/download/qobuz.rs` acepta que un
título contenga al otro carácter a carácter. Así, «Love» casa con «Lovely» y
«One» con «Someone». Lo usan:

- la búsqueda por metadatos de Qobuz;
- `identity_conflicts` e `identity_score` en `src-tauri/src/download/identity.rs`;
- la verificación de la elección por duración en
  `src-tauri/src/services/streaming.rs`.

ADR-0003 ya advertía que sirve para descubrir, no para afirmar identidad.

**Cambio.** La contención solo cuenta en límites de palabra: lo que rodea al
fragmento no puede ser alfanumérico. Los calificadores que `clean_title` ya
quita (remaster, live, deluxe…) siguen casando como hoy.

**Aceptación:**
- Tests rojos primero: «Love»/«Lovely» y «One»/«Someone» no casan.
- Siguen en verde «Heroes»/«Heroes (2017 Remaster)» y los casos con `&`/`and`.
- Un caso CJK queda documentado en un test: un título de un carácter dentro
  de otro más largo no casa.
- La suite de descargas pasa sin tocar aserciones existentes.

### DT-B — «No es duplicado» en la vista de duplicados

**Problema.** `ui/src/views/LibraryDuplicatesView.vue` solo permite fusionar. Un
clúster que una persona ya juzgó como falso positivo (por ejemplo, la misma
huella para una pista y su versión instrumental mal etiquetada) vuelve a
aparecer siempre. Además, no queda registro negativo.

**Cambio.**
- Una migración nueva (nunca editar 0131) crea un registro de descartes por
  par de pistas y clave: `(track_id, linked_track_id, reason, key_value)`, con
  fecha.
- Las vistas de 0131 se recrean en esa migración para excluir los pares
  descartados.
- Un comando IPC con su wrapper en `ui/src/api/trackDuplicates.ts` y una acción
  en la vista.
- Deshacer el descarte devuelve el par.

**Aceptación:**
- Un test contra una BD migrada desde la versión anterior, no solo
  `:memory:`: un par descartado sale del clúster y del contador, y deshacer lo
  devuelve.
- Pasan la puerta de comandos muertos y la de simetría de eventos.

### DT-C — Las decisiones humanas resueltas se conservan

**Problema.** Las colas de la tabla de ADR-0026 ya guardan cada decisión, y son
las etiquetas que calibrarán las familias post-beta. Nada garantiza hoy que una
poda o una limpieza no las borre.

**Cambio.**
- Un inventario verificado de cada cola: qué estado es positivo, negativo o
  neutro.
- Tests que fijan que ninguna poda automática borra filas resueltas. Solo el
  reset explícito de la biblioteca puede hacerlo.
- Una herramienta local de exportación en solo lectura (bajo `tools/`) que
  escribe un JSONL de decisiones en el directorio de estado del usuario. No se
  versiona ni se comparte, igual que los logs de prueba manual.

**Aceptación:**
- El inventario queda en esta página.
- Los tests de retención están en verde.
- La exportación corre contra una BD desechable y no abre la BD en modo
  escritura.

#### Inventario (verificado 2026-12-25)

Positivo = la persona aceptó la propuesta o la coincidencia; negativo = la
rechazó; neutro = cerró sin juzgar o retiró su decisión. Lo pendiente no es
decisión y sí puede podarse. El reset explícito de la biblioteca vacía todos
salvo `migration_review_decisions`, que se conserva.

| Almacén (migración) | Positivo | Negativo | Neutro | Retención y avisos |
|---|---|---|---|---|
| `edition_item_tracks` (0097) | `verified` (aparición confirmada) | rechazarla borra el enlace: no queda fila | | `ON DELETE CASCADE` desde `tracks`. Las fusiones llevan `verified` al ganador |
| `track_identity_reviews` (0115) | `resolved_merged` | `resolved_separate` | `dismissed` | El refresco solo toca la fila `pending`. La fila no cae con la pista y las fusiones repuntan `resolved_track_id` |
| `track_identity_review_candidates` (0115) | la de su revisión | | | `ON DELETE CASCADE` desde `tracks`. La fusión automática de duplicados las pasa al ganador; un borrado explícito o una reparación las arrastra. La foto queda en `decision_log` |
| `metadata_reviews` (0126) | `resolved_provider` | `resolved_local` | `dismissed` (también las pendientes que una fusión cierra sola) | `ON DELETE CASCADE` desde `tracks`. Fusión de identidad y automática pasan las resueltas al ganador |
| `download_reviews` (0157) | `kept` | `rejected` | | Sin FK. `superseded` es del sistema y solo sale de `pending` |
| `playlist_duplicate_reviews` (0129) | `merged` | `dismissed` | | La poda solo borra `possible_duplicate`. Un par decidido que deja de cumplir se conserva, oculto y separado. `ON DELETE CASCADE` al borrar la playlist o su cuenta; queda en `decision_log` |
| `playlist_conflict_reviews` (0120) | `resolved_provider` | `resolved_local` | `dismissed` | Solo se refresca `needs_review`. `ON DELETE CASCADE` al borrar la playlist o su cuenta, **sin** copia en `decision_log` |
| `library_signal_decisions` (0158) | `accepted` | `dismissed` | | `ON DELETE CASCADE` desde `tracks`. La fusión automática las pasa al ganador y la de identidad se niega a borrar la pista que las tenga. Queda en `decision_log` |
| `track_merges` + `track_merge_items` (0131, 0148) | `applied` | `undone` | | Sin FK a `tracks`; nada las poda |
| `track_duplicate_dismissals` (0165) | | descarte vigente | deshecho (`undone_at`) | Sin FK; deshacer no borra la fila. La fusión automática y las propuestas no juntan un par vigente; al plegar una pista, su descarte pasa al ganador |
| `empty_upc_album_decisions` (0166) | `kept` / `dismissed` (ambas neutras) | | deshecha (`undone_at`) | Sin FK; vale para el álbum y el UPC que se vieron. Ninguna borra el álbum. Queda en `decision_log` |
| `migration_review_decisions` (0128) | `match` | `skip` | | Sin FK. Solo la persona la cambia o la quita |
| `favorite_local_overrides` (0163) | `is_favorite = 1` | `is_favorite = 0` | | Los triggers de 0163 la borran al borrarse la pista, el álbum o el artista, **también al fusionar**, sin copia en `decision_log`. La fusión de álbumes duplicados pasa antes la decisión al álbum que queda |
| `lyrics_deletion_marks` (0098) | | marca presente | | `ON DELETE CASCADE` desde `tracks`; las fusiones la copian. Guardar o importar letra la quita (acción explícita) |
| `lyrics_restored_formats` (0098) | formato restaurado | | | `ON DELETE CASCADE` desde `tracks`; las fusiones la copian |
| `decision_log` (0164) | según familia | según familia | `undone`, `corrected` | Sin FK. Solo «Delete» de Settings y el reset la vacían |

Riesgos que quedan: las cascadas marcadas arriba (quitarlas pide reconstruir
tablas) y la deduplicación de ISRC heredada del arranque (`apply_0064_effect`
en `src-tauri/src/db.rs`), que solo actúa en una BD anterior al índice único.

**Exportación:** `tools/export-decisions.sh [--db PATH] [--out-dir DIR | --out
FILE]` (`scripts/export_decisions.py`) lee la BD en `mode=ro` y escribe un
JSONL 0600 en `~/.local/state/syncify-decisions/`. `decision_log` repite como
foto decisiones de las colas: se filtra por `store`.

### DT-D — Aviso de artistas homónimos (con holgura)

**Problema.** La identidad de respaldo por nombre (ADR-0001) funde en una sola
fila a dos artistas distintos con el mismo nombre.

**Cambio.** Las señales deterministas se fijan en el triaje del ticket. Por
ejemplo:
- más de un identificador de artista de proveedor bajo la misma fila local;
- discografías sin solape de años ni de géneros.

El resultado es solo un aviso listable. Separar artistas queda fuera.

**Aceptación.** Un fixture con dos homónimos produce el aviso, y uno con un
solo artista no.

### DT-E — Candidatos a duplicado sin clave fuerte (con holgura)

**Problema.** Las pistas sin ISRC ni huella (ficheros locales, SoundCloud) no
entran nunca en un clúster.

**Cambio.**
- Una sección aparte de «posibles duplicados», separada de los clústeres por
  clave fuerte.
- Agrupa por artista y título normalizados con la tolerancia de duración del
  sync (±2 s).
- No fusiona nada por sí misma.
- Es la línea base que `DT-00` tendrá que batir.

**Aceptación.**
- Los fixtures de variantes (directo, remaster) no aparecen como candidatos.
- Los clústeres por clave fuerte no cambian.

### DT-M — Banco de medición fuera de la app

**Problema.** Las familias post-beta solo se adoptan con un backtest
(protocolo de abajo), y no hace falta esperar al puerto de `DT-P1` para
medirlas.

**Cambio.**
- Una herramienta de desarrollo bajo `tools/`. No es una función de la app ni
  toca su código.
- Lee la exportación de `DT-C`, construye los estados de `DT-00`, `DT-01` o
  `DT-02` con las mismas reglas de este spec y llama al endpoint System One de
  OpenCode con el modelo gratuito `jev-1.13-free`.
- Guarda las señales en local junto a la decisión humana y la línea base
  determinista.

**Reglas.**
- Es un servicio alojado: solo corre sobre la biblioteca de quien la ejecuta,
  con su clave y su consentimiento.
- La clave se lee de un fichero con permisos 600 o del entorno, y nunca se
  imprime.
- Los resultados no se versionan.
- Un fallo o una abstención cuentan como `needs_review`; no hay sustituto ni
  reintento con otro modelo.
- Cada fila guarda el modelo resuelto y el `question_hash`.
- Sus números no se publican como umbrales: el primer dato de referencia
  (34,5 % de acierto sobre residuo real en otro proyecto) indica que hay que
  calibrar por familia.

**Aceptación.**
- Un test contra un servidor falso en loopback.
- Una corrida real con `#[ignore]` o fuera de CI.
- Un informe por familia: acierto frente a la línea base en el punto
  pre-registrado.

---

## Piezas comunes post-beta

### DT-P1 — Puerto de decisiones, motor local y modo sombra

- Un puerto con los motores **ninguno**, **local** y **red del usuario**
  (ADR-0026, decisión 1).
- El local corre como puente Python bajo ADR-0021 o por HTTP a localhost.
- Ajuste en Settings: motor, estado de la descarga del modelo y versión
  resuelta.
- Registro en modo sombra por decisión, con:
  - familia, `question_hash`, motor y modelo resuelto;
  - la distribución completa de cada `choice`, y `p` y `confidence` por
    separado;
  - la decisión humana posterior, si la hay.
- Servidor falso en loopback para los tests. Las llamadas reales llevan
  `#[ignore]`.

### DT-P2 — Motor alojado con API key

- La clave en el keyring, redactada en logs.
- Consentimiento por familia, con un ejemplo real del estado que se envía.
- Estimación de coste antes de correr, tope mensual y caché por entrada,
  `question_hash` y modelo.
- Ninguna conmutación automática entre motores.

## Protocolo de adopción (toda familia)

1. **Pre-registro.** Antes de medir, el ticket fija la métrica, el punto de
   operación y la línea base determinista.
2. **Sombra.** La familia corre sin mostrar nada y acumula señales junto a
   las decisiones humanas de `DT-C`.
3. **Backtest.** Con datos que no se usaron para ajustar: la familia se hace
   visible solo si supera la línea base en el punto pre-registrado.
4. **Visible.** Se muestra como orden o sugerencia, nunca como acción. Cada
   aceptación o rechazo vuelve como etiqueta.
5. **Recalibración.** Cambiar el motor, el modelo o las preguntas vuelve al
   paso 2.

## Familias post-beta

Cada familia indica qué estado construye el código, qué preguntas hace y qué
hace el código con la respuesta.

### Fase 1

**DT-00 — Duplicados en zona gris.**
- *Estado:* dos pistas candidatas de `DT-E`, con título, artista, álbum y
  servicio, el delta de duración en categorías, los tokens de variante y la
  presencia o ausencia de ISRC y huella.
- *Preguntas:*
  - `choice` relación: misma grabación / misma canción, otra versión /
    otra canción / evidencia insuficiente;
  - `noul` «¿falta evidencia para comparar?».
- *Código:* solo «misma grabación» sin token de variante entra como «probable
  duplicado». «Otra versión» va a ediciones.
- *Línea base:* `DT-E`.

**DT-01 — Ordenar las colas de revisión.**
- *Colas:* identidad (0115), metadatos (0126), ediciones (ADR-0003) y la
  migración de colecciones (ADR-0015).
- *Estado:* el ítem y sus candidatos congelados.
- *Preguntas:* `choice` del candidato correcto, con «ninguno» como opción, y
  `noul` del caso nulo.
- *Código:* reordena la cola y marca «casi seguro» o «ninguno sirve». Nunca
  resuelve.
- *Línea base:* orden actual de llegada y orden por delta de duración.

**DT-02 — Artistas homónimos.**
- *Estado:* la discografía resumida por grupos (años, géneros, servicios,
  sellos).
- *Preguntas:* `noul` «¿parecen dos artistas distintos?».
- *Código:* lista de candidatos a separar.
- *Línea base:* `DT-D`.

### Fase 2

**DT-03 — Variantes de versión.**
- *Preguntas:* `choice` cerrado: original / directo / remix / remaster /
  acústica / instrumental / karaoke / cover o tributo / sped up o nightcore.
- *Consumidores:* `DT-00`, ediciones, playlists inteligentes y `DT-04`.
- *Línea base:* los calificadores de `clean_title`.

**DT-04 — Impostores antes de descargar.**
- *Estado:* lo pedido frente al candidato del proveedor.
- *Preguntas:* `noul` para «¿karaoke o tributo?», «¿clean cuando se pidió
  explicit?» y «¿versión acelerada?».
- *Código:* en la ruta sin ISRC, un candidato marcado pasa a revisión en vez
  de descargarse.
- *Línea base:* `identity_conflicts`.

**DT-06 — Normalizar géneros.**
- *Preguntas:* `choice` contra una taxonomía fija versionada.
- *Código:* guarda el género canónico junto al original y nunca sobreescribe
  el del proveedor.

### Fase 3

**DT-05 — Letras basura.**
- *Preguntas:* `noul` para «¿es de esta canción?», «¿es una traducción?» y
  «¿es texto de relleno?».
- El nivel de sincronía y el idioma los sigue calculando el motor de letras
  (ADR-0017/0018).

**DT-07 — Limpieza de etiquetas.**
- *Detecta:* «feat.» en el título, calificadores en el campo de título,
  «Track 01», «Unknown Artist» y todo en mayúsculas.
- *Código:* propone el cambio y la persona lo acepta.

**DT-08 — Reordenar resultados de búsqueda.**
- La búsqueda de texto completo trae los candidatos y el modelo puntúa su
  relevancia (`score`).
- Nunca añade resultados que la búsqueda no trajo.

**DT-09 — Lo que no es música.**
- *Detecta:* interludios, skits, intros, podcasts y ruido.
- *Código:* los excluye del aleatorio y de las estadísticas si el usuario lo
  activa.

**DT-10 — Explicit/clean sin la marca del proveedor**, a partir de la letra.
Sirve para un modo familiar opcional.

### Fase 4 (exploratorias)

**DT-11 — Playlists en lenguaje natural.**
- El modelo elige con `choice` sobre los géneros y décadas que existen en la
  biblioteca, y con `noul` sobre las exclusiones.
- El código arma las reglas v2 de ADR-0013 y la persona las ve antes de
  guardar.

**DT-12 — Radio local.**
- El código elige candidatos por género, BPM y tonalidad, y el modelo puntúa
  «¿encaja después de esta?».
- Nunca sale nada a la red con el motor local.

**DT-13 — Estado de ánimo.**
- Depende de que el motor de audio (ADR-0011) mida energía y BPM.
- Sin esas medidas no se activa.

**DT-14 — Asistente de reporte.**
- Clasifica el síntoma que escribe el usuario contra el mapa síntoma → código
  de la guía de depuración para agentes (#508), y las cadenas de error de
  proveedor en categorías accionables.
- Adjunta solo datos redactados.

## Fuera de alcance

- Cualquier acción automática a partir de la señal.
- Validar portadas o cualquier entrada de imagen: los motores previstos son de
  texto.
- Generar texto (nombres o descripciones de playlists).
- Enviar la biblioteca a un tercero sin el consentimiento de `DT-P2`.
