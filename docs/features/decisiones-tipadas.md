# Decisiones tipadas: duplicados, colas de revisión y calidad de biblioteca

**Estado de revisión:** 2026-11-30 (actualizado 2026-12-08) — `DT-A`
implementado; `DT-B` y `DT-C` siguen en diseño. Las rutas citadas se verificaron
contra `main` (`95818e9`). La decisión de arquitectura y alcance es ADR-0026, y
lo diferido está registrado en `docs/PLAN_MEJORA_POST_BETA.md`, grupo F.

Queda de la beta determinista: `DT-B` (acción «no es duplicado» y registro de
descartes en la vista de duplicados) y `DT-C` (retención verificada y
exportación de las decisiones humanas).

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
