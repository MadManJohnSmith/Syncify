# Playlist System

> **Idioma:** español. Los títulos de sección están en inglés y el cuerpo
> sigue en español; no hay traducción de este documento todavía. El índice
> que marca su estado está en `docs/README.en.md`.

**Estado de revisión:** 2026-12-24 — #888: envío a cuentas con vista previa y confirmación, `.m3u8` al renombrar o borrar y aviso de playlist incompleta. Sin verificar contra cuentas reales. Antes: 2026-11-29 — PL08 (#161): pull en sync de cuenta y refresco manual, tombstone que impide recrear una importada borrada, fuente desaparecida que deja la playlist huérfana (marca en `sync_quarantine` + estado de push) y posiciones canónicas 0..n-1 al importar. Antes: PL02 follow-up (#367): quitar identifica la ocurrencia clicada por `position`, el alta recompacta una playlist importada y el reorden exige el orden completo (rechaza el payload parcial). Antes: PL04b (#430): builder visual de reglas smart v2 con grupos AND/OR anidados, preview de recuento y primera página cancelable, edición de orden y límite 1..10.000, y compatibilidad de apertura/edición con v1 (se muestra como AND plano y se reescribe v2 al guardar). Antes: PL04a (#429): reglas smart v2 versionadas con grupos AND/OR anidados, campos de álbum/duración/playCount/último play/favorito/descargado, orden y límite 1..10.000; las reglas v1 siguen leyéndose como AND plano y sin migración. Antes: 2026-11-22 — #362: la regla smart `has_lyrics` evalúa `lyrics.content` (columnas reales) en vez de columnas inexistentes. Antes: 2026-11-21 — PL02 (#155) sobre el modelo de ocurrencias de PL00 (#153): añadir una pista ya presente crea otra ocurrencia, quitar quita una, reordenar mapea cada entrada a su ocurrencia y persiste posiciones contiguas 1..N, `track_count` cuenta ocurrencias y el import de archivo conserva repeticiones. Antes: PL01 (#154) — CRUD local, identidad estable y borrado con tombstone. Sin verificar: importaciones contra servicios reales en vivo.

**Último cambio:** 2026-12-24 — envío confirmado de playlists (#888). Antes: 2026-11-29 — pull y tombstones de PL08 (#161). Antes: contrato de ocurrencias de #367. Antes: builder UI y edición de reglas smart v2 (#430). Antes: reglas smart v2 y preview backend (#429). Antes: 2026-11-22 — regla smart `has_lyrics` corregida (#362). Antes: 2026-11-21 — ocurrencias y posiciones de PL02 (#155). Antes: 2026-11-18 — CRUD local y borrado de PL01 (#154). Antes: re-revisión 2026-10-25 — símbolos en lugar de números de línea y razonamiento de SoundCloud corregido. Antes: ítem 9.1 del plan post-auditoría (2026-10-02) — estado real de la importación de playlists por servicio. Antes: S40 — 2026-03-30 — archivos: `migrations/0006_playlists.sql`, `commands/library.rs`, `commands/service.rs`
**Leer antes de modificar:** `commands/tools.rs` (Python bridge playlist commands), `scripts/playlist_bridge.py`
**Archivos core:**
- `migrations/0006_playlists.sql` (schema), `migrations/0048_playlist_sync.sql` (identidad remota `playlist_sources`) y `migrations/0110_pl00_local_playlist_model.sql` (modelo local: `local_uuid`, tombstone `deleted_at`, unicidad por posición)
- `src-tauri/src/commands/service.rs` — `upsert_playlist_and_source`, `import_spotify_playlists`, `import_qobuz_playlists`, `import_tidal_library`, `import_deezer_library`, `import_apple_music_library` (helpers `emit_import_progress`/`emit_import_complete`)
- `src-tauri/src/commands/library.rs` (`get_local_playlist_tracks`, `get_playlists`, `add_to_playlist`, `create_playlist`)
- `src-tauri/src/commands/playlists.rs` (`recompact_playlist_positions`, `match_entry_to_track`)
- `src-tauri/src/commands/tools.rs` — `fetch_remote_playlist_tracks`, `export_playlist`, `match_playlist_to_service` (Python bridge playlist commands)
- `src-tauri/src/sync/playlist_send.rs` (preparar y ejecutar un envío), `sync/playlist_write.rs` (lectura y escritura por servicio), `commands/playlist_send.rs` (IPC y vista previa vigente) y `commands/playlist_push.rs` (cuentas con copia y cambios sin enviar)
- `scripts/playlist_bridge.py` (Python bridge for cross-service ops)

---

## Flujo Completo

### Playlist Import (Spotify)

```
FRONTEND → invoke("import_spotify_playlists")
    │
    ▼
service.rs::import_spotify_playlists()
    │
    ├── 1. Load credentials, refresh token
    ├── 2. Paginate user playlists (offset/limit=50)
    ├── 3. For each playlist:
    │     a. upsert_playlist_and_source(...)
    │        → SELECT playlist_sources WHERE account_id=? AND service_playlist_id=?
    │        → fallback: SELECT playlists WHERE account_id=? AND service_playlist_id=?
    │        → si no hay service_playlist_id, busca por nombre (playlists locales)
    │        → si la fila encontrada tiene tombstone (deleted_at), devuelve None:
    │          el usuario la borró y el sync no la recrea (PL01 #154)
    │        → UPDATE playlists (metadatos + last_synced) o INSERT, y registra
    │          la identidad remota en playlist_sources
    │     b. Paginate playlist tracks (limit=100) mientras page.next exista
    │     c. For each track:
    │        - get_or_create_artist → get_or_create_album_with_compilation
    │          → get_or_create_track  (varios artistas → compilación: Various Artists)
    │        - INSERT OR IGNORE track_artists (primary + featured)
    │        - INSERT OR IGNORE track_sources
    │        - INSERT OR IGNORE playlist_tracks (playlist_id, track_id, position)
    │     d. recompact_playlist_positions(playlist_id) → posiciones 0..n-1 y track_count
    ├── 4. Emit "import-progress" per playlist
    └── 5. Emit "import-complete" { service, imported, tracks }
```

### Local Playlist Management (UI-created)

```
FRONTEND → invoke("create_playlist", { name, description })
    → library.rs: INSERT INTO playlists (account_id NULL, local_uuid UUID,
      service_playlist_id = 'local_' || name, name, ...)
      (el nombre no es único: la cuenta NULL lo exime del índice UNIQUE; la
      identidad estable es local_uuid — PL00 #153, PL01 #154)

FRONTEND → invoke("update_playlist", { id, name?, description? })
    → playlists.rs: UPDATE solo name/description (+ updated_at) y solo si
      deleted_at IS NULL; local_uuid, service_playlist_id y account_id no se
      tocan (renombrar no cambia la identidad — PL01 #154)

FRONTEND → invoke("delete_playlist", { id })
    → playlists.rs: una local (sin cuenta o smart) se DELETE de verdad; una
      importada deja tombstone (deleted_at), borra sus playlist_tracks y
      conserva playlist_sources (la identidad remota que el sync consulta y
      con la que no la recrea — PL01 #154)

FRONTEND → invoke("add_to_playlist", { playlist_id, track_ids })
    → library.rs: una ocurrencia por track_id al final de la lista (repetir la
      pista la vuelve a añadir) y recompactación de la playlist entera a 0..n-1 +
      track_count en la misma transacción (PL02 #155, #367). La recompactación
      mantiene la base canónica 0..n-1 (Apple Music ya escribe 0-based).

FRONTEND → invoke("get_playlists")
    → library.rs: SELECT ... WHERE deleted_at IS NULL ORDER BY name

FRONTEND → invoke("remove_from_playlist", { playlist_id, occurrences })
    → playlists.rs: cada entrada `{ track_id, position }` borra ESA ocurrencia
      (comprobando que la posición siga apuntando a la pista) y recompacta
      posiciones 0..n-1 + track_count en la misma transacción (PL02 #155, #367; base 0 de PL08 #161)

FRONTEND → invoke("reorder_playlist_tracks", { playlist_id, positions })
    → playlists.rs: el payload es el orden completo, una entrada por ocurrencia
      con `new_position` 0..n-1; un payload parcial o con posiciones duplicadas
      se rechaza sin escribir (PL02 #155, #367)

FRONTEND → invoke("get_local_playlist_tracks", { playlist_id })
    → library.rs: SELECT tracks JOIN playlist_tracks WHERE playlist_id=?
      (una fila por ocurrencia, con su position)
```

Borrar una cuenta elimina sus playlists importadas (`DELETE FROM playlists
WHERE account_id = ?` en `perform_delete_account`, con sus fuentes) y nunca
las locales: estas no tienen cuenta (`account_id IS NULL`) y sobreviven al
borrado. La confirmación del borrado es el diálogo in-app R13 de la UI.

### Cross-Service Playlist Operations (Python Bridge)

```
FRONTEND → invoke("fetch_remote_playlist_tracks", { service, playlist_id })
    → tools.rs → python scripts/playlist_bridge.py get <service> <playlist_id>

FRONTEND → invoke("export_playlist", { service, playlist_id, format })
    → tools.rs → python scripts/playlist_bridge.py export <service> <id> --format json|m3u

FRONTEND → invoke("match_playlist_to_service", { playlist_file, target_service })
    → tools.rs → python scripts/playlist_bridge.py match <playlist_file> <target>
    (clasifica las entradas por disponibilidad de ISRC; NO consulta el catálogo del destino)
```

No hay comando Tauri `list_playlists`: el listado remoto vive en el subcomando
`playlist_bridge.py list <service>` (con sus `get_*_playlists()` por servicio), pero
ningún command de Rust lo invoca; la UI lista las playlists locales con
`get_playlists` y las del servicio con `fetch_remote_playlist_tracks`.

---

## Schema (0006 + 0110)

### playlists

| Column | Type | Constraints | Notes |
|--------|------|-------------|-------|
| `id` | INTEGER | PK AUTOINCREMENT | |
| `account_id` | INTEGER | NULL FK → accounts(id) ON DELETE CASCADE | Las locales no tienen cuenta (`NULL`, PL00 #153); las importadas sí |
| `service_playlist_id` | TEXT | NULL | Identidad remota; en las locales es la etiqueta histórica `local_<nombre>` |
| `name` | TEXT | NOT NULL | No es identidad y puede repetirse (PL01 #154) |
| `description` | TEXT | | Optional description |
| `owner_name` | TEXT | | Playlist owner |
| `is_public` | INTEGER | DEFAULT 1 | Boolean flag |
| `is_collaborative` | INTEGER | DEFAULT 0 | Boolean flag |
| `image_url` | TEXT | | Cover art URL |
| `track_count` | INTEGER | DEFAULT 0 | From service metadata |
| `last_synced` | TEXT | | Last sync timestamp |
| `local_uuid` | TEXT | UNIQUE parcial (no NULL) | Identidad estable de las locales; renombrar no la toca (0110) |
| `deleted_at` | TEXT | NULL | Tombstone de las importadas borradas (0110/PL01) |
| `created_at` | TEXT | DEFAULT CURRENT_TIMESTAMP | |
| `updated_at` | TEXT | DEFAULT CURRENT_TIMESTAMP | |

UNIQUE constraint: `(account_id, service_playlist_id)` — solo gobierna filas
con cuenta: SQLite trata los NULL como distintos, por eso dos locales pueden
compartir nombre. La identidad de las locales es `local_uuid` (índice único
parcial).

### playlist_tracks

| Column | Type | Constraints | Notes |
|--------|------|-------------|-------|
| `id` | INTEGER | PK AUTOINCREMENT | |
| `playlist_id` | INTEGER | NOT NULL FK → playlists(id) ON DELETE CASCADE | |
| `track_id` | INTEGER | NOT NULL FK → tracks(id) ON DELETE CASCADE | |
| `position` | INTEGER | NOT NULL DEFAULT 0 | Track order in playlist |
| `added_at` | TEXT | | When track was added |

UNIQUE constraint: `(playlist_id, position)` (0110 compactó las históricas a
1..N; desde PL08 #161 la canonización de pull y operaciones es 0..n-1; la misma
pista puede repetirse en la playlist)

### Indexes

- `idx_playlists_account` ON playlists(account_id)
- `idx_playlist_tracks_playlist` ON playlist_tracks(playlist_id)
- `idx_playlist_tracks_track` ON playlist_tracks(track_id)

---

## Campos críticos en DB

| Table | Column | Written By | Notes |
|-------|--------|-----------|-------|
| `playlists` | `account_id` | import / create_playlist | FK with CASCADE |
| `playlists` | `service_playlist_id` | import | Spotify/Qobuz playlist ID |
| `playlist_tracks` | `position` | import | Preserves original order |
| `playlist_tracks` | `playlist_id`, `track_id` | import / add_to_playlist | no es único: la misma pista se repite; lo único es `(playlist_id, position)` (PL02 #155) |

---

## Ocurrencias de la misma pista (PL02 #155)

Una playlist es una secuencia de ocurrencias, no un conjunto de pistas: la
misma pista puede aparecer varias veces y cada fila de `playlist_tracks` es una
ocurrencia con su propia `position`.

| Acción | Semántica |
|---|---|
| Añadir (`add_to_playlist`) | crea siempre una ocurrencia nueva al final, recompacta la playlist a 0..n-1 y recalcula `track_count`; repetir la pista la repite |
| Quitar (`remove_from_playlist`) | cada entrada `{ trackId, position }` quita ESA ocurrencia (la clicada), no la de menor posición de la pista; si la posición ya no existe no borra nada |
| Reordenar (`reorder_playlist_tracks`) | el payload es el orden completo (una entrada por ocurrencia, `new_position` 0..n-1); cada entrada mueve su ocurrencia y las posiciones quedan contiguas 0..n-1. Un payload parcial, con pistas de más o con `new_position` duplicada/fuera de rango se rechaza sin escribir |
| `track_count` | número de ocurrencias (`COUNT(*)` de `playlist_tracks`), no de pistas distintas |
| Import M3U/CSV/TXT | conserva las repeticiones del archivo tal cual, en orden |

Posiciones canónicas: **0..n-1** contiguas. `recompact_playlist_tracks_in_conn`
es el punto compartido de recompactación (quitar, sanear, alta) y el reorden
aplica su propia secuencia 0..n-1. El pull normaliza en
`finish_playlist_import` (PL08 #161), así que todos los brazos del proveedor
terminan en la misma base aunque Apple Music ya escriba el índice de la
relación. La UI numera las filas desde 1 al mostrarlas y envía la `position`
de la ocurrencia al quitar.

La acción por lotes de biblioteca (`library_actions::apply_add_to_playlist`)
sigue siendo idempotente por pista y reporta `already_in_playlist` en su
preview: es una superficie distinta (selección masiva con preview) y no crea
ocurrencias. Alinear esa acción con la semántica de ocurrencias queda fuera de
PL02.

## Pull y tombstones (PL08 #161)

El pull ocurre en el sync de cuenta (los brazos de `perform_sync_service` por
proveedor) y en el refresco manual (`perform_refresh_playlist`); no hay watcher
periódico (ADR-0012, decisión 8). La costura común es
`upsert_playlist_and_source` + `finish_playlist_import`.

| Caso | Comportamiento |
|---|---|
| Playlist importada borrada | `deleted_at` (tombstone) gana: el upsert devuelve `None` y `finish_playlist_import` no escribe pertenencia, huella, expansión ni canónica. La fila conserva `account_id`/`service_playlist_id` y `playlist_sources`, así que el sync no la recrea |
| Fuente desaparecida | La playlist y sus pistas se conservan. El refresco manual que termina sin errores y sin listar la playlist llama a `mark_playlist_source_orphaned`: pone la fuente en `sync_quarantine` y el estado de envío en `huérfana: …`, de modo que la ficha dice que esa copia ya no está; volver a enviarla crea una nueva. El siguiente pull que la reencuentre retira ambas marcas |
| Posiciones | `finish_playlist_import` recompacta a 0..n-1 sea cual sea el brazo del proveedor |
| Conflictos | Se aplican los modos de #76 (`editable`, `gana_proveedor`, `gana_local`); un tombstone gana a cualquiera de ellos |

Para el barrido completo de una cuenta, `sync_quarantine::reconcile_playlists`
ya calcula el conjunto de fuentes ausentes; el pull expone las mismas funciones
de marcar/retirar para que cualquier llamador use una sola definición.

## Mixes de Tidal

El dueño pidió importar por URL los mixes personales y de radio de Tidal
(2026-12-24). **Playlists → Import** reconoce `tidal.com/mix/<id>` y
`tidal.com/browse/mix/<id>` (en cualquier subdominio) y llama a
`import_tidal_mix`; las demás URL siguen importando todas las playlists de la
cuenta. El código está en `src-tauri/src/services/tidal_mix.rs`.

El mix entra por el brazo de Tidal del sync, con `only_playlist_ids =
["mix:<id>"]`: comparte sesión, renovación tras un 401, espera ante un 429,
enriquecimiento y modos de conflicto con cualquier playlist importada.

| Caso | Comportamiento |
|---|---|
| Identidad | `service_playlist_id = mix:<id>`; el prefijo lo separa del UUID de una playlist |
| Mismo mix otra vez, o Refresh en su ficha | Pone al día la misma playlist con lo que Tidal devuelve hoy; no crea copia. Con «gana local» se queda como está. Las pistas que salen del mix siguen en la biblioteca |
| Sync de cuenta | No lo toca: Tidal no lista los mixes entre las playlists |
| Mix caducado, ajeno o vacío (404, 403 o sin pistas) | Error con el motivo; la playlist importada se conserva, no queda huérfana y la cuenta no se invalida |
| Fallo a mitad de lectura | No se escribe nada: el mix se lee entero antes de tocar la base |
| Playlist borrada a mano | Pegar otra vez la URL la reabre: el tombstone frena al sync, no al usuario |
| Vídeos | Se omiten y se avisa de cuántos |
| Push | Rechazado: un mix es de solo lectura |

**Contrato del proveedor.** Tidal no lo documenta. Lo usan así tidalapi 0.9.0,
music-assistant y minim (consultados el 2026-12-24):

- `GET /v1/pages/mix?mixId=…&deviceType=BROWSER` trae el módulo `MIX_HEADER`
  (título, subtítulo, `mixType`) y el `TRACK_LIST` con sus pistas.
- `GET /v1/mixes/{id}/items` trae las pistas envueltas como los ítems de una
  playlist. Solo se pide si la lista de la página está incompleta o sin ISRC.

Sin verificar con una cuenta real: las pruebas
(`src-tauri/tests/tidal_mix_import_test.rs`) usan un Tidal simulado con esa
forma.

## Enviar una playlist a una cuenta (#888)

Destinos: Qobuz, Spotify y Tidal. Nada se escribe en un servicio sin una vista
previa confirmada (ADR-0012, enmienda del 2026-12-23).

```
FRONTEND → invoke("list_playlist_send_accounts", { playlistId })
    → cuentas con sesión, con `blocked_reason` si no pueden recibirla
FRONTEND → invoke("preview_playlist_send", { playlistId, accountId })
    → playlist_send::prepare_playlist_send: lee la playlist remota y busca los
      ids que faltan (biblioteca → ISRC → título y artista). No escribe.
      Emite "playlist-send-progress". Guarda el plan en memoria (30 min, solo el
      último) y devuelve su `preview_id`
FRONTEND → invoke("confirm_playlist_send", { previewId })
    → playlist_send::execute_playlist_send: retira el plan (vale una vez),
      comprueba que la playlist no cambió y escribe en tandas de 100
FRONTEND → invoke("cancel_playlist_send_preview")
    → detiene la búsqueda y descarta el plan
```

| Caso | Qué hace el envío |
|---|---|
| Primera vez | Crea la playlist, privada, y la enlaza **antes** de añadir pistas: si algo falla a medias, el siguiente envío la encuentra y completa lo que falte |
| Ya existe una copia | Se busca en `playlist_sends`, después en `playlist_sources` y después en las playlists de la misma canónica. Solo añade lo que no está |
| La copia ya no existe en el servicio | La vista previa lo dice y se crea una nueva |
| Pista que no está en el catálogo | Se lista y no se envía. Si lo que falló fue la búsqueda, se dice el error y se puede repetir |
| Emparejada por título y artista | Se marca «Check version»: puede ser otra versión |
| Mix de Tidal importado | El mix no se toca: el envío crea una playlist nueva con sus pistas |
| Pistas que solo están en el servicio | Se quedan. El envío nunca quita ni reordena |
| Quitada en el servicio (modo `editable`) | No se vuelve a añadir |
| Nombre cambiado en Syncify | Spotify lo recibe; Qobuz y Tidal conservan el suyo, porque su cliente no tiene esa operación |
| `gana_proveedor` | No se envía a su propia fuente: el sync desharía el cambio. Sí a otra cuenta |
| El servicio lista menos pistas de las esperadas | El resultado lo avisa: aceptó la petición pero omitió algunas, o aún se está actualizando. Solo lo que se lee después cuenta como visto en el servicio, así que lo omitido se vuelve a ofrecer y la cuenta queda con cambios sin enviar |
| El envío falló pero el servicio sí lo guardó | La siguiente vista previa lo comprueba y retira el error |
| Se edita la playlist durante el envío | Lo nuevo no va en él y la cuenta queda con cambios sin enviar |
| Descripción | Viaja al crear. En una playlist que ya existe no se toca |
| Mix de Tidal importado (`mix:<id>`) | No es una playlist del servicio: enviarlo crea una |

Una playlist local enviada gana su fila en `playlist_sources` y pasa a
`gana_local`, así que el sync no puede sustituirla por la copia. Una importada
enviada a otra cuenta solo se apunta en `playlist_sends` (migración 0156).

**Permiso de Spotify.** Escribir pide `playlist-modify-private` y
`playlist-modify-public`. Los permisos concedidos se guardan con la credencial;
una sesión anterior a #888 no los tiene y la cuenta aparece bloqueada con la
indicación de reconectarla en Accounts.

**Cambios sin enviar.** `playlists.push_mode` y `playlist_sources.push_mode`
(#422) deciden si guardar un cambio marca la cuenta como pendiente en
`playlist_push_state`. Es un aviso: ningún proceso vacía esa cola. Las copias de
`playlist_sends` se marcan siempre.

**Sin verificar en cuentas reales:** los envíos están probados con un proveedor en
memoria y con un servidor HTTP local que comprueba rutas, cabeceras y cuerpos.

## Playlists incompletas (#888)

`get_playlists` y `get_playlist` devuelven `provider_track_total` cuando el
servicio declara más pistas de las que Syncify llegó a leer
(`commands/playlists.rs::MISSING_TRACKS_TOTAL_SQL`), y la vista lo muestra como
«Incomplete (N of M)». `expansion_complete = 0` por sí solo no basta: una edición
local también lo apaga.

## Casi duplicados (#75, ADR-0006 decisión 34)

`services::playlist_canonical` fusiona sola las copias con el mismo nombre
normalizado y el mismo conjunto exacto de pistas. `services::playlist_duplicates`
cubre el caso siguiente: mismo nombre normalizado, contenido distinto y un
Jaccard de pistas distintas ≥ 90 % (`shared * 10 >= union * 9`). Esos pares se
guardan en `playlist_duplicate_reviews` (migración 0129) como
`possible_duplicate`, durante la misma canonicalización que agrupa las copias
exactas.

| Estado | Efecto |
|---|---|
| `possible_duplicate` | la ficha muestra el aviso y el diff de pistas; las playlists siguen en canónicas separadas |
| `merged` | solo por decisión manual (`resolve_playlist_duplicate`, `merge`): la canonicalización une los dos grupos exactos en una canónica; no se borra ninguna playlist, fuente ni pista |
| `dismissed` | descartado (`dismiss`); sobre un par `merged`, lo vuelve a separar |

Un par que baja del umbral, deja de compartir nombre o deja de ser elegible
(vacío, incompleto, borrado) se retira en la siguiente pasada, con cualquier
estado: una fuente que diverge se separa. El diff se calcula al leer
(`get_playlist_duplicates`) a partir de `playlist_tracks`, así que no se
desfasa.

## Smart playlists: reglas y evaluación

`parse_smart_rules_document` + `apply_smart_document`
(`src-tauri/src/commands/playlists.rs`) traducen las reglas a SQL parametrizado.
`preview_smart_playlist_count_core` devuelve el recuento,
`preview_smart_playlist_core` el recuento y la primera página, y
`create_smart_playlist_core` siembra `playlist_tracks`; los tres comparten el
mismo WHERE y ORDER BY.

**v1 (heredado).** Un array de `{field, operator, value}` o un payload
`{rules: [...]}` se lee como un AND plano, sin orden ni límite. La validación
es laxa histórica: campo/operador desconocidos se ignoran, un valor vacío no
filtra y los numéricos inválidos valen 0. Campos: `genre`, `quality` /
`audio_quality`, `artist`, `year`, `service`, `hasLyrics` / `has_lyrics`,
`addedDate` / `added_date`, `title`, más los nuevos `album`, `duration`
(segundos), `playCount`, `lastPlayed`, `favorite` y `downloaded`.

**v2 (versionado).** Objeto con `version: 2`, `match` (`all`/`any`) y `rules`
donde cada nodo es una regla o un grupo anidado con su propio `match` y
`rules`; `sort: {field, direction}` y `limit` (1..10.000) son opcionales. El
nivel superior y los grupos se combinan con `all` salvo que se indique otro
modo; cada grupo AND/OR se envuelve en paréntesis, así que la precedencia no
depende del orden textual. `limit` recorta tanto el recuento como la
materialización; sin `sort` el desempate estable es `t.id ASC`.

**Seguridad.** Los valores y el límite van siempre ligados como parámetros;
campos, operadores, campos de orden y direcciones se validan contra listas
blancas y un valor fuera de ellas devuelve `Err`. En v2 los numéricos y
booleanos deben parsear. Un valor con SQL (`' OR 1=1 --`) se liga como texto y
no altera el resultado. El JSON versionado no cambia el esquema.

**Builder UI (#430).** La edición vive en
`ui/src/components/playlists/SmartPlaylistBuilder.vue` y
`ui/src/components/playlists/SmartRuleGroupEditor.vue` (recursivo). La vista
`ui/src/views/PlaylistView.vue` solo abre/cierra el modal y llama a los
wrappers; no usa `invoke`. Los tipos y wrappers están en
`ui/src/api/types/playlists.ts` y `ui/src/api/playlists.ts`, con el
parseo/serializado del documento en `ui/src/utils/smartPlaylistRules.ts`.

IPC aditivo del dominio `playlists`:

- `preview_smart_playlist(rulesJson, offset?, limit?)` → `{count, offset, limit,
  tracks}` con la primera página, sin persistir.
- `update_smart_playlist(playlistId, name?, rulesJson)` → `Playlist`; valida el
  documento, rechaza una playlist que no sea smart y re-materializa
  `playlist_tracks` + `track_count` en la misma transacción.

El preview y el guardado envían **el mismo** `rulesJson`: el builder serializa
siempre v2 (`version`, `match`, grupos anidados, `sort` y `limit` opcionales).
Una v1 se abre como AND plano (`match: all`) y, al guardar, se reescribe v2;
no hay migración de esquema. El preview se puede cancelar: la respuesta en
vuelo se descarta por secuencia y no pisa el recuento mostrado. Orden y límite
se editan con topes 1..10.000; el backend vuelve a validarlos.

Regresión UI: `ui/src/__tests__/components/SmartPlaylistBuilder.spec.ts`,
`ui/src/__tests__/utils/smartPlaylistRules.spec.ts`,
`ui/src/__tests__/api/playlists.spec.ts` y
`ui/src/__tests__/views/PlaylistView.spec.ts`.

La regla `has_lyrics` (verdadera o falsa) se apoya en la tabla `lyrics` de
`migrations/0002_normalize_schema.sql`: el texto vive en `content` (con
`format` = `plain`/`lrc`/`ttml`), y una fila de instrumental puede estar vacía.
Por eso la condición es `l.content IS NOT NULL AND LENGTH(TRIM(l.content)) > 0`.
El recuento del dashboard usa `content IS NOT NULL AND content != ''` sin
`TRIM`, así que solo divergen con contenido de solo espacios (que aquí se
excluye). Las columnas `plain_lyrics` y
`synced_lyrics` nunca existieron en ese esquema. Mientras #187 (LY08) no aterrice
el almacén de versiones, `lyrics` es el único almacén que la regla debe leer;
cuando llegue, la condición tendrá que cubrir la unión de ambos.

Regresión: `src-tauri/tests/smart_playlists_persistence_test.rs`
(`test_has_lyrics_rule_matches_real_lyrics_schema`) cubre verdadero, falso y el
sembrado de la playlist sobre una BD `:memory:` migrada.

## Eventos Tauri emitidos

| Event | Payload |
|-------|---------|
| `import-progress` | `{ service, status, current, total, message }` (`emit_import_progress`) |
| `playlist-send-progress` | `{ playlist_id, account_id, done, total }` al preparar un envío (#888) |
| `import-complete` | dos formas: `import_spotify_playlists` emite `{ service, imported, tracks }`; el helper `emit_import_complete` (resto de servicios) emite `{ service, imported, skipped, message }` |

---

## Sync Per-Service

**La importación de playlists ocurre en Rust para 5 servicios, no solo para Spotify.**
El motor unificado `perform_sync_service_with_emitter` llama a
`upsert_playlist_and_source()` en las ramas `qobuz`, `tidal`, `spotify` y `deezer`, y
la rama `apple_music` importa las suyas vía `AppleMusicClient::import_playlists`
(expansión paginada cuando la relación viene truncada). SoundCloud no entra en la
importación, pero no por falta de capacidad: `SoundcloudClient::get_playlists` y
`SoundcloudClient::get_playlist_tracks` existen en `src-tauri/src/services/soundcloud.rs`
(detrás de `#[allow(dead_code)]`, cubiertos por `tests/soundcloud_playlists_client_test.rs`)
y el puente Python sí tiene `get_user_playlists` para sus servicios. Lo que falta es el
cableado: ningún comando Rust invoca a esos métodos del cliente para importar, y la UI
rechaza el servicio en `importPlaylists` con `Unsupported playlist service`.

| Servicio | Ruta de importación en Rust | Comando |
|---|---|---|
| Spotify | motor + `import_spotify_playlists` | `import_spotify_playlists` |
| Qobuz | motor + `import_qobuz_playlists` | `import_qobuz_playlists` |
| Tidal | motor (rama `tidal`) | `import_tidal_library` |
| Deezer | motor (rama `deezer`) | `import_deezer_library` |
| Apple Music | `AppleMusicClient::import_playlists` desde el brazo `apple_music` | `import_apple_music_library` |
| SoundCloud | — (cliente capaz en `services/soundcloud.rs`, sin comando que lo invoque) | — |

La UI enruta por servicio en `ui/src/api/playlists.ts::importPlaylists`
(spotify/qobuz/tidal/deezer) y rechaza el resto con `Unsupported playlist service`.

Lo que **sí** va por el puente Python `scripts/playlist_bridge.py` son las operaciones
de archivo, no la importación:
- `fetch_remote_playlist_tracks` (`playlist_bridge.py get <service> <id>`) → pistas de
  una playlist remota sin importar
- `export_playlist` (`playlist_bridge.py export <service> <id> --format json|m3u`) →
  exporta a archivo
- `match_playlist_to_service` (`playlist_bridge.py match <playlist_file> <target>`) →
  clasifica las entradas del archivo de playlist por disponibilidad de ISRC (no consulta
  el catálogo del destino; el matching real por ISRC contra la biblioteca local es
  `commands::playlists::match_entry_to_track`)

### UI Bindings

| Composable/View | Commands Used |
|----------------|---------------|
| `ui/src/api/playlists.ts`, `ui/src/api/accounts.ts` | `import_spotify_playlists`, `import_qobuz_playlists`, `import_tidal_library`, `import_deezer_library` |
| LibraryView.vue | `get_playlists`, `get_local_playlist_tracks` |
| PlaylistView.vue | `importPlaylists` (el wrapper que enruta por servicio), `get_playlist_push_state` |
| `ui/src/components/playlists/SendPlaylistDialog.vue` | `list_playlist_send_accounts`, `preview_playlist_send`, `confirm_playlist_send`, `cancel_playlist_send_preview` |
| TrackContextMenu | `add_to_playlist`, `create_playlist` |

Los wrappers de estos comandos viven en `ui/src/api/` (`libraryApi.getPlaylists` y el
objeto `playlistsApi`, entre otros); las vistas no invocan `invoke` directamente.

---

## Archivo `.m3u8` automático en la biblioteca (#874)

Al cerrar un job de descarga de playlist (`kind = 'playlist'`), el watcher
reescribe `Playlists/<nombre>.m3u8` dentro de la biblioteca con las pistas que
existen en disco, en el orden de la playlist y con rutas relativas a esa
carpeta (`commands/playlists.rs::write_playlist_m3u8_to_library`). Si la
playlist ya tenía todas las pistas descargadas no hay job que cierre: la vista
invoca el comando fino `write_playlist_m3u8`, que usa el mismo escritor, y
avisa del resultado.

Los nombres no son únicos: dos playlists distintas pueden llamarse igual (y
dos nombres distintos pueden sanear al mismo fichero). Para no pisarse, la
playlist con el **id local menor** conserva `<nombre>.m3u8`; las demás añaden
` [<id local>]` (por ejemplo `Mix [42].m3u8`). La regla depende solo de los ids
y del nombre saneado, no del orden de escritura, así que reescribir la misma
playlist reutiliza siempre su fichero y actualiza su contenido.

El nombre escrito queda en `playlists.library_m3u8` (#888). Renombrar la playlist,
aquí o en el servicio, reescribe el fichero con el nombre nuevo y borra el
anterior; borrarla lo borra. Si las pistas no están en disco, el fichero cambia de
nombre con el contenido que tenía. Solo se borra un fichero que la fila apunta;
uno anterior a la 0156, que no se apuntaba, se reconoce si su contenido es el que
Syncify escribiría, y si no, se deja. Si al renombrar una playlist toma el nombre
de otra, el fichero de la otra pasa al suyo; si ese nombre lo ocupa un fichero del
usuario, no se pisa y la playlist usa ` [<id>]`. Al cambiar la carpeta de la
biblioteca se olvidan los nombres apuntados: solo valían en la anterior.
Borrar una **cuenta** todavía deja los `.m3u8` de sus playlists.

## Puntos de ruptura conocidos

1. **CASCADE on account deletion**: Deleting an account CASCADE-deletes all its playlists AND their playlist_tracks. This is intentional but destructive.
2. **Re-importar no duplica playlists**: `upsert_playlist_and_source()` busca primero en `playlist_sources` por `(account_id, service_playlist_id)` y, si no encuentra, actualiza o inserta en `playlists`; las rutas que no pasan por él (p. ej. `AppleMusicClient::import_playlists`) hacen su propio `ON CONFLICT` sobre la misma clave. Lo que sí cambia en una reimportación son `playlist_tracks`: las pistas se re-vinculan y el orden se rehace.
3. **Playlist tracks vs library entries**: una pista puede estar en `playlist_tracks` sin fila en `library_entries`, y entonces la vista de biblioteca no la muestra. El motor unificado (`EnrichmentEngine`) y el importador de Apple Music crean la entrada (`library_entries` con `is_liked=1`); las rutas que solo escriben `playlist_tracks` no.
4. **Las playlists locales no son de ninguna cuenta**: desde PL00 (#153, migración 0110) `playlists.account_id` es nullable; `create_playlist` (`commands/library.rs`) inserta `account_id = NULL` con un `local_uuid` generado (identidad estable, independiente del nombre) y `service_playlist_id = 'local_' || name`. El parámetro `account_id` del IPC se conserva por compatibilidad y se ignora. Por eso borrar una cuenta no puede llevarse por CASCADE una playlist local.
5. **Position tracking**: el pull normaliza a 0..n-1 en `finish_playlist_import` (PL08 #161), así que todos los brazos del proveedor —incluido Apple Music, que escribe el índice de la relación— terminan en la misma base. Las operaciones del usuario (alta, quitar, reordenar) también dejan 0..n-1 y `track_count` al día (#367, #161).
