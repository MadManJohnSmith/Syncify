# Download Pipeline

> **Idioma:** español. Los títulos de sección están en inglés y el cuerpo
> sigue en español; no hay traducción de este documento todavía. El índice
> que marca su estado está en `docs/README.en.md`.

**Único motor:** este pipeline nativo es la única ruta de descarga. D14 (#126)
retiró los caminos Python de `scripts/services/`; `download_bridge.py` queda como
tombstone sin handlers (ADR-0009, D-13).

**Estado de revisión:** 2026-11-14 — re-derivación contra el árbol (verificación dirigida de símbolos y comportamiento; D-04b, issue #59). Re-deriva y absorbe la re-revisión del 2026-10-25 (cadena de encolado `queue_downloads` → `commands/queue.rs::add_to_queue`; bucle del worker event-driven con `slot_available_notify`; claim atómico vía `claim_next_item`; `process_download_claimed` + `process_download_internal`; estado `cancelled`; payload de `syncify:download_progress`) y las entradas del 2026-11-06/07 (puerto de proveedores ADR-0023, invalidación de caché de streaming ADR-0024). Ajustado ahora al árbol: `worker.rs` concentra el bucle del worker, el claim atómico y el supervisor; el arranque del worker ya no es un reset simple — ejecuta en orden `sanitize_stuck_downloads` (TASK-84: descargas `downloading` de más de 1 h a `failed` y staging purgado), `reconcile_downloads_on_startup` (`services/operation_recovery.rs`), `recover_interrupted_jobs` (`download/job.rs`) para el reset restante a `queued`, `repair_unresolved_queue_sources` y la restauración de la concurrencia desde `sync_settings` (SB01: superficie canónica; la KV `dl_concurrent_downloads` queda como lectura tolerante de legado). El barrido periódico cada 60 s aplica la misma sanitización TASK-84. Sigue sin verificar en escritorio real la ejecución de descargas de punta a punta (GUI, red viva): véase README §"Verification and limitations".

**Último cambio:** 2026-11-22 — D16 (issue #128): escritor ID3v2 compartido
para MP3 (título, artista, álbum, álbum-artista, año, pista/disco, ISRC y APIC)
con relectura y restauración del original ante fallo, enganchado en la entrega
del orquestador; el gate de D05 ya lee y exige los tags de MP3 — archivos:
`download/id3_writer.rs`, `download/orchestrator.rs`, `download/verification.rs`,
`src-tauri/Cargo.toml`. Previo: 2026-11-21 — #338 (follow-up de D05/#117): el gate falla
cerrado ante FLAC/M4A ilegible (lector ausente ≠ lectura fallida), el recheck
estricto no confía en la calidad anunciada, la duración de cabecera documenta
su límite frente al truncado de cola, Deezer free queda declarado para
D11, Tidal ya no duplica el `320` y un rechazo no deja fichero promovido
sin dueño — archivos: `download/verification.rs`, `worker.rs`,
`download/quality_reconcile.rs`, `services/tidal_pipeline.rs`,
`crates/syncify-core-domain/src/quality.rs`. Previo: 2026-11-19 — L14 (issue #109): la biblioteca expone los
cinco estados de descarga y la calidad efectiva en la consulta de página,
filtra por estado y calidad, comparte la regla de estados con la cobertura de
álbum (L07) y reutiliza `enqueue_downloads` (`redownload`) /
`delete_track_audio`. Previo: 2026-11-19 — D05 (issue #117): gate de verificación de entrega antes de `complete` (`download/verification.rs`), `fallback_action` aplicado por el worker, piso de bitrate por proveedor y `downloads.account_id` — archivos: `worker.rs`, `download/verification.rs`, `download/quality_reconcile.rs`, `download/provider_gateway.rs`, `download/progress.rs`, `download/orchestrator.rs`, `crates/syncify-core-domain/src/quality.rs`. Previo: 2026-11-14 — re-derivación completa contra el árbol (issue #59) — archivos: `worker.rs`, `download/job.rs`, `services/operation_recovery.rs`. Previo: 2026-11-07 — P6 Fase C (ADR-0024): la descarga completada invalida la caché de streaming de la pista — archivos: `worker.rs`, `services/stream_cache.rs`. Previo: 2026-11-06 — P5: el despacho de proveedores pasa por el puerto `download/provider_gateway.rs` (ADR-0023) — archivos: `download/orchestrator.rs`, `download/provider_gateway.rs`, `download/providers/*`, `download/quality_reconcile.rs`, `worker.rs`. Previo: 2026-10-25 — re-revisión de comportamiento contra el árbol. Previo: 2026-08-25 — eliminación del módulo legacy `downloader.rs` (QBDLX/streamrip) y del bundle `resources/qbdlx-mod/`. Previo a ese: S40 — 2026-03-30.
**Leer antes de modificar:** `worker.rs`, `commands/queue.rs`, `commands/download.rs`, `services/stream_cache.rs`
**Archivos core:**
- `src-tauri/src/worker.rs` (bucle del worker, claim atómico, eventos de progreso, supervisor auxiliar)
- `src-tauri/src/download/mod.rs` (module index)
- `src-tauri/src/download/orchestrator.rs` (DownloadOrchestrator)
- `src-tauri/src/download/provider_gateway.rs` (puerto `DownloadProvider`, registro, `ProviderRequest`/`ProviderDelivery`/`ProviderError`)
- `src-tauri/src/download/qobuz.rs` (credential-free Qobuz download)
- `src-tauri/src/download/tidal.rs` (credential-free Tidal download)
- `src-tauri/src/download/providers/` (adaptadores por proveedor: llamada al motor, normalización, provenance y reconciliación de calidad)
- `src-tauri/src/download/quality_reconcile.rs` (reconciliación de calidad física compartida)
- `src-tauri/src/download/amazon.rs` (Amazon Music download)
- `src-tauri/src/download/http_client.rs` (shared HTTP client)
- `src-tauri/src/download/progress.rs` (DownloadRequest, progress types)
- `src-tauri/src/download/lyrics.rs` (LyricsClient for embed)
- `src-tauri/src/download/songlink.rs` (Songlink/Odesli cross-service)
- `src-tauri/src/download/identity.rs` (reglas de acuerdo de identidad título/duración compartidas por preflight y verificación en descarga)
- `src-tauri/src/download/id3_writer.rs` (D16: escritor/lector ID3v2 compartido para MP3, con relectura y restauración)
- `src-tauri/src/download/resolver.rs` (resolve_download_plan: una única decisión de pista/edición, servicio, cuenta y calidad)
- `src-tauri/src/download/audio_inspector.rs` (métricas reales del fichero descargado: metaflac/mp4ameta/cabeceras)
- `src-tauri/src/download/verification.rs` (D05: gate de verificación de entrega — duración, tags, portada — antes de `complete`)

---

## Flujo Completo

```
┌─────────────────────────────────────────────────────────┐
│  FRONTEND: enqueueDownloads({ target: "tracks", … })    │
│  → commands/enqueue.rs::enqueue_downloads               │
│  → commands/library.rs::perform_enqueue_tracks          │
│    → perform_add_to_queue: INSERT INTO download_queue   │
│      status='queued', priority, position, created_at    │
│      (+ identidad de fuente: service_*, target_*)       │
└──────────────────────┬──────────────────────────────────┘
                       │
                       ▼
┌─────────────────────────────────────────────────────────┐
│  BACKGROUND WORKER (worker.rs — spawn supervisado en    │
│  el setup de main.rs)                                   │
│                                                         │
│  1. On startup, en orden:                               │
│     a. sanitize_stuck_downloads (TASK-84): las filas    │
│        'downloading' de más de 1 h pasan a 'failed'     │
│        y se purga su staging                            │
│     b. reconcile_downloads_on_startup                   │
│        (services/operation_recovery.rs)                 │
│     c. recover_interrupted_jobs (download/job.rs):      │
│        el resto de 'downloading' → 'queued'             │
│     d. repair_unresolved_queue_sources                  │
│     e. Concurrencia restaurada de sync_settings (SB01)  │
│  2. Loop:                                               │
│     a. Cada 60 s: sanitize_stuck_downloads (TASK-84,    │
│        >1 h → 'failed')                                 │
│     b. Check stopped flag → break                       │
│     c. Wait if paused (Notify-based)                    │
│     d. Si no hay hueco de concurrencia: espera en       │
│        slot_available_notify.notified() (fallback 50 ms)│
│     e. claim_next_item(): SELECT WHERE status='queued'  │
│        ORDER BY priority DESC, position ASC,            │
│        created_at ASC + UPDATE atómico a 'downloading'  │
│        (WHERE id=? AND status='queued')                 │
│     f. process_download_claimed(...) en tokio::spawn    │
│     g. Si no hay items: espera en slot_available_notify │
│        (fallback 500 ms) — sin sondeo con sleep fijo    │
└──────────────────────┬──────────────────────────────────┘
                       │
                       ▼
┌─────────────────────────────────────────────────────────┐
│  process_download_claimed() → process_download_internal(): │
│  1. increment_active() (en el bucle, antes del spawn);  │
│     el decremento lo hace ActiveDownloadGuard al caer   │
│  2. Emit DownloadProgressEvent { status: "started" }    │
│  3. mark_downloading(queue_id)                          │
│  4. Fetch TrackMeta from DB (title, isrc, album, etc.)  │
│  5. resolve_download_output_dir() + preferencias de     │
│     embed/artefacto; build DownloadRequest              │
│  6. DownloadOrchestrator::download_track(request)       │
│  7. On success: mark_complete (con métricas reales de   │
│     download/audio_inspector.rs; si el ledger quedó     │
│     escrito, invalida la caché de streaming de la pista │
│     vía stream_cache::invalidate_track, ADR-0024),      │
│     emit "complete"                                     │
│  8. On failure: mark_failed, emit "failed"              │
└─────────────────────────────────────────────────────────┘
```

### Queue States

| Status        | Meaning                                  | Transition          |
|---------------|------------------------------------------|---------------------|
| `queued`      | Waiting to be picked up by worker        | → downloading       |
| `downloading` | Active download in progress              | → complete / failed |
| `complete`    | Successfully downloaded                  | terminal            |
| `failed`      | Download failed, retry_count incremented | → queued (manual)   |
| `cancelled`   | Cancelled by user                        | terminal            |

El CHECK de la tabla (`migrations/0004_production.sql`) admite exactamente estos
cinco valores. `cancel_download` / `cancel_queue_item` (`commands/queue.rs`)
mueven una fila `queued` o `downloading` a `cancelled`, y `get_queue_stats` lo
cuenta como estado aparte.

### Worker State (DownloadWorkerState)

```rust
struct DownloadWorkerState {
    paused: Arc<AtomicBool>,          // pause/resume control
    stopped: Arc<AtomicBool>,         // permanent stop
    active_count: Arc<AtomicUsize>,   // current active downloads
    max_concurrent: Arc<AtomicUsize>, // default: 2
    unpause_notify: Arc<Notify>,      // wake waiters on resume
    slot_available_notify: Arc<Notify>, // wake loop on freed slot or new item
}
```

Methods: `pause()`, `resume()`, `stop()`, `wait_if_paused()`, `notify_available()`,
`active_downloads()`, `increment_active()` / `decrement_active()`,
`set_max_concurrent()`, `is_paused()` / `is_stopped()`.

### Estado en la biblioteca (L14 — issue #109)

La biblioteca no ejecuta descargas ni decide calidad: lee el estado de la cola
y del ledger. `commands/library_query.rs` proyecta en la MISMA consulta de
página los cinco estados del badge —`downloaded` si `downloads.file_path`
existe; si no, `downloading`, `queued` o `failed` según la fila de
`download_queue`; `not_downloaded` en el resto— y la calidad efectiva del
fichero (`FLAC 24/96`). `library_albums.rs` agrega esos mismos estados para la
cobertura del álbum con la expresión compartida; no hay una regla duplicada
ni una consulta por pista.

Las acciones reutilizan la única cola: encolar y re-descargar entran por
`enqueue_downloads` (con el guardrail de deduplicación; `redownload` limpia
las filas de cola de esa pista y la reencola por `perform_add_to_queue`). La
fila y el fichero de `downloads` se conservan hasta que la entrega nueva se
promueve; si el intento falla o se cancela, la pista sigue reproduciéndose en
local (#563). «Borrar audio» llama a `delete_track_audio` (L04):
elimina el Download, sus entradas de cola y el fichero, y conserva Track,
TrackSource, pertenencia y evidencia de edición.

### Ficheros que ya no están en disco (#674)

El arranque marca `downloads.missing_since` cuando la ausencia es demostrable
(`operation_recovery::sweep_missing_download_files`; un disco desmontado no lo
es) y avisa solo de las nuevas. `MissingDownloadsNotice.vue`, fijo en Downloads
hasta que el usuario decide, ofrece volver a descargarlas, quitarlas del
registro o dejarlas. `forget_missing_downloads` recibe las pistas confirmadas,
vuelve a mirar el disco y borra solo filas de `downloads` cuya ausencia
demuestra esa pasada (una marca anterior no basta): ni ficheros ni pistas. Las
que están otra vez en la cola dejan de contar, y vuelven si su descarga falla. Todo listado que lea `downloads` para el estado o la calidad filtra
`missing_since IS NULL`.

### Download Sources (pipeline Rust-nativo: `download/orchestrator.rs`)

| Service | Implementación | Método |
|---------|----------------|--------|
| Qobuz | `download/qobuz.rs` (`QobuzDownloader`) | API oficial de Qobuz con firma de requests (`build_request_signature`), resolución de token y proxy fallback — HTTP nativo, sin subprocess ni binarios externos |
| Tidal | `download/tidal.rs` (re-export del crate externo `syncify-tidal-downloader`) | Cliente HTTP nativo con progreso |
| Amazon | `download/amazon.rs` (`AmazonDownloader`) | Vía servicio DoubleDouble |

El despacho de descarga pasa por el puerto de proveedores
(`download/provider_gateway.rs`, ADR-0023): el orquestador resuelve
Qobuz/Tidal/Amazon por nombre y cada adaptador (`download/providers/*.rs`)
encapsula la llamada al motor, la normalización de provenance y la
reconciliación de calidad física. La política de fallback, auth, progreso y
SongLink sigue en el orquestador; SongLink sigue siendo un resolvedor, no un
proveedor.

El worker instancia `crate::download::DownloadOrchestrator` dentro de
`process_download_internal` (`worker.rs`). El directorio de salida lo resuelve
`resolve_download_output_dir()` (método de `DownloadWorker` en `worker.rs`):
`folder_settings.base_folder` → `settings.dl_download_path|download_path` →
fallback `dirs::audio_dir()/Syncify`. Único proceso externo en `download/`:
`ffmpeg` del sistema, usado por `download/lyrics.rs` para conversión (no forma
parte de las descargas).

La decisión de pista/edición, servicio, cuenta y calidad se calcula una sola vez
en `download/resolver.rs` (`resolve_download_plan`), y las reglas de identidad
compartidas (título + duración) viven en `download/identity.rs`; el preflight
que decide qué se puede encolar está en `commands/queue.rs`
(`evaluate_track_preflight`, `preflight_download_batch`). Una pista sin fuente
descargable se busca antes en el catálogo de Qobuz y Tidal (ISRC y, si no hay,
metadatos), en el orden de prioridad de descarga y detrás de la puerta de
identidad (`resolve_catalog_source`, #739).

### Verificación de entrega antes de `complete` (D05 — issue #117)

Antes de promocionar una fila a `complete`, el worker corre el gate
`verify_delivery_before_complete` (`download/verification.rs`, ejercitado por
`tests/delivery_verification_test.rs`) sobre el fichero ya promovido, y
recortado si el usuario activó el ajuste (ADR-0030), a través de `verify_then_complete` (`worker.rs`), que es
la costura única gate → `mark_complete`:

- **Duración física** dentro de la tolerancia fijada de ±2 s frente a la del
  catálogo (`DURATION_TOLERANCE_SECS`). El silencio recortado por el trimmer se
  descuenta exacto y no amplía la tolerancia: cuenta la duración entregada (antes
  del recorte) o la del fichero recortado, por si el catálogo ya venía sin ese
  silencio. Lo que la API declara del ítem se compara solo con la entregada.
  Con el mismo ISRC y un fichero que dura lo que declara la API, la diferencia
  con el catálogo puede llegar a 10 s (o al 10 % en pistas de menos de 100 s).
  Más allá puede ser otra versión con el ISRC reutilizado, o un catálogo
  equivocado: se prueban los demás candidatos y, sin otro mejor, va a Reviews.
  Sin evidencia en alguno de los dos lados (MP3 sin lector de duración, catálogo
  sin `duration_ms`) no se compara.
- **Tags releídos** (título, artista, álbum, disco, pista) corroboran el
  catálogo: un tag ausente o distinto cuando el catálogo lo declara es fallo.
  FLAC vía metaflac, M4A vía mp4ameta y MP3 vía el escritor ID3 compartido
  (`download/id3_writer.rs`, D16): un MP3 sin tag ya no se salta, sus tags son
  evidencia y se exigen los que el catálogo declara.
- **Portada válida** (datos presentes con magia JPEG/PNG) solo cuando el
  usuario pidió incrustarla (`embed_artwork`); en MP3, además, solo cuando el
  adaptador aportó `cover_url` (ver D16 más abajo).
- **Calidad física manda**: una decisión `RejectedQuality` de la política
  compartida, o una entrega por debajo de lo pedido bajo política estricta,
  rechaza la entrega. La política estricta es `fallback_action = 'skip'` de
  Ajustes **o** el job con `allow_fallback = false`; con fallback permitido la
  entrega completa declarando la caída (`CompletedWithQualityShortfall` /
  `CompletedWithQualityFallback`, `quality_fallback_used = 1` y motivo).

Si el gate falla, la fila se marca `failed` con el prefijo
`DeliveryVerificationFailed:` y **no queda fila de esa entrega en el ledger de
`downloads`**. `mark_complete` conserva además una defensa: una decisión
`RejectedQuality` nunca se promociona a `complete`. Un rechazo después de
`checkpoint_promoted` retira el rastro de la propia entrega. Algunas rutas
(Tidal, `tidal_pipeline` §9) escriben su fila de `downloads` y hacen commit
antes del gate, y esa fila puede llevar un `track_id` distinto al de la cola:
el pipeline rechaza el hint por mismatch de identidad y resuelve por
`track_sources`/ISRC/artista+título, o crea una pista nueva. La propiedad no se
deduce del `track_id`: el journal de la descarga (`operation_journal`,
`entity_id = queue_id`) fija el `expected_output_path` justo antes del gate, y
solo cuando una entrada de esta entrega declara la ruta se retira su fila —por
`file_path`, que en esa ruta ya es única porque §9 borra las ajenas en la misma
transacción— y se aparta el fichero. Hay tres casos en el rechazo: con prueba
del journal, fila (por `file_path`) y fichero se retiran; con filas en la ruta
pero sin prueba se conservan fila y fichero, porque podrían pertenecer a otra
pista; y si no hay ninguna fila para el path —el caso dominante fuera de
Tidal, pues solo el pipeline de Tidal escribe en `downloads` antes del gate—
el fichero va directo a cuarentena. También se conserva todo si falla la
consulta o el borrado del ledger. El fichero se mueve a una cuarentena
explícita
(`<directorio de la entrega>/.syncify-quarantine/`, con el `queue_id` en el
nombre) para conservar el audio válido de un rechazo por portada, tags o
calidad. El nombre y la ruta viven en una sola definición de dominio
(`REJECTION_QUARANTINE_DIR_NAME` y `rejection_quarantine_dir` en
`crates/syncify-core-domain/src/layout.rs`), que comparten el gate y la
biblioteca. El escáner (`scan_local_audio_entries`) poda ese subárbol con
`is_rejection_quarantine`, y la reconciliación física tampoco lo relinka como
huérfano: ni `sync_local_library` ni un re-escaneo posterior reimportan el
rechazo. Si crear la cuarentena o mover el fichero falla, el rechazo
**elimina el audio como último recurso**: la invariante es que la biblioteca no
indexe la entrega rechazada, no que el audio sobreviva. El motivo del fallo
incluye la ruta de cuarentena cuando se movió. El orden gate → `mark_complete`
se prueba por comportamiento con `verify_then_complete`, la misma costura que
usa el worker, no buscando cadenas en el fuente; en producción `mark_complete`
no tiene otra llamada, así que no hay ruta de promoción que esquive el gate.

**Restos y retención de lo rechazado (#891, #675).** Apartar un rechazo es un
solo paso (`rejection_cleanup::quarantine_rejected_delivery`): mueve el audio
(rename o, si la cuarentena está en otro volumen, copia verificada) y después
recoge siempre su `.lrc`, los sidecars de las carpetas sin audio y las carpetas
vacías, también cuando el audio ya no estaba. Un segundo rechazo de la misma fila
no pisa al primero: si los bytes son idénticos se queda una copia, y si no, entra
con otro nombre. Lo que no se puede mover se deja; solo el audio se borra como
último recurso.

**Volver a descargar no pierde lo que había (#891).** La promoción escribe encima
del fichero de la pista y el gate verifica después. Antes de descargar,
`previous_delivery::PreviousDelivery` guarda en `.staging/previous-<uuid>/` un
enlace duro (o una copia, si el volumen no los admite) del audio y su `.lrc`, y la
fila de `downloads`. Si la entrega se rechaza o falla, todo vuelve a su sitio antes
de recoger los restos; si se acepta, la copia se borra. Tidal apunta su fichero en
`downloads` antes del gate, así que la copia es también la que recuerda el fichero
anterior: si la extensión cambió (AAC → FLAC), se retira al completar.

**El audio se guarda como llega (ADR-0030).** El recorte de silencio digital está
apagado de fábrica. Si se activa y quita el inicio, `lyrics_timing` mueve las
letras de la etiqueta, del `.lrc` y de la base. Las letras que el usuario editó o
fijó se conservan al volver a descargar y vuelven a la etiqueta y al `.lrc`.
`find_trimmed_downloads` encuentra lo que recortaron versiones anteriores; volver
a bajarlo es la acción `redownload`.

**Una pista, una descarga a la vez (#891).** `claim_next_item` no reclama una pista
que otra fila está descargando, y los reintentos (`job::retryable_rows_sql`: uno,
por causa, todos, los de un trabajo y los de un login) devuelven a la cola la fila
fallida más reciente de cada pista, o ninguna si la pista ya está en curso. Las
filas fallidas más antiguas de esa pista se quedan como estaban.

**Completar es una sola transacción (#891).** `mark_complete` escribe `complete` en
la cola y la fila de `downloads` juntas. Si la segunda falla, la descarga queda
`failed` con la causa y se puede reintentar; antes constaba como completa y la
biblioteca no la veía. Una medida que el esquema no admite (un FLAC de 20 bits) se
guarda como desconocida.

**El manifest se agrupa (#891).** Escribir `manifest.json` recorre todas las filas de
la cola. Se escribe al terminar una descarga y después descansa nueve veces lo que
tardó (mínimo 1 s); las que terminan entretanto comparten la escritura siguiente
(`manifest_writer::ManifestTurns`). Si la app se cierra durante ese descanso, el
manifest se pone al día con la próxima descarga.

La cuarentena se conserva entera mientras el usuario no elija otra cosa: es la
única copia de esos ficheros. Los límites viven en Ajustes → Folder Structure → «Rejected
downloads» (`dl_rejected_max_age_days`, `dl_rejected_max_size_gb`; `0` o ausente
es sin límite). `rejection_retention::enforce` los aplica al guardarlos, al
arrancar y cada hora: primero lo que supera la edad, luego lo más antiguo hasta
caber en el tamaño. La UI pide antes la vista previa
(`get_rejected_downloads_status` con los límites nuevos) y confirma con el número
de ficheros y los bytes que se borrarían. Solo cuentan los ficheros con la marca
`rejected-q<id>` dentro de un `.syncify-quarantine` de la biblioteca (el de la raíz
y los que versiones anteriores dejaban en cada álbum); cualquier otro es ajeno y
no se toca.

**Siguiente candidato antes de fallar (#939, puntos 1 y 2).** Un rechazo del
gate ya no termina la fila al primer veredicto. Si el motivo dice que *ese
fichero* no es la pista (duración fuera de tolerancia, ISRC o tags que no
cuadran) o que no se puede confirmar (`IdentityConflict`, p. ej. una
recopilación en lugar del álbum pedido), el worker excluye ese ítem del proveedor y vuelve a resolver:
primero el plan sin él (`ResolutionExclusions`, por id de servicio e ítem) y,
si el plan se queda sin candidatos, una búsqueda en catálogo (ISRC primero,
servicios por prioridad) que salta los ítems ya rechazados
(`resolve_catalog_source_skipping`). La búsqueda solo corre con las mismas
condiciones que la resolución viva de siempre, y tras un rechazo nunca con un
ítem fijado y `allow_fallback = false`, tampoco en filas de Smart Studio: ese
ítem no se cambia. Si el adaptador bajó un reemplazo verificado del ítem fijado
(Qobuz y Tidal lo dicen en `DownloadResult.item_service_track_id`), el rechazo
excluye el entregado y también el pedido, y cuenta como un solo intento. Cada
intento baja el fichero completo,
así que una fila prueba como mucho `MAX_DELIVERY_CANDIDATES` (3) candidatos; un
ítem rechazado no se descarga dos veces en la misma fila y el rechazado sigue
yendo a cuarentena como siempre. Sin otro candidato, la fila falla con el
último veredicto del gate y su ruta, con la marca `[N candidates tried; no
other candidate left]`, nunca con «sin fuente». No prueban otro candidato: el
rechazo de calidad estricta (`RejectedQuality`, que ya deja su
evidencia `denied` por cuenta) y una verificación que no llegó a correr. Tras
un rechazo tampoco se repite el refinamiento de fuente (#829/#830): ya eligió
en el primer intento y su búsqueda no conoce los ítems rechazados. Las
búsquedas por texto (descubrimiento de Tidal y Qobuz, y la búsqueda de catálogo
del preflight y del worker) ponen antes la copia con el ISRC del catálogo que
la que solo coincide por álbum o posición (`edition_gate::prefer_catalog_isrc`);
solo reordenan, porque otra edición con otro ISRC puede ser la misma grabación
(#831, #881) y eso lo decide el gate.
Prueba de punta a punta: `tests/delivery_next_candidate_939_test.rs`.

**Entregas dudosas a Reviews (#939, puntos 3 y 4).** Dos veredictos del gate
no dicen que el fichero sea malo sino que no se puede confirmar, y una persona
los decide en Reviews → Downloads con **Keep anyway** o **Reject**:

- *Otra edición* (`DeliveryFailure::EditionVariant`, `kind = edition_variant`):
  todos los incumplimientos son el ISRC del ítem o la duración frente al
  catálogo (al menos uno de los dos), más, como mucho, otra posición de pista o
  disco; así que artista, título calificado y álbum coinciden. Y el fichero
  dura lo que la API declara para el ítem (±tolerancia): un truncado o un
  avance de 30 s no lo cumplen y siguen siendo un rechazo sin revisión. Sin
  duración declarada tampoco hay revisión. Es un rechazo a todos los efectos:
  el worker prueba otro candidato antes (punto 1), y solo si ninguno pasa el
  gate va a Reviews la primera entrega dudosa de la fila (la del plan).
- *Conflicto de identidad* (`NeedsReview`, `kind = identity_conflict`): mismo
  recorrido. Primero se prueban los demás candidatos; si ninguno pasa, va a
  Reviews con su fichero y sus acciones.

Si el candidato siguiente falla en el proveedor sin llegar al gate, la fila
conserva ese error y la entrega retenida se ofrece igual en Reviews
(`keep_held_delivery_reviewable`).

En los dos casos el fichero sigue en la cuarentena de rechazos y la fila falla
con la clase `needs_review` y el mensaje `SentToReviews: …` con el veredicto
entero. La tabla `download_reviews` (migración 0157) guarda dónde está el
fichero, adónde iba y el `DownloadResult` de la entrega; Reviews solo muestra
las revisiones abiertas cuya fila sigue `failed` (si la fila se reintentó y se
completó, la duda ya no aplica). Un nuevo intento que vuelve a acabar en
revisión deja la anterior `superseded`.

- **Keep anyway** (`resolve_download_review` con `keep`): mueve el fichero de la
  cuarentena a su destino (nunca encima de un fichero que ya esté ahí), pasa la
  fila de `failed` a `downloading` y la completa con el mismo `mark_complete` de
  una entrega verificada (ledger, calidad, fila `complete`). Si algo lo impide,
  el fichero vuelve a la cuarentena y la fila queda `failed`. Los ficheros
  auxiliares que la cuarentena recogió (portada suelta, letra) no se devuelven.
- **Reject** (`reject`): borra el fichero de la cuarentena (dos pasos en la
  interfaz). La fila sigue `failed`. Solo se toca un fichero dentro de la
  carpeta de cuarentena.

Código: `src-tauri/src/download/delivery_review.rs`, `is_edition_variant` en
`verification.rs`, `send_to_reviews` en `worker.rs`; interfaz en
`ui/src/components/DownloadReviewsPanel.vue` (pestaña Downloads de Reviews).
Pruebas: `tests/delivery_next_candidate_939_test.rs` (otra edición va a Reviews,
Keep la completa, Reject borra el fichero, un rechazo normal no abre revisión).

**Límites de evidencia (#338).** «Falta de lector» y «lectura fallida» son
cosas distintas: un formato sin lector (p. ej. WAV) se salta, pero un
FLAC/M4A/MP3 no vacío que su lector no puede parsear **falla cerrado**. Bajo
política estricta, una reinspección física fallida tampoco cae a los valores
anunciados por el proveedor. La duración verificada sale de la cabecera
(STREAMINFO/mvhd): detecta un preview o un fichero equivocado con cabecera más
corta; si no hay ninguna duración física, el check se salta por falta de
evidencia y solo la política estricta rechaza la reinspección fallida; y **no**
detecta un truncado por la cola que conserva la cabecera completa; la
corroboración con longitud decodificable queda fuera porque
duplicaría un decode completo por pista. El verificador existe
(`verify_flac_integrity_stream` en `crates/syncify-flac-writer`: MD5 PCM de
STREAMINFO o decode-check) y cablearlo exige medir antes ese coste por pista,
así que el hito documenta el límite en vez de improvisarlo. Ambos lados están
fijados en `tests/delivery_verification_test.rs` y en los tests unitarios del
módulo.

**Piso de bitrate por proveedor** (matriz en
`syncify_core_domain::quality::provider_lossy_floor_kbps`, consumida por
`quality_reconcile` y por los adaptadores):
SoundCloud 128, Deezer 320
(128 en cuentas free), Qobuz/Tidal/Amazon 320 por su matriz. El piso global de
320 dejó de aplicarse en duro; la reconciliación y el orquestador consultan la
matriz del servicio que entrega. Un MP3 128 se declara como lo que es
(`lossy`), nunca se etiqueta lossless. Ningún adaptador repite el `320` a
mano: Tidal también resuelve su piso por la matriz. La mitad `account_free`
del piso de Deezer **sigue abierta** y queda como entregable de D11 (el
adaptador nativo de Deezer): el registro de
`download/providers/` tiene Qobuz, Tidal, Amazon y SoundCloud, así que ninguna ruta
de descarga entrega con `service = "deezer"`, y `accounts` tampoco persiste el
plan; cuando el adaptador aterrice debe pasar la capa de la cuenta en vez del
`false` fijo de `quality_reconcile`.

**Atribución de cuenta**: `DownloadResult.account_id` viaja desde
`ProviderDelivery.account_id` y el ledger escribe `downloads.account_id` con
la cuenta que entregó (fallback: `resolved_account_id` de la fila), como
evidencia de enrutado para el panel de jobs.

### Staging y promoción (#891)

Qobuz descarga el audio en `<biblioteca>/.staging/<queue_id>.part` y sus
sidecars en `.staging/qobuz-<uuid>/`; Tidal lo baja todo a
`.staging/tidal-<uuid>/`. El directorio por descarga evita que dos álbumes
compartan `cover.webp`, que tiene nombre fijo. Es un
`download::staging::StagingDir`: se borra al soltarlo, así que ni un error ni una
cancelación (que descarta el futuro) dejan restos; si la app muere, lo quita la
purga de arranque de `.staging`, que respeta los directorios vivos de este
proceso. Hasta la 0.6.6 Tidal usaba `<temp del sistema>/syncify_staging_<uuid>`,
fuera de esa purga; `staging::sweep_legacy_staging` retira al arrancar los que
quedaron, con más de un día. El escáner de biblioteca no entra en `.staging`.

`download::promotion::promote_file` lleva el fichero a la biblioteca: `rename` en
el mismo volumen y, entre volúmenes, copia por bloques a `<destino>.promote.tmp`,
verificada por SHA-256 y renombrada encima. Lo que ya ocupaba el destino queda
intacto si algo falla o se cancela, y ningún fichero se carga entero en memoria.

La fila declara su `.part` en `download_queue.staging_path` al empezar;
`cancel_download` y la recuperación lo borran solo si es de verdad un fichero de
staging (`operation_recovery::is_staging_file`).

### Portada y letra durante la transferencia (#43)

Con la edición y la cuenta ya fijadas, Qobuz y Tidal piden portada y letra a la
vez que el audio (`download/complements.rs`). Las etapas de portada y letra
encuentran el resultado en su caché; si no está, lo piden como siempre. Corre
dentro de la descarga, sin tareas sueltas: si el audio falla o el usuario
cancela, se abandona.

### Lo que falta y lo que falla se dice (#660)

- **Junto al audio.** La letra, las portadas y el booklet no invalidan la entrega,
  pero cada copia que falla (`download::sidecars::UnsavedSidecars`, Qobuz y Tidal)
  viaja en `DownloadResult::unsaved_files`: queda en `decision_reason` de la fila,
  visible en el detalle de la descarga, y convierte el aviso de completada en uno
  de ficheros que faltan. Si la portada incrustada regenera después el sidecar, no
  se avisa. El mensaje lleva nombre y causa; la carpeta queda en el log, porque el
  texto se pega en informes.
- **La firma del audio.** Si al etiquetar un FLAC no se puede dejar el MD5 original
  de STREAMINFO, el etiquetado falla y la entrega no se promociona.
- **La fila.** Que una lectura falle no significa que la fila no exista:
  `mark_failed` la cierra igual (o la reencola si la base de datos está bloqueada)
  y el completado deja decidir a su UPDATE condicionado. Si la base de datos no
  acepta el completado, la fila queda `failed` con esa causa.
- **Los pánicos.** `run_dispatch_loop` atrapa el pánico de una descarga, cierra la
  fila y su entrada del journal con la causa y sigue con la siguiente. No se
  reintenta sola: el mismo pánico volvería a salir.
  Los runners de login (`account_login::spawn_attempt`) y la descarga de una portada
  compartida hacen lo mismo: cierran su intento para no bloquear a los siguientes. Un
  intento de login que quedó `pending` al cerrar la app consta como `failed` al
  arrancar.
- **El enlace rechazado.** El audio de Qobuz se baja con un enlace firmado que no
  lleva la sesión, así que un 401/403 de ese servidor no dice nada de la cuenta: se
  pide otro enlace hasta tres veces, luego se prueba la misma edición con las demás
  cuentas del plan y, si nadie la entrega, la fila se reintenta más tarde. Solo se
  pide reconectar cuando la API rechaza la sesión al pedir el enlace nuevo.
- **Las escrituras.** `scripts/tests/test_silent_write_ratchet.py` tampoco admite
  `if let Ok(..) = sqlx::query("INSERT ..`, que perdía el error igual que `let _ =`.

### Tagging MP3/ID3 compartido (D16 — issue #128)

MP3 no tenía escritor: Qobuz/Tidal etiquetan FLAC con `syncify-flac-writer` y
M4A/AAC con `mp4ameta`, pero un MP3 salía sin ID3. D16 añade
`download/id3_writer.rs` como **única** implementación de tagging MP3 y la
engancha en el orquestador, no en cada adaptador:

- **Crate `id3` 1.17** (ID3v2.3). Se eligió frente a `lofty` porque solo añade
  un paquete a `Cargo.lock` sin dependencias transitivas nuevas —`bitflags 2`,
  `byteorder 1` y `flate2` ya estaban— y frente a un writer propio porque los
  encodings y el tamaño syncsafe son donde se rompe la compatibilidad con
  reproductores externos. ID3v2.3 es la versión que leen sin ambigüedad los
  reproductores de escritorio; v2.4 sustituye `TYER` por `TDRC` y hay lectores
  antiguos que no la interpretan.
- **Qué escribe**: título (`TIT2`), artista (`TPE1`), álbum (`TALB`),
  álbum-artista (`TPE2`), año (`TYER`), pista/total (`TRCK`), disco/total
  (`TPOS`), ISRC (`TSRC`, si el catálogo lo trae) y portada frontal (`APIC`).
  Es parche: un campo `None` conserva el frame existente, para no borrar un
  APIC que el adaptador ya incrustó. Un total de pistas desconocido (el
  pipeline lo deja en 1) no se escribe como `5/1`.
- **Contrato de fallo**: antes de escribir copia el original a un hermano
  temporal; tras escribir **relee y compara campo a campo**. Si la escritura o
  la relectura fallan, restaura el original byte a byte y devuelve error. Si
  la restauración también falla, el error lo declara explícitamente
  (`RestoreFailed`). Un MP3 no se entrega «a medias».
- **Enganche de entrega**: `DownloadOrchestrator::tag_mp3_delivery` corre
  después de que el proveedor entregue el fichero y antes de que el resultado
  salga del orquestador. Para FLAC/M4A es un no-op. Deezer/SoundCloud (D11,
  D12) **aún no tienen adaptador nativo**: cuando lo tengan, cualquier `.mp3`
  que produzcan pasa por este mismo paso sin una segunda implementación. La
  portada viaja como `cover_url`, no como bytes, y el hook solo la busca si
  `embed_artwork` está activo: con la preferencia apagada no hay petición de
  red ni APIC. La descarga tiene un tope de 15 s (`COVER_FETCH_TIMEOUT`),
  respeta la cancelación del carril y alimenta `Mp3Tags::with_cover`.
  - **Sin URL** (ausente, vacía o en blanco): no se descarga nada y, en MP3,
    el gate D05 **no exige** APIC (no hay nada que incrustar). FLAC/M4A
    conservan su gate de portada de siempre.
  - **URL con descarga correcta**: se escribe el APIC y el gate lo exige.
  - **URL con descarga fallida o APIC inválido**: se omite el APIC y el hook
    no tumba el paso de entrega, pero el gate D05 —`require_cover =
    embed_artwork && (!is_mp3 || cover_expected)`— **rechaza** la entrega
    porque el adaptador prometió portada. El fichero va a cuarentena como
    cualquier rechazo de D05.
- **Relectura de parche**: la comparación solo exige los campos pedidos
  (`Some`). Un `None` conserva el frame existente y no se compara, para que un
  MP3 ya etiquetado no se rechace por no repetir todos los campos.
- **Verificación**: el gate de D05 lee el ID3 con el mismo módulo. Un MP3 sin
  tag es `Readable` con campos ausentes (falla los tags que el catálogo
  declara), y un tag corrupto es `Unreadable` (falla cerrado), igual que
  FLAC/M4A.
- **Sin transcodificar y sin migración**: el test compara el payload de audio
  antes y después de etiquetar y exige igualdad byte a byte. El fixture real
  es 0,3 s de silencio LAME embebido en el test (no se versiona un binario) y
  el test parsea la cabecera ID3v2.3 con un lector independiente del crate.

### Aceptación de punta a punta (D15 — issues #127, #451)

`tests/downloads_worker_e2e_test.rs` corre el job, la cola y el worker de
producción contra un Qobuz simulado en loopback y mira el resultado como lo ve
el usuario (estado del job, registro y ficheros etiquetados en disco): favoritos,
parcial, reintentar, cancelar a media transferencia y morir a media
transferencia. `tests/mp3_external_reader_test.rs` lee con `ffprobe` un MP3 que
pasó por el escritor ID3 común, el que usará todo servicio que entregue MP3. La
descarga de Deezer se retiró del plan (ADR-0009); el MP3 real de SoundCloud lo
prueba su adaptador (#124).

Con 30.000 pistas, en 4 núcleos y SQLite en memoria (2026-12-25): estimar tarda
0,25 s (presupuesto 5 s) y encolar 0,42 s en 60 lotes (presupuesto 30 s). Los
presupuestos están en `tests/scale_enqueue_fixture/mod.rs`.

### Interacción con la sesión de reproducción (P6 — ADR-0024)

La reproducción prefiere el fichero local: `PlayerState::open`
(`services/playback_session.rs`) consulta `downloads` antes de streamear. Dos
consecuencias directas sobre el pipeline de descarga:

- **Invalidación de caché al completar** (corrección 4 de la Fase C): cuando
  `mark_complete` escribe el ledger de `downloads`, invoca
  `stream_cache::invalidate_track` con el app handle del worker, que borra las
  entradas de caché de streaming de la pista (fichero, `.done` y `.partial` de
  todas las calidades; el sufijo `-` del prefijo evita colisiones
  `track-1-`/`track-11-`). Así la siguiente reproducción no sirve contenido
  viejo: o manda el fichero recién descargado, o se vuelve a streamear. Si el
  ledger no llegó a escribirse, la caché se conserva (fallo blando; una
  invalidación fallida nunca falla la descarga y la LRU la recoge después).
- **Parciales reanudables y re-resolución única en streaming** (correcciones 2
  y 3 de la Fase C): el streaming progresivo reanuda por HTTP Range desde el
  byte recibido (un servidor sin soporte de Range degrada a descarga desde
  cero) y DASH trunca a la frontera del último segmento completo y continúa en
  el siguiente (marcador `.partial`); la cabecera FLAC se valida antes de dar
  un parcial por bueno. Un fallo de catálogo 401/403/410 re-resuelve UNA vez
  (ADR-0010.enm.4). La reanudación de parciales de la propia cola de descargas
  (staging de `download_queue`) queda fuera del alcance (deuda declarada en
  ADR-0024).

### Worker Supervisor (en `src-tauri/src/main.rs`, dentro del `setup`)

- Spawns worker in `tokio::task::spawn`
- Catches panics via `JoinHandle`
- Auto-restarts up to 3 times with backoff (5s first, 30s subsequent)
- Emits `worker_restarted` / `worker_fatal` events

---

## Campos críticos en DB

| Table | Column | Notes |
|-------|--------|-------|
| `download_queue` | `id`, `track_id`, `status`, `priority` | Queue state machine |
| `download_queue` | `position` | Orden de reclamación (`priority DESC, position ASC, created_at ASC`); añadida por `migrations/0046_download_queue_resume.sql` junto a `resumable`/`staging_path` |
| `download_queue` | `started_at`, `completed_at` | Timing |
| `download_queue` | `progress_percent` | Updated during download |
| `download_queue` | `error_message`, `retry_count` | Failure tracking |
| `download_queue` | `service_id`, `service_name`, `service_track_id`, `service_album_id`, `target_title`, `target_artist`, `target_album`, `target_isrc`, `smart_studio_origin`, `allow_fallback` | Identidad de fuente bloqueada en la cola (`migrations/0050_download_queue_source_identity.sql`) |
| `download_queue` / `downloads` | `requested_quality`, `effective_quality`, `requested_format`, `effective_format`, `quality_decision`, `provider_fallback_used`, `quality_fallback_used`, `decision_reason` | Quality policy y decision tracking (`migrations/0060_quality_policy_and_decision_tracking.sql`) |
| `downloads` | `track_id`, `file_path`, `downloaded_at` | Completed download records |

---

## Eventos Tauri emitidos

| Event | Payload |
|-------|---------|
| `syncify:download_progress` | `DownloadProgressEvent` (struct en `worker.rs`): `{ queue_id, track_id, title, artist, status, progress_percent, message, bytes_downloaded, total_bytes, percent, instant_kbps, average_kbps, phase, terminal, phase_timings }` |
| `worker_restarted` | `{ restart_count, max_restarts }` |
| `worker_fatal` | `{ message, restart_count }` |

Status values: `"started"`, `"downloading"`, `"complete"`, `"failed"`

---

## Puntos de ruptura conocidos

1. **Worker restart limit**: After 3 panics, worker stops permanently until app restart. No self-healing beyond that.
2. **Interrupted downloads**: el arranque primero sanciona (TASK-84: `downloading` de más de 1 h → `failed`, staging purgado) y después resetea el resto de `downloading` a `'queued'` (`recover_interrupted_jobs`). Las descargas interrumpidas se reintentan desde cero (la reanudación de parciales de `download_queue` es deuda declarada en ADR-0024).
3. **ffmpeg en PATH**: `download/lyrics.rs` requiere `ffmpeg` del sistema para conversión de audio; no hay binario empaquetado ni fallback.

### Resueltos / eliminados (2026-08-25)

- ~~**qbdlx-mod path**~~ — ELIMINADO: la ruta `get_qbdlx_path()` → `<resource_dir>/qbdlx-mod/QobuzDownloaderX-MOD.exe` vivía solo en el módulo muerto `src-tauri/src/downloader.rs`, que fabricaba `{output}/{track_id}.flac` sin verificar el archivo. Se borró el módulo, el vendor `resources/qbdlx-mod/` (~3,1 MB de fuente C# de terceros, GPL-3.0) y la clave `"resources"` de `tauri.conf.json`. El pipeline Qobuz vivo es Rust-nativo y nunca consumió ese binario.
- ~~**streamrip (`rip`) availability**~~ — OBSOLETO: solo existía en `downloader.rs` eliminado; Tidal/Amazon usan clientes HTTP nativos.
- ~~**Output directory no configurable**~~ — RESUELTO: `resolve_download_output_dir()` (método de `DownloadWorker` en `worker.rs`) resuelve el output-dir dinámicamente desde settings.
- ~~**Dos orquestadores**~~ — RESUELTO: `downloader.rs` (DB+subprocess) eliminado; queda un único `download::DownloadOrchestrator` (`download/orchestrator.rs`).

### Legacy QBDLX (por si se quiere reintroducir)

La arquitectura histórica delegaba las descargas de Qobuz al binario Windows QobuzDownloaderX-MOD vía subprocess. Se eliminó el 2026-08-25 (commit pendiente): el módulo que la invocaba llevaba meses muerto (cero referencias `crate::downloader` / `downloader::` fuera de sí mismo) y cada instalador arrastraba 3,1 MB de fuente C# ajena que jamás se compilaba en esta máquina (no hay dotnet).

Referencias upstream pineadas para una eventual reintroducción:

- Upstream (fork MOD): https://github.com/DJDoubleD/QobuzDownloaderX-MOD
- Proyecto original (AiiR): https://github.com/ImAiiR/QobuzDownloaderX
- Librería de API aislada: https://github.com/DJDoubleD/QobuzApiSharp
- Licencia del vendor: GPL-3.0 (LICENSE en el historial git). La copia vendida NO traía versión/commit pineados (el csproj solo pinea dependencias NuGet: Newtonsoft.Json 13.0.3, QobuzApiSharp 0.0.8, TagLibSharp 2.3.0); entró al repo en el commit inicial `cf23c01`.

Para reintroducir un binario real: recuperarlo del historial (`git log -- src-tauri/resources/qbdlx-mod`), compilarlo con dotnet FUERA de este repo, publicarlo como artefacto descargable, volver a añadir `"resources"` al `bundle` de `tauri.conf.json` y apuntar la resolución de ruta al nuevo layout.

### Descargas masivas: favoritas y biblioteca completa (decisión del 2026-12-25)

Pedido de Alan en llamada (25 dic): bajar todas las canciones favoritas, poder
bajar también las playlists que tengan alguna de ellas, y bajar toda la
biblioteca con un solo botón, antes de cerrar la beta. El «Download favorites»
anterior era un formulario de prueba (fuente, destino, cuenta, límite 5–100,
prioridad) y, con tipo «All», bajaba además todas las pistas de los álbumes y
artistas favoritos.

Decisiones aceptadas en la llamada:

- **Un solo flujo** para favoritas y biblioteca completa: un diálogo que dice
  cuántas pistas faltan, cuántas ya están descargadas y cuánto pesan, y un
  botón para empezar. La calidad es la de Ajustes.
- **Favoritas = canciones favoritas** (`kind = favorites`, `itemType = tracks`),
  no las pistas de álbumes y artistas favoritos.
- **Se sincroniza antes**, solo: cada cuenta activa con sync de favoritos
  sincroniza sus canciones antes de estimar.
- **Lo ya descargado no se vuelve a bajar**: `filter.skipDownloaded` deja fuera
  las pistas con `downloads.file_path` (la misma marca que pinta «downloaded»
  en Library).
- **Biblioteca completa**: `kind = selection` con `filter.scope = "library"`
  (sin tocar el CHECK de `download_jobs.kind`).
- **Playlists**: el diálogo de favoritas lista las playlists con alguna
  canción favorita (`get_favorite_track_playlists`), con su número de pistas y
  cuántas faltan, **ninguna marcada**. Cada playlist elegida es su propio job
  `kind = playlist` y al cerrarse escribe su `.m3u8` con el escritor de
  siempre: el formato que ya se probó en Symfonium no cambia. Las pistas que
  ya están en cola por el job de favoritas no se duplican.
- **Peso estimado por minutos**: MB por minuto según la capacidad de cada
  pista (Hi-Res 24, CD 6,6, 320 kbps 2,4, con pérdida 1,2) con la calidad
  pedida como tope; una pista sin duración cuenta 4 minutos. Antes un Hi-Res
  contaba 35 MB fijos y se quedaba corto.
- **Disco**: antes de empezar se compara el peso con el espacio libre de la
  carpeta de descargas y se avisa si no va a caber.
- **Bajar solas las nuevas favoritas**: opción en Ajustes, apagada al inicio.
- **El formulario técnico se queda** como «Advanced job» para pruebas, fuera
  del botón principal.
