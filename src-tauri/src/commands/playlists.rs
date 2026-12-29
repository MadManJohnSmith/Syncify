use super::*;

// Playlist Commands - submodule of crate::commands
// Manages playlist CRUD, reordering, and multi-service synchronization

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistTrackPosition {
    pub track_id: i64,
    pub new_position: i64,
}

/// Una ocurrencia concreta de una pista dentro de una playlist.
///
/// `position` identifica la fila de `playlist_tracks`; `track_id` se envía
/// junto a ella para comprobar que la posición sigue apuntando a la pista
/// clicada y no a otra que reutilizó ese hueco.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistTrackOccurrence {
    pub track_id: i64,
    pub position: i64,
}

/// Ficha de playlist con su pertenencia canónica. `flatten` mantiene el
/// contrato histórico de `Playlist`; los campos nuevos son aditivos para la UI.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlaylistDetail {
    #[serde(flatten)]
    pub playlist: Playlist,
    #[serde(default)]
    pub canonical_id: Option<i64>,
    #[serde(default)]
    pub is_primary: bool,
    #[serde(default)]
    pub sources: Vec<crate::services::playlist_canonical::PlaylistCanonicalSource>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncPlaylistsResult {
    pub playlists_synced: i64,
    pub tracks_linked: i64,
    pub message: String,
    /// S189-F2-5: desglose real por servicio desde la tabla local.
    #[serde(default)]
    pub services: Vec<PlaylistServiceSummary>,
}

/// Agregado de catálogo local para un servicio conectado.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PlaylistServiceSummary {
    pub service: String,
    pub playlists: i64,
    pub tracks_linked: i64,
    /// MAX(playlists.last_synced) del servicio, si existe.
    pub last_synced: Option<String>,
}

/// Total que declara el servicio cuando la playlist llegó incompleta (#888); si
/// no, NULL. `expansion_complete = 0` no basta: también lo pone una edición
/// local. Lo que distingue el caso es que el último recorrido del proveedor
/// (`provider_track_ids`) nunca llegó al total declarado.
pub(crate) const MISSING_TRACKS_TOTAL_SQL: &str = "(SELECT MAX(ps_i.reported_track_count)
    FROM playlist_sources ps_i
    WHERE ps_i.playlist_id = p.id
      AND ps_i.expansion_complete = 0
      AND ps_i.reported_track_count > p.track_count
      AND (ps_i.provider_track_ids IS NULL
           OR NOT json_valid(ps_i.provider_track_ids)
           OR json_array_length(ps_i.provider_track_ids) < ps_i.reported_track_count))";

/// Get detailed playlist information by ID, including every canonical source.
#[tauri::command]
pub async fn get_playlist(
    state: State<'_, AppState>,
    id: i64,
) -> Result<Option<PlaylistDetail>, String> {
    get_playlist_detail_core(&state.db, id).await
}

/// Testable read seam for the playlist detail contract.
pub async fn get_playlist_detail_core(
    db: &sqlx::SqlitePool,
    id: i64,
) -> Result<Option<PlaylistDetail>, String> {
    let mut tx = db
        .begin()
        .await
        .map_err(|e| format!("Failed to start playlist detail read: {}", e))?;
    let playlist = sqlx::query_as::<_, Playlist>(&format!(
        r#"
        SELECT
            p.id,
            p.name,
            p.description,
            p.owner_name,
            p.track_count,
            p.image_url,
            s.name as service_name,
            p.is_smart,
            p.rules_json,
            {MISSING_TRACKS_TOTAL_SQL} AS provider_track_total
        FROM playlists p
        LEFT JOIN accounts a ON a.id = p.account_id
        LEFT JOIN services s ON s.id = a.service_id
        WHERE p.id = ? AND p.deleted_at IS NULL
        "#
    ))
    .bind(id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| format!("Failed to get playlist: {}", e))?;

    let Some(mut playlist) = playlist else {
        return Ok(None);
    };
    playlist.name = syncify_core_domain::playlist_display_name(Some(&playlist.name)).to_string();
    let membership =
        crate::services::playlist_canonical::get_playlist_canonical_membership_in_conn(&mut tx, id)
            .await?;
    let (canonical_id, is_primary, sources) = match membership {
        Some(membership) => (
            Some(membership.canonical_id),
            membership.is_primary,
            membership.sources,
        ),
        None => (None, false, Vec::new()),
    };

    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit playlist detail read: {}", e))?;

    Ok(Some(PlaylistDetail {
        playlist,
        canonical_id,
        is_primary,
        sources,
    }))
}

/// Update a playlist's name or description
///
/// PL01 (#154): renombrar o editar la descripción no toca la identidad
/// (`local_uuid`, `service_playlist_id` ni `account_id`). Una playlist con
/// tombstone ya no existe para la UI y tampoco se puede editar.
#[tauri::command]
pub async fn update_playlist(
    state: State<'_, AppState>,
    id: i64,
    name: Option<String>,
    description: Option<String>,
    is_public: Option<bool>,
) -> Result<Playlist, String> {
    let previous_m3u8 = match &name {
        Some(_) => tracked_playlist_m3u8(&state.db, id).await,
        None => None,
    };
    let updated = update_playlist_core(&state.db, id, name, description, is_public).await?;
    if let Some((root, previous)) = previous_m3u8 {
        // El nombre ya está guardado: un fichero que no se pudo mover se anota,
        // no convierte el cambio en error.
        if let Err(error) = rename_playlist_m3u8(&state.db, id, &previous, &root).await {
            tracing::warn!(playlist_id = id, %error, "could not rename the playlist .m3u8");
        }
    }
    Ok(updated)
}

/// Raíz de la biblioteca y `.m3u8` que la playlist tiene ahora, si lo tiene. Un
/// fallo aquí se anota: no impide renombrar ni borrar la playlist.
async fn tracked_playlist_m3u8(
    db: &sqlx::SqlitePool,
    id: i64,
) -> Option<(std::path::PathBuf, String)> {
    let found = async {
        let paths = super::settings::resolve_effective_download_paths(db).await?;
        let root = std::path::PathBuf::from(&paths.library_root);
        let file = current_playlist_m3u8(db, id, &root).await?;
        Ok::<_, String>(file.map(|file| (root, file)))
    };
    found.await.unwrap_or_else(|error| {
        tracing::warn!(playlist_id = id, %error, "could not look for the playlist .m3u8");
        None
    })
}

/// Núcleo testeable de `update_playlist`: solo toca `name` y `description`
/// (más `updated_at`), nunca columnas de identidad, y rechaza playlists con
/// tombstone (la relectura final ya filtra `deleted_at`).
pub async fn update_playlist_core(
    db: &sqlx::SqlitePool,
    id: i64,
    name: Option<String>,
    description: Option<String>,
    is_public: Option<bool>,
) -> Result<Playlist, String> {
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| format!("Failed to start transaction: {}", e))?;

    if let Some(new_name) = &name {
        sqlx::query(
            "UPDATE playlists SET name = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ? AND deleted_at IS NULL",
        )
        .bind(new_name)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Failed to update name: {}", e))?;
    }

    if let Some(new_desc) = &description {
        sqlx::query(
            "UPDATE playlists SET description = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ? AND deleted_at IS NULL",
        )
        .bind(new_desc)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Failed to update description: {}", e))?;
    }

    // P-14: antes se ignoraba; ahora se guarda y lo aplica el envío.
    if let Some(public) = is_public {
        sqlx::query(
            "UPDATE playlists SET is_public = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ? AND deleted_at IS NULL",
        )
        .bind(i64::from(public))
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Failed to update the public setting: {}", e))?;
    }

    crate::services::playlist_canonical::canonicalize_playlist_in_conn(&mut tx, id).await?;

    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit update: {}", e))?;

    // PL07b (#421): con el push opt-in, guardar encola el trabajo. Nunca
    // convierte un guardado correcto en error, y con el modo `off` no hace nada.
    if let Err(error) = crate::services::playlist_push::enqueue_after_local_save(db, id, None).await
    {
        tracing::warn!(playlist_id = id, %error, "no se pudo encolar el push tras guardar");
    }

    // P-03: la UI mezcla esta fila sobre la que ya tiene, así que debe traer
    // los mismos campos que el listado (smart, reglas, duración, servicios).
    fetch_playlist_row(db, id).await
}

/// Delete a playlist and cascade delete its tracks associations
///
/// PL01 (#154): una playlist local (sin cuenta o smart) se borra de verdad:
/// es del usuario y no tiene contraparte remota que la resucite. Una
/// importada deja tombstone (`deleted_at`): sus pistas se borran, pero la
/// fila conserva su identidad remota (`account_id`, `service_playlist_id` y
/// su registro en `playlist_sources`) para que el siguiente sync, al
/// reencontrarla, no la recree (`upsert_playlist_and_source`).
#[tauri::command]
pub async fn delete_playlist(state: State<'_, AppState>, id: i64) -> Result<(), String> {
    let previous_m3u8 = tracked_playlist_m3u8(&state.db, id).await;
    delete_playlist_core(&state.db, id).await?;
    if let Some((root, previous)) = previous_m3u8 {
        if let Err(error) = delete_playlist_m3u8(&state.db, id, &previous, &root).await {
            tracing::warn!(playlist_id = id, %error, "could not remove the playlist .m3u8");
        }
    }
    Ok(())
}

/// Núcleo testeable de `delete_playlist`: local se DELETE, importada deja
/// tombstone. El borrado local de la fila dispara el ON DELETE CASCADE de sus
/// `playlist_sources` (0002); el DELETE explícito deja el intento legible.
pub async fn delete_playlist_core(db: &sqlx::SqlitePool, id: i64) -> Result<(), String> {
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| format!("Failed to start transaction: {}", e))?;

    let target: Option<(Option<String>, Option<i64>, i64)> = sqlx::query_as(
        "SELECT local_uuid, account_id, COALESCE(is_smart, 0) FROM playlists WHERE id = ? AND deleted_at IS NULL",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| format!("Failed to get playlist: {}", e))?;

    let (local_uuid, account_id, is_smart) =
        target.ok_or_else(|| format!("Playlist {} not found", id))?;
    let is_local = local_uuid.is_some() || account_id.is_none() || is_smart != 0;

    // Las pistas dejan de existir en ambos casos: el contenido se va con la
    // playlist, sea física o tombstone.
    sqlx::query("DELETE FROM playlist_tracks WHERE playlist_id = ?")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Failed to delete playlist tracks: {}", e))?;

    if is_local {
        sqlx::query("DELETE FROM playlist_sources WHERE playlist_id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("Failed to delete playlist sources: {}", e))?;

        let res = sqlx::query("DELETE FROM playlists WHERE id = ? AND deleted_at IS NULL")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("Failed to delete playlist: {}", e))?;

        if res.rows_affected() == 0 {
            return Err(format!("Playlist {} not found", id));
        }
    } else {
        let res = sqlx::query(
            "UPDATE playlists SET deleted_at = CURRENT_TIMESTAMP, updated_at = CURRENT_TIMESTAMP, track_count = 0 WHERE id = ? AND deleted_at IS NULL",
        )
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Failed to tombstone playlist: {}", e))?;

        if res.rows_affected() == 0 {
            return Err(format!("Playlist {} not found", id));
        }
    }

    crate::services::playlist_canonical::canonicalize_playlist_in_conn(&mut tx, id).await?;

    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit delete: {}", e))?;

    Ok(())
}

/// Remove specific tracks from a playlist and compact positions
///
/// PL02 (#155, #367): cada entrada del payload es UNA ocurrencia concreta
/// `(track_id, position)`. Se borra esa fila, no «la ocurrencia de menor
/// posición» de la pista: con repeticiones, la fila que el usuario clicó es la
/// que desaparece. Si la posición ya no existe o apunta a otra pista, la
/// entrada no borra nada y el recuento devuelto lo refleja.
#[tauri::command]
pub async fn remove_from_playlist(
    state: State<'_, AppState>,
    playlist_id: i64,
    occurrences: Vec<PlaylistTrackOccurrence>,
) -> Result<usize, String> {
    remove_from_playlist_core(&state.db, playlist_id, &occurrences).await
}

/// Núcleo testeable de `remove_from_playlist`: quita exactamente las
/// ocurrencias indicadas por `(playlist_id, position)` —comprobando también el
/// `track_id`— y deja las posiciones contiguas 0..n-1 y `track_count` al día en
/// la MISMA transacción (si la recompactación fallara, el borrado no se
/// confirma).
pub async fn remove_from_playlist_core(
    db: &sqlx::SqlitePool,
    playlist_id: i64,
    occurrences: &[PlaylistTrackOccurrence],
) -> Result<usize, String> {
    if occurrences.is_empty() {
        return Ok(0);
    }

    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| format!("Failed to start transaction: {}", e))?;

    let mut removed = 0usize;
    for occurrence in occurrences {
        let res = sqlx::query(
            "DELETE FROM playlist_tracks WHERE playlist_id = ? AND position = ? AND track_id = ?",
        )
        .bind(playlist_id)
        .bind(occurrence.position)
        .bind(occurrence.track_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| {
            format!(
                "Failed to remove track {} at position {}: {}",
                occurrence.track_id, occurrence.position, e
            )
        })?;

        removed += res.rows_affected() as usize;
    }

    recompact_playlist_tracks_in_conn(&mut tx, playlist_id).await?;
    crate::services::playlist_canonical::mark_playlist_source_expansion_incomplete_in_conn(
        &mut tx,
        playlist_id,
    )
    .await?;

    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit track removal: {}", e))?;

    if let Err(error) =
        crate::services::playlist_push::enqueue_after_local_save(db, playlist_id, None).await
    {
        tracing::warn!(
            playlist_id,
            %error,
            "no se pudo encolar el push tras quitar pistas"
        );
    }

    Ok(removed)
}

/// TASK-107: Sanitization result statistics for playlists
///
/// PL00 (#153): las playlists admiten la misma pista repetida, así que la
/// sanitización ya no purga duplicados. `duplicate_tracks_purged` se conserva
/// por compatibilidad del contrato IPC y siempre vale 0.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistSanitizationStats {
    pub duplicate_tracks_purged: usize,
    pub playlists_recompacted: usize,
    pub track_counts_updated: usize,
    pub playlist_names_disambiguated: usize,
}

/// TASK-107 / PL00: Transactionally sanitizes a single playlist:
/// 1. Recompactar position secuencialmente 0..n-1 usando técnica segura contra colisiones transitorias UNIQUE (staging negativo).
/// 2. Sincronizar playlists.track_count = (SELECT COUNT(*) FROM playlist_tracks pt WHERE pt.playlist_id = playlists.id).
///
/// PL00 (#153): las playlists admiten la misma pista repetida, así que la
/// sanitización ya NO purga duplicados; conserva todas las ocurrencias y solo
/// recompacta posiciones. Devuelve el número de filas que quedaron tras la
/// recompactación (0 en una playlist vacía).
pub async fn sanitize_single_playlist(
    pool: &sqlx::SqlitePool,
    playlist_id: i64,
) -> Result<usize, String> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.map_err(|e| {
        format!(
            "Failed to begin transaction for playlist sanitization: {}",
            e
        )
    })?;

    let remaining = recompact_playlist_tracks_in_conn(&mut tx, playlist_id).await?;
    crate::services::playlist_canonical::canonicalize_playlist_in_conn(&mut tx, playlist_id)
        .await?;

    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit playlist sanitization: {}", e))?;

    Ok(remaining)
}

/// Recompacta las pistas de UNA playlist dentro de una conexión/transacción ya
/// abierta: posiciones contiguas 0..n-1 en el orden actual, y
/// `playlists.track_count` = número de OCURRENCIAS.
///
/// PL08 (#161): el modelo canónico fija posiciones base 0 (ADR-0012, decisión
/// 2). Es el punto compartido de recompactación (quitar, sanear, alta, pull);
/// el reorden aplica su propia secuencia 0..n-1. El staging negativo evita
/// colisiones transitorias con `UNIQUE(playlist_id, position)` mientras se
/// reasigna.
pub async fn recompact_playlist_tracks_in_conn(
    conn: &mut sqlx::SqliteConnection,
    playlist_id: i64,
) -> Result<usize, String> {
    // 1. Fetch tracks ordered by current position ASC, and added_at ASC, id ASC as tie-breakers
    let remaining: Vec<(i64,)> = sqlx::query_as(
        "SELECT id FROM playlist_tracks WHERE playlist_id = ? ORDER BY position ASC, added_at ASC, id ASC",
    )
    .bind(playlist_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(|e| format!("Failed to fetch playlist tracks for recompact: {}", e))?;

    // 2. Stage existing positions to unique negative values to avoid UNIQUE(playlist_id, position) collisions
    sqlx::query("UPDATE playlist_tracks SET position = -(id + 1) WHERE playlist_id = ?")
        .bind(playlist_id)
        .execute(&mut *conn)
        .await
        .map_err(|e| format!("Failed to stage playlist track positions: {}", e))?;

    // 3. Sequentially assign 0-indexed positions (0, 1, 2... N-1)
    for (idx, (row_id,)) in remaining.iter().enumerate() {
        let canonical_pos = idx as i64;
        sqlx::query("UPDATE playlist_tracks SET position = ? WHERE id = ?")
            .bind(canonical_pos)
            .bind(row_id)
            .execute(&mut *conn)
            .await
            .map_err(|e| format!("Failed to reassign playlist track position: {}", e))?;
    }

    // 4. Atomically update track_count in playlists table to match exact COUNT(*)
    sqlx::query(
        "UPDATE playlists SET track_count = (SELECT COUNT(*) FROM playlist_tracks WHERE playlist_id = ?) WHERE id = ?",
    )
    .bind(playlist_id)
    .bind(playlist_id)
    .execute(&mut *conn)
    .await
    .map_err(|e| format!("Failed to update playlists.track_count: {}", e))?;

    Ok(remaining.len())
}

/// Aud23: recalcula `playlists.track_count` para las playlists cuyo contador o
/// cuyas posiciones dejaron de cuadrar, sin tocar las que ya están bien.
///
/// `playlist_tracks.track_id` es `ON DELETE CASCADE` (migración 0064), así que
/// borrar una pista de la biblioteca borra en cascada su fila de
/// `playlist_tracks`… pero SQLite no dispara ningún trigger sobre `playlists`
/// y el contador que la UI lee en `get_playlists` (`p.track_count`) se queda
/// congelado. La cascada además deja huecos en `position` (1, 3, 4…), que es
/// la otra mitad del mismo defecto: por eso delega en `sanitize_single_playlist`,
/// que recompacta 0..n-1 y sincroniza el contador en una transacción.
///
/// Devuelve cuántas playlists corrigió.
pub async fn reconcile_playlist_track_counts(pool: &sqlx::SqlitePool) -> Result<usize, String> {
    let stale: Vec<(i64,)> = sqlx::query_as(
        r#"
        SELECT p.id
        FROM playlists p
        LEFT JOIN playlist_tracks pt ON pt.playlist_id = p.id
        GROUP BY p.id
        HAVING p.track_count != COUNT(pt.id)
            OR COALESCE(MAX(pt.position), -1) != COUNT(pt.id) - 1
            OR COALESCE(MIN(pt.position), 0) != 0
        "#,
    )
    .fetch_all(pool)
    .await
    .map_err(|e| format!("Failed to list playlists with a stale track_count: {}", e))?;

    let mut reconciled = 0usize;
    for (playlist_id,) in stale {
        sanitize_single_playlist(pool, playlist_id).await?;
        reconciled += 1;
    }

    Ok(reconciled)
}

/// PL08 (#161): Recompact playlist positions to be strictly 0-indexed, sequential, and gap-free (0, 1, 2... N-1).
/// Atomically purges duplicate tracks within the playlist, recompacts positions, and reconciles `playlists.track_count`.
pub async fn recompact_playlist_positions(
    pool: &sqlx::SqlitePool,
    playlist_id: i64,
) -> Result<(), String> {
    sanitize_single_playlist(pool, playlist_id)
        .await
        .map(|_| ())
}

/// TASK-107: Transactionally sanitizes all playlists across the library:
/// 1. Recompactar position a secuencia contigua 0..n-1 sin huecos para todas las playlists.
/// 2. Sincronizar playlists.track_count con el conteo real en playlist_tracks.
/// 3. Desambiguar colisiones de nombres de playlists bajo la misma cuenta (account_id, LOWER(TRIM(name))).
///
/// PL00: ya no purga duplicados (las repeticiones del mismo track son legales).
pub async fn sanitize_playlists_in_pool(
    pool: &sqlx::SqlitePool,
) -> Result<PlaylistSanitizationStats, String> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.map_err(|e| {
        format!(
            "Failed to begin transaction for global playlist sanitization: {}",
            e
        )
    })?;

    let duplicate_tracks_purged: usize = 0;

    // 1. Recompactar position a secuencia contigua 0..n-1 sin huecos
    // 1a. Crear staging temporal con nueva posición 0-indexed
    sqlx::query("DROP TABLE IF EXISTS _playlist_tracks_recompact")
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Failed to drop temp table: {}", e))?;

    sqlx::query(
        r#"
        CREATE TEMP TABLE _playlist_tracks_recompact (
            id INTEGER PRIMARY KEY,
            new_pos INTEGER NOT NULL
        )
        "#,
    )
    .execute(&mut *tx)
    .await
    .map_err(|e| format!("Failed to create temp recompact table: {}", e))?;

    sqlx::query(
        r#"
        INSERT INTO _playlist_tracks_recompact (id, new_pos)
        SELECT
            id,
            ROW_NUMBER() OVER (
                PARTITION BY playlist_id
                ORDER BY position ASC, added_at ASC, id ASC
            ) - 1
        FROM playlist_tracks
        "#,
    )
    .execute(&mut *tx)
    .await
    .map_err(|e| format!("Failed to populate temp recompact table: {}", e))?;

    // 1b. Staging negativo de todas las posiciones para evitar colisiones UNIQUE(playlist_id, position)
    sqlx::query("UPDATE playlist_tracks SET position = -(id + 1)")
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Failed to stage playlist positions to negative: {}", e))?;

    // 1c. Aplicar nuevas posiciones 0-indexed desde la tabla staging
    sqlx::query(
        r#"
        UPDATE playlist_tracks
        SET position = (
            SELECT r.new_pos
            FROM _playlist_tracks_recompact r
            WHERE r.id = playlist_tracks.id
        )
        "#,
    )
    .execute(&mut *tx)
    .await
    .map_err(|e| format!("Failed to update recompacted positions: {}", e))?;

    sqlx::query("DROP TABLE IF EXISTS _playlist_tracks_recompact")
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Failed to drop temp recompact table: {}", e))?;

    // 2. Sincronizar track_count de todas las playlists
    let count_res = sqlx::query(
        r#"
        UPDATE playlists
        SET track_count = (
            SELECT COUNT(*)
            FROM playlist_tracks
            WHERE playlist_tracks.playlist_id = playlists.id
        )
        "#,
    )
    .execute(&mut *tx)
    .await
    .map_err(|e| format!("Failed to update playlists track_count: {}", e))?;

    let track_counts_updated = count_res.rows_affected() as usize;

    // 3. Recalcular canónicas SIN certificar expansiones: solo una ruta que
    // recorrió todas las páginas del proveedor puede marcar `expansion_complete`.
    // La sanitización local debe conservar NULL/0 y no fusionar datos a medias.
    let canonicalization =
        crate::services::playlist_canonical::canonicalize_playlists_in_conn(&mut tx).await?;
    tracing::info!(
        canonicals = canonicalization.canonicals,
        merged = canonicalization.merged_canonicals,
        incomplete = canonicalization.incomplete_playlists,
        "playlist canonicalization completed"
    );

    // 4. Desambiguar nombres bajo la misma cuenta, pero NO separar dos copias
    // que ya comparten canónica. El contenido distinto sí recibe sufijo.
    // PL01 (#154): los tombstones no participan.
    let dup_name_groups: Vec<(i64, String, i64)> = sqlx::query_as(
        r#"
        SELECT account_id, LOWER(TRIM(name)) as norm_name, COUNT(*) as cnt
        FROM playlists
        WHERE deleted_at IS NULL
        GROUP BY account_id, LOWER(TRIM(name))
        HAVING cnt > 1
        ORDER BY account_id, norm_name
        "#,
    )
    .fetch_all(&mut *tx)
    .await
    .map_err(|e| format!("Failed to query duplicate playlist names: {}", e))?;

    let mut playlist_names_disambiguated = 0usize;

    for (acc_id, norm_name, _) in dup_name_groups {
        let pls: Vec<(i64, String, Option<i64>)> = sqlx::query_as(
            r#"
            SELECT p.id, p.name, m.canonical_id
            FROM playlists p
            LEFT JOIN playlist_canonical_members m ON m.playlist_id = p.id
            WHERE p.account_id = ? AND LOWER(TRIM(p.name)) = ? AND p.deleted_at IS NULL
            ORDER BY p.id ASC
            "#,
        )
        .bind(acc_id)
        .bind(&norm_name)
        .fetch_all(&mut *tx)
        .await
        .map_err(|e| format!("Failed to fetch playlists for group '{}': {}", norm_name, e))?;

        let existing_names: Vec<(String,)> = sqlx::query_as(
            "SELECT LOWER(TRIM(name)) FROM playlists WHERE account_id = ? AND deleted_at IS NULL",
        )
        .bind(acc_id)
        .fetch_all(&mut *tx)
        .await
        .map_err(|e| {
            format!(
                "Failed to fetch existing playlist names for account {}: {}",
                acc_id, e
            )
        })?;

        let mut existing_set: std::collections::HashSet<String> =
            existing_names.into_iter().map(|(n,)| n).collect();
        let mut group_indexes: std::collections::HashMap<i64, usize> =
            std::collections::HashMap::new();
        let mut groups: Vec<Vec<(i64, String)>> = Vec::new();
        for (pid, orig_name, canonical_id) in pls {
            // Sin canónica, cada playlist es su propia identidad: conserva el
            // comportamiento histórico de desambiguar por fila.
            let identity = canonical_id.unwrap_or(-pid);
            let group_index = match group_indexes.get(&identity) {
                Some(index) => *index,
                None => {
                    let index = groups.len();
                    groups.push(Vec::new());
                    group_indexes.insert(identity, index);
                    index
                }
            };
            groups[group_index].push((pid, orig_name));
        }

        let mut suffix = 2i64;
        for (group_index, members) in groups.into_iter().enumerate() {
            if group_index == 0 {
                continue;
            }
            let new_name = loop {
                let candidate = format!("{} ({})", members[0].1.trim(), suffix);
                suffix += 1;
                if !existing_set.contains(&candidate.trim().to_lowercase()) {
                    break candidate;
                }
            };
            existing_set.insert(new_name.trim().to_lowercase());

            // Todas las copias exactas reciben el mismo nombre; renombrar solo
            // una las separaría de su grupo canónico al recalcular la huella.
            for (pid, _) in members {
                sqlx::query(
                    "UPDATE playlists SET name = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?",
                )
                .bind(&new_name)
                .bind(pid)
                .execute(&mut *tx)
                .await
                .map_err(|e| {
                    format!(
                        "Failed to update disambiguated playlist name for id {}: {}",
                        pid, e
                    )
                })?;

                crate::services::playlist_canonical::canonicalize_playlist_in_conn(&mut tx, pid)
                    .await?;
                playlist_names_disambiguated += 1;
            }
        }
    }

    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit global playlist sanitization: {}", e))?;

    let pls_with_tracks: (i64,) =
        sqlx::query_as("SELECT COUNT(DISTINCT playlist_id) FROM playlist_tracks")
            .fetch_one(pool)
            .await
            .unwrap_or((0,));

    Ok(PlaylistSanitizationStats {
        duplicate_tracks_purged,
        playlists_recompacted: pls_with_tracks.0 as usize,
        track_counts_updated,
        playlist_names_disambiguated,
    })
}

/// Tauri command to sanitize all playlists across the library (TASK-107).
#[tauri::command]
pub async fn sanitize_playlists(
    state: State<'_, AppState>,
) -> Result<PlaylistSanitizationStats, String> {
    sanitize_playlists_in_pool(&state.db).await
}

/// Reorder tracks in a playlist given target positions
///
/// PL02 (#155, #367): el payload es el orden COMPLETO deseado, con una entrada
/// por ocurrencia (no por pista). Con la misma pista repetida, la k-ésima
/// entrada de esa pista en el payload mueve la k-ésima ocurrencia en el orden
/// actual; así dos repeticiones nunca se pisan ni se pierde el destino pedido.
/// Un payload parcial o con posiciones repetidas se rechaza: mover una pista
/// suelta no deja el resto «al final» por accidente.
#[tauri::command]
pub async fn reorder_playlist_tracks(
    state: State<'_, AppState>,
    playlist_id: i64,
    positions: Vec<PlaylistTrackPosition>,
) -> Result<(), String> {
    reorder_playlist_tracks_core(&state.db, playlist_id, &positions).await
}

/// Núcleo testeable de `reorder_playlist_tracks`.
///
/// Contrato único: el payload enumera TODAS las ocurrencias actuales de la
/// playlist y `new_position` es su destino 0..n-1. Cada entrada se mapea a una
/// fila concreta de `playlist_tracks` (no a un `track_id`, que puede repetirse)
/// y la base queda en la secuencia contigua 0..n-1 con `track_count` igual al
/// número de ocurrencias. Un payload incompleto, con pistas de más o con
/// `new_position` duplicada/fuera de rango no toca nada y devuelve error.
pub async fn reorder_playlist_tracks_core(
    db: &sqlx::SqlitePool,
    playlist_id: i64,
    positions: &[PlaylistTrackPosition],
) -> Result<(), String> {
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| format!("Failed to start transaction: {}", e))?;

    // Fila y pista de cada ocurrencia, en el orden actual de la playlist.
    let rows: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT id, track_id FROM playlist_tracks WHERE playlist_id = ? ORDER BY position ASC, id ASC",
    )
    .bind(playlist_id)
    .fetch_all(&mut *tx)
    .await
    .map_err(|e| format!("Failed to read playlist occurrences: {}", e))?;

    // El contrato es el orden completo: tantas entradas como ocurrencias y la
    // misma multiplicidad por pista. Rechazar el parcial evita el efecto
    // engañoso de mandar lo no mencionado al final.
    let mut current_counts: std::collections::HashMap<i64, usize> =
        std::collections::HashMap::new();
    for (_, track_id) in &rows {
        *current_counts.entry(*track_id).or_default() += 1;
    }
    let mut payload_counts: std::collections::HashMap<i64, usize> =
        std::collections::HashMap::new();
    for item in positions {
        *payload_counts.entry(item.track_id).or_default() += 1;
    }
    if payload_counts != current_counts {
        return Err(format!(
            "Reorder payload must contain exactly one entry per occurrence: playlist {} has {} occurrences, payload has {}",
            playlist_id,
            rows.len(),
            positions.len()
        ));
    }

    // `new_position` es el destino 0..n-1, no solo una clave de orden: debe ser
    // único y cubrir exactamente el rango.
    let total = rows.len() as i64;
    let mut seen_positions: std::collections::HashSet<i64> = std::collections::HashSet::new();
    for item in positions {
        if item.new_position < 0 || item.new_position >= total {
            return Err(format!(
                "new_position {} is out of range 0..{} for playlist {}",
                item.new_position,
                total - 1,
                playlist_id
            ));
        }
        if !seen_positions.insert(item.new_position) {
            return Err(format!(
                "new_position {} is duplicated in reorder payload for playlist {}",
                item.new_position, playlist_id
            ));
        }
    }

    // Ocurrencias pendientes por pista, en orden de playlist: pop_front consume
    // la repetición siguiente de esa pista.
    let mut pending: std::collections::HashMap<i64, std::collections::VecDeque<i64>> =
        std::collections::HashMap::new();
    for (row_id, track_id) in &rows {
        pending.entry(*track_id).or_default().push_back(*row_id);
    }

    let mut wanted: Vec<&PlaylistTrackPosition> = positions.iter().collect();
    wanted.sort_by_key(|item| item.new_position);

    let mut desired: Vec<i64> = Vec::with_capacity(rows.len());
    for item in wanted {
        let row_id = pending
            .get_mut(&item.track_id)
            .and_then(|queue| queue.pop_front())
            .ok_or_else(|| {
                format!(
                    "Track {} has no remaining occurrence in playlist {}",
                    item.track_id, playlist_id
                )
            })?;
        desired.push(row_id);
    }

    // Staging negativo → asignación canónica 0..n-1 en una sola pasada.
    sqlx::query("UPDATE playlist_tracks SET position = -(id + 1) WHERE playlist_id = ?")
        .bind(playlist_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Failed to stage playlist reordering: {}", e))?;

    for (index, row_id) in desired.iter().enumerate() {
        sqlx::query("UPDATE playlist_tracks SET position = ? WHERE id = ?")
            .bind(index as i64)
            .bind(row_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("Failed to assign playlist position: {}", e))?;
    }

    sqlx::query(
        "UPDATE playlists SET track_count = (SELECT COUNT(*) FROM playlist_tracks WHERE playlist_id = ?), updated_at = CURRENT_TIMESTAMP WHERE id = ?",
    )
    .bind(playlist_id)
    .bind(playlist_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| format!("Failed to update playlist track count: {}", e))?;

    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit reordering: {}", e))?;

    if let Err(error) =
        crate::services::playlist_push::enqueue_after_local_save(db, playlist_id, None).await
    {
        tracing::warn!(
            playlist_id,
            %error,
            "no se pudo encolar el push tras reordenar"
        );
    }

    Ok(())
}

/// Move a single playlist track occurrence from `from_position` to `to_position`
/// without requiring the frontend to load every playlist page.
#[tauri::command]
pub async fn move_playlist_track(
    state: State<'_, AppState>,
    playlist_id: i64,
    from_position: i64,
    to_position: i64,
) -> Result<(), String> {
    move_playlist_track_core(&state.db, playlist_id, from_position, to_position).await
}

/// Testable core for `move_playlist_track`.
///
/// Updates only the affected `playlist_tracks.position` range inside a single
/// `BEGIN IMMEDIATE` transaction while preserving duplicate track occurrences
/// and contiguous `0..n-1` positions.
pub async fn move_playlist_track_core(
    db: &sqlx::SqlitePool,
    playlist_id: i64,
    from_position: i64,
    to_position: i64,
) -> Result<(), String> {
    if from_position < 0 || to_position < 0 {
        return Err(format!(
            "Positions ({}, {}) must be non-negative for playlist {}",
            from_position, to_position, playlist_id
        ));
    }

    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| format!("Failed to start transaction: {}", e))?;

    let (total, min_position, max_position): (i64, i64, i64) = sqlx::query_as(
        "SELECT COUNT(*), COALESCE(MIN(position), 0), COALESCE(MAX(position), 0) \
         FROM playlist_tracks WHERE playlist_id = ?",
    )
    .bind(playlist_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| format!("Failed to count playlist occurrences: {}", e))?;

    // Catalog repair and cascading deletes can leave holes in `position`. The
    // caller sends stored positions, so map them to ordinals and close the holes
    // before shifting.
    let (mut from_position, mut to_position) = (from_position, to_position);
    if total > 0 && (min_position != 0 || max_position != total - 1) {
        for position in [&mut from_position, &mut to_position] {
            let (before, at): (i64, i64) = sqlx::query_as(
                "SELECT COALESCE(SUM(position < ?1), 0), COALESCE(SUM(position = ?1), 0) \
                 FROM playlist_tracks WHERE playlist_id = ?2",
            )
            .bind(*position)
            .bind(playlist_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(|e| format!("Failed to resolve playlist position: {}", e))?;
            if at == 0 {
                return Err(format!(
                    "No track occurrence at position {} in playlist {}",
                    position, playlist_id
                ));
            }
            *position = before;
        }

        sqlx::query(
            "UPDATE playlist_tracks SET position = -ranked.ordinal \
             FROM (SELECT id, ROW_NUMBER() OVER (ORDER BY position, id) AS ordinal \
                   FROM playlist_tracks WHERE playlist_id = ?) AS ranked \
             WHERE playlist_tracks.id = ranked.id",
        )
        .bind(playlist_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Failed to stage position compaction: {}", e))?;
        sqlx::query("UPDATE playlist_tracks SET position = -position - 1 WHERE playlist_id = ?")
            .bind(playlist_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("Failed to apply position compaction: {}", e))?;
    }

    if total == 0 || from_position >= total || to_position >= total {
        return Err(format!(
            "Move ({} -> {}) is out of range 0..{} for playlist {}",
            from_position,
            to_position,
            total - 1,
            playlist_id
        ));
    }

    if from_position == to_position {
        tx.commit()
            .await
            .map_err(|e| format!("Failed to commit no-op move: {}", e))?;
        return Ok(());
    }

    let moved_row_id: Option<(i64,)> = sqlx::query_as(
        "SELECT id FROM playlist_tracks WHERE playlist_id = ? AND position = ? ORDER BY id ASC LIMIT 1",
    )
    .bind(playlist_id)
    .bind(from_position)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| format!("Failed to locate playlist occurrence at {}: {}", from_position, e))?;

    let moved_row_id = moved_row_id.map(|r| r.0).ok_or_else(|| {
        format!(
            "No track occurrence at position {} in playlist {}",
            from_position, playlist_id
        )
    })?;

    // Park the moved occurrence at -1 so shifted rows can stage at <= -2 without
    // colliding with any UNIQUE(playlist_id, position) constraint.
    sqlx::query("UPDATE playlist_tracks SET position = -1 WHERE id = ?")
        .bind(moved_row_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Failed to park moved playlist occurrence: {}", e))?;

    if to_position < from_position {
        // Shift [to_position, from_position - 1] up by +1.
        sqlx::query(
            "UPDATE playlist_tracks SET position = -(position + 2) \
             WHERE playlist_id = ? AND position >= ? AND position < ?",
        )
        .bind(playlist_id)
        .bind(to_position)
        .bind(from_position)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Failed to stage upward shift: {}", e))?;

        sqlx::query(
            "UPDATE playlist_tracks SET position = (-position) - 1 \
             WHERE playlist_id = ? AND position <= -2",
        )
        .bind(playlist_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Failed to apply upward shift: {}", e))?;
    } else {
        // Shift [from_position + 1, to_position] down by -1.
        sqlx::query(
            "UPDATE playlist_tracks SET position = -(position + 2) \
             WHERE playlist_id = ? AND position > ? AND position <= ?",
        )
        .bind(playlist_id)
        .bind(from_position)
        .bind(to_position)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Failed to stage downward shift: {}", e))?;

        sqlx::query(
            "UPDATE playlist_tracks SET position = (-position) - 3 \
             WHERE playlist_id = ? AND position <= -2",
        )
        .bind(playlist_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Failed to apply downward shift: {}", e))?;
    }

    sqlx::query("UPDATE playlist_tracks SET position = ? WHERE id = ?")
        .bind(to_position)
        .bind(moved_row_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Failed to place moved playlist occurrence: {}", e))?;

    sqlx::query("UPDATE playlists SET updated_at = CURRENT_TIMESTAMP WHERE id = ?")
        .bind(playlist_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Failed to update playlist timestamp: {}", e))?;

    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit playlist move: {}", e))?;

    if let Err(error) =
        crate::services::playlist_push::enqueue_after_local_save(db, playlist_id, None).await
    {
        tracing::warn!(
            playlist_id,
            %error,
            "no se pudo encolar el push tras mover pista"
        );
    }

    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClonePlaylistResult {
    pub playlist_id: i64,
    pub name: String,
    pub track_count: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergePlaylistsMode {
    Append,
    Join,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergePlaylistsResult {
    pub playlist_id: i64,
    pub name: String,
    pub track_count: usize,
    pub added_count: usize,
    pub duplicates_skipped: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SplitPlaylistMode {
    ByTrackCount,
    ByPartCount,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SplitPlaylistPart {
    pub playlist_id: i64,
    pub name: String,
    pub track_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SplitPlaylistResult {
    pub parts: Vec<SplitPlaylistPart>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaylistSortBy {
    Title,
    Artist,
    Album,
    AddedAt,
    Duration,
    Shuffle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaylistSortDirection {
    Asc,
    Desc,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SortPlaylistTracksResult {
    pub playlist_id: i64,
    pub track_count: usize,
    pub previous_order: Vec<PlaylistTrackPosition>,
}

struct LivePlaylistRow {
    name: String,
    description: Option<String>,
    is_public: i64,
    is_smart: i64,
    image_url: Option<String>,
}

async fn fetch_live_playlist_in_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    playlist_id: i64,
) -> Result<LivePlaylistRow, String> {
    let row: Option<(String, Option<String>, i64, i64, Option<String>)> = sqlx::query_as(
        "SELECT name, description, COALESCE(is_public, 0), COALESCE(is_smart, 0), image_url \
         FROM playlists WHERE id = ? AND deleted_at IS NULL",
    )
    .bind(playlist_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|e| format!("Failed to read playlist {}: {}", playlist_id, e))?;

    let (name, description, is_public, is_smart, image_url) =
        row.ok_or_else(|| format!("Playlist {} not found or has been deleted", playlist_id))?;

    Ok(LivePlaylistRow {
        name,
        description,
        is_public,
        is_smart,
        image_url,
    })
}

async fn insert_local_playlist_in_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    name: &str,
    description: Option<&str>,
    is_public: i64,
    image_url: Option<&str>,
    track_count: i64,
) -> Result<i64, String> {
    let local_uuid = uuid::Uuid::new_v4().to_string();
    let service_playlist_id = format!("local_{}", local_uuid);
    sqlx::query_scalar(
        r#"INSERT INTO playlists (
               account_id,
               service_playlist_id,
               local_uuid,
               name,
               description,
               track_count,
               is_public,
               image_url
           )
           VALUES (NULL, ?, ?, ?, ?, ?, ?, ?)
           RETURNING id"#,
    )
    .bind(&service_playlist_id)
    .bind(&local_uuid)
    .bind(name)
    .bind(description)
    .bind(track_count)
    .bind(is_public)
    .bind(image_url)
    .fetch_one(&mut **tx)
    .await
    .map_err(|e| format!("Failed to create local playlist '{}': {}", name, e))
}

/// Clone a playlist into a new local playlist, preserving track order and duplicates.
#[tauri::command]
pub async fn clone_playlist(
    state: State<'_, AppState>,
    playlist_id: i64,
    new_name: Option<String>,
) -> Result<ClonePlaylistResult, String> {
    clone_playlist_core(&state.db, playlist_id, new_name).await
}

/// Testable core for `clone_playlist`.
pub async fn clone_playlist_core(
    db: &sqlx::SqlitePool,
    playlist_id: i64,
    new_name: Option<String>,
) -> Result<ClonePlaylistResult, String> {
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| format!("Failed to start transaction: {}", e))?;

    let source = fetch_live_playlist_in_tx(&mut tx, playlist_id).await?;
    let target_name = new_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            format!(
                "{} (Copy)",
                syncify_core_domain::playlist_display_name(Some(source.name.trim()))
            )
        });

    let rows: Vec<(i64, Option<String>)> = sqlx::query_as(
        "SELECT track_id, added_at FROM playlist_tracks WHERE playlist_id = ? ORDER BY position ASC, id ASC",
    )
    .bind(playlist_id)
    .fetch_all(&mut *tx)
    .await
    .map_err(|e| format!("Failed to read source playlist tracks: {}", e))?;

    let new_id = insert_local_playlist_in_tx(
        &mut tx,
        &target_name,
        source.description.as_deref(),
        source.is_public,
        source.image_url.as_deref(),
        rows.len() as i64,
    )
    .await?;

    for (index, (track_id, added_at)) in rows.iter().enumerate() {
        sqlx::query(
            "INSERT INTO playlist_tracks (playlist_id, track_id, position, added_at) \
             VALUES (?, ?, ?, ?)",
        )
        .bind(new_id)
        .bind(track_id)
        .bind(index as i64)
        .bind(added_at)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Failed to copy playlist track: {}", e))?;
    }

    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit playlist clone: {}", e))?;

    Ok(ClonePlaylistResult {
        playlist_id: new_id,
        name: target_name,
        track_count: rows.len(),
    })
}

/// Merge multiple playlists by appending into an existing playlist or joining into a new one.
#[tauri::command]
pub async fn merge_playlists(
    state: State<'_, AppState>,
    mode: MergePlaylistsMode,
    source_playlist_ids: Vec<i64>,
    target_playlist_id: Option<i64>,
    new_name: Option<String>,
    deduplicate: Option<bool>,
) -> Result<MergePlaylistsResult, String> {
    merge_playlists_core(
        &state.db,
        mode,
        &source_playlist_ids,
        target_playlist_id,
        new_name,
        deduplicate.unwrap_or(false),
    )
    .await
}

/// Testable core for `merge_playlists`.
pub async fn merge_playlists_core(
    db: &sqlx::SqlitePool,
    mode: MergePlaylistsMode,
    source_playlist_ids: &[i64],
    target_playlist_id: Option<i64>,
    new_name: Option<String>,
    deduplicate: bool,
) -> Result<MergePlaylistsResult, String> {
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| format!("Failed to start transaction: {}", e))?;

    let mut unique_sources: Vec<i64> = Vec::new();
    let mut seen_source_ids: std::collections::HashSet<i64> = std::collections::HashSet::new();
    for &sid in source_playlist_ids {
        if seen_source_ids.insert(sid) {
            unique_sources.push(sid);
        }
    }

    match mode {
        MergePlaylistsMode::Append => {
            let target_id = target_playlist_id
                .ok_or_else(|| "target_playlist_id is required for append merge".to_string())?;
            let target = fetch_live_playlist_in_tx(&mut tx, target_id).await?;
            if target.is_smart != 0 {
                return Err(format!(
                    "Cannot append tracks into smart playlist {}",
                    target_id
                ));
            }

            let sources: Vec<i64> = unique_sources
                .into_iter()
                .filter(|&sid| sid != target_id)
                .collect();
            if sources.is_empty() {
                return Err("Select at least one other source playlist to append".to_string());
            }

            let mut incoming: Vec<(i64, Option<String>)> = Vec::new();
            for sid in &sources {
                let _ = fetch_live_playlist_in_tx(&mut tx, *sid).await?;
                let rows: Vec<(i64, Option<String>)> = sqlx::query_as(
                    "SELECT track_id, added_at FROM playlist_tracks WHERE playlist_id = ? ORDER BY position ASC, id ASC",
                )
                .bind(sid)
                .fetch_all(&mut *tx)
                .await
                .map_err(|e| format!("Failed to read source playlist {} tracks: {}", sid, e))?;
                incoming.extend(rows);
            }

            let existing_rows: Vec<(i64, i64)> = sqlx::query_as(
                "SELECT track_id, position FROM playlist_tracks WHERE playlist_id = ? ORDER BY position ASC, id ASC",
            )
            .bind(target_id)
            .fetch_all(&mut *tx)
            .await
            .map_err(|e| format!("Failed to read target playlist tracks: {}", e))?;

            let mut seen_tracks: std::collections::HashSet<i64> = existing_rows
                .iter()
                .map(|(track_id, _)| *track_id)
                .collect();
            let mut next_position = existing_rows
                .iter()
                .map(|(_, pos)| *pos)
                .max()
                .map(|max_pos| max_pos + 1)
                .unwrap_or(0);

            let mut added_count: usize = 0;
            let mut duplicates_skipped: usize = 0;

            for (track_id, added_at) in incoming {
                if deduplicate && !seen_tracks.insert(track_id) {
                    duplicates_skipped += 1;
                    continue;
                }
                sqlx::query(
                    "INSERT INTO playlist_tracks (playlist_id, track_id, position, added_at) \
                     VALUES (?, ?, ?, ?)",
                )
                .bind(target_id)
                .bind(track_id)
                .bind(next_position)
                .bind(added_at)
                .execute(&mut *tx)
                .await
                .map_err(|e| format!("Failed to append track to playlist {}: {}", target_id, e))?;
                next_position += 1;
                added_count += 1;
            }

            let total_count = existing_rows.len() + added_count;
            sqlx::query(
                "UPDATE playlists SET track_count = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?",
            )
            .bind(total_count as i64)
            .bind(target_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("Failed to update merged playlist track count: {}", e))?;

            tx.commit()
                .await
                .map_err(|e| format!("Failed to commit playlist merge: {}", e))?;

            if let Err(error) =
                crate::services::playlist_push::enqueue_after_local_save(db, target_id, None).await
            {
                tracing::warn!(
                    playlist_id = target_id,
                    %error,
                    "no se pudo encolar el push tras fusionar"
                );
            }

            Ok(MergePlaylistsResult {
                playlist_id: target_id,
                name: target.name,
                track_count: total_count,
                added_count,
                duplicates_skipped,
            })
        }
        MergePlaylistsMode::Join => {
            if unique_sources.len() < 2 {
                return Err("Select at least two playlists to join".to_string());
            }

            let mut source_names: Vec<String> = Vec::with_capacity(unique_sources.len());
            let mut combined: Vec<(i64, Option<String>)> = Vec::new();
            for sid in &unique_sources {
                let meta = fetch_live_playlist_in_tx(&mut tx, *sid).await?;
                source_names.push(meta.name);
                let rows: Vec<(i64, Option<String>)> = sqlx::query_as(
                    "SELECT track_id, added_at FROM playlist_tracks WHERE playlist_id = ? ORDER BY position ASC, id ASC",
                )
                .bind(sid)
                .fetch_all(&mut *tx)
                .await
                .map_err(|e| format!("Failed to read source playlist {} tracks: {}", sid, e))?;
                combined.extend(rows);
            }

            let joined_name = new_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| {
                    if source_names.len() == 2 {
                        format!(
                            "{} + {}",
                            syncify_core_domain::playlist_display_name(Some(
                                source_names[0].trim()
                            )),
                            syncify_core_domain::playlist_display_name(Some(
                                source_names[1].trim()
                            ))
                        )
                    } else {
                        "Merged Playlist".to_string()
                    }
                });

            let mut seen_tracks: std::collections::HashSet<i64> = std::collections::HashSet::new();
            let mut to_insert: Vec<(i64, Option<String>)> = Vec::with_capacity(combined.len());
            let mut duplicates_skipped: usize = 0;

            for (track_id, added_at) in combined {
                if deduplicate && !seen_tracks.insert(track_id) {
                    duplicates_skipped += 1;
                    continue;
                }
                to_insert.push((track_id, added_at));
            }

            let new_id = insert_local_playlist_in_tx(
                &mut tx,
                &joined_name,
                None,
                0,
                None,
                to_insert.len() as i64,
            )
            .await?;

            for (index, (track_id, added_at)) in to_insert.iter().enumerate() {
                sqlx::query(
                    "INSERT INTO playlist_tracks (playlist_id, track_id, position, added_at) \
                     VALUES (?, ?, ?, ?)",
                )
                .bind(new_id)
                .bind(track_id)
                .bind(index as i64)
                .bind(added_at)
                .execute(&mut *tx)
                .await
                .map_err(|e| format!("Failed to insert joined playlist track: {}", e))?;
            }

            tx.commit()
                .await
                .map_err(|e| format!("Failed to commit playlist join: {}", e))?;

            Ok(MergePlaylistsResult {
                playlist_id: new_id,
                name: joined_name,
                track_count: to_insert.len(),
                added_count: to_insert.len(),
                duplicates_skipped,
            })
        }
    }
}

/// Split a playlist into multiple new local playlists by track count or part count.
#[tauri::command]
pub async fn split_playlist(
    state: State<'_, AppState>,
    playlist_id: i64,
    mode: SplitPlaylistMode,
    value: usize,
    name_prefix: Option<String>,
) -> Result<SplitPlaylistResult, String> {
    split_playlist_core(&state.db, playlist_id, mode, value, name_prefix).await
}

/// Testable core for `split_playlist`.
pub async fn split_playlist_core(
    db: &sqlx::SqlitePool,
    playlist_id: i64,
    mode: SplitPlaylistMode,
    value: usize,
    name_prefix: Option<String>,
) -> Result<SplitPlaylistResult, String> {
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| format!("Failed to start transaction: {}", e))?;

    let source = fetch_live_playlist_in_tx(&mut tx, playlist_id).await?;
    let rows: Vec<(i64, Option<String>)> = sqlx::query_as(
        "SELECT track_id, added_at FROM playlist_tracks WHERE playlist_id = ? ORDER BY position ASC, id ASC",
    )
    .bind(playlist_id)
    .fetch_all(&mut *tx)
    .await
    .map_err(|e| format!("Failed to read playlist tracks for split: {}", e))?;

    if rows.len() < 2 {
        return Err("Playlist must have at least 2 tracks to split".to_string());
    }

    let chunks: Vec<&[(i64, Option<String>)]> = match mode {
        SplitPlaylistMode::ByPartCount => {
            if value < 2 {
                return Err("Part count must be at least 2".to_string());
            }
            if value > rows.len() {
                return Err(format!(
                    "Part count ({}) cannot exceed track count ({})",
                    value,
                    rows.len()
                ));
            }
            let base = rows.len() / value;
            let remainder = rows.len() % value;
            let mut result = Vec::with_capacity(value);
            let mut cursor = 0;
            for part_idx in 0..value {
                let len = base + usize::from(part_idx < remainder);
                result.push(&rows[cursor..cursor + len]);
                cursor += len;
            }
            result
        }
        SplitPlaylistMode::ByTrackCount => {
            if value == 0 {
                return Err("Tracks per part must be at least 1".to_string());
            }
            let result: Vec<&[(i64, Option<String>)]> = rows.chunks(value).collect();
            if result.len() < 2 {
                return Err(format!(
                    "Tracks per part ({}) must be smaller than the playlist length ({}) to create at least 2 parts",
                    value,
                    rows.len()
                ));
            }
            result
        }
    };

    let prefix = name_prefix
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            syncify_core_domain::playlist_display_name(Some(source.name.trim())).to_string()
        });
    let total_parts = chunks.len();
    let mut parts: Vec<SplitPlaylistPart> = Vec::with_capacity(total_parts);

    for (idx, chunk) in chunks.iter().enumerate() {
        let part_name = format!("{} (Part {}/{})", prefix, idx + 1, total_parts);
        let part_id = insert_local_playlist_in_tx(
            &mut tx,
            &part_name,
            source.description.as_deref(),
            source.is_public,
            source.image_url.as_deref(),
            chunk.len() as i64,
        )
        .await?;

        for (pos, (track_id, added_at)) in chunk.iter().enumerate() {
            sqlx::query(
                "INSERT INTO playlist_tracks (playlist_id, track_id, position, added_at) \
                 VALUES (?, ?, ?, ?)",
            )
            .bind(part_id)
            .bind(track_id)
            .bind(pos as i64)
            .bind(added_at)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("Failed to insert split playlist track: {}", e))?;
        }

        parts.push(SplitPlaylistPart {
            playlist_id: part_id,
            name: part_name,
            track_count: chunk.len(),
        });
    }

    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit playlist split: {}", e))?;

    Ok(SplitPlaylistResult { parts })
}

/// Sort or shuffle tracks in a mutable playlist in place.
#[tauri::command]
pub async fn sort_playlist_tracks(
    state: State<'_, AppState>,
    playlist_id: i64,
    sort_by: PlaylistSortBy,
    direction: Option<PlaylistSortDirection>,
) -> Result<SortPlaylistTracksResult, String> {
    sort_playlist_tracks_core(
        &state.db,
        playlist_id,
        sort_by,
        direction.unwrap_or(PlaylistSortDirection::Asc),
    )
    .await
}

struct SortablePlaylistRow {
    pt_id: i64,
    track_id: i64,
    position: i64,
    added_at: Option<String>,
    title: String,
    artist_name: Option<String>,
    album_name: Option<String>,
    duration_ms: Option<i64>,
}

/// Testable core for `sort_playlist_tracks`.
pub async fn sort_playlist_tracks_core(
    db: &sqlx::SqlitePool,
    playlist_id: i64,
    sort_by: PlaylistSortBy,
    direction: PlaylistSortDirection,
) -> Result<SortPlaylistTracksResult, String> {
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| format!("Failed to start transaction: {}", e))?;

    let playlist = fetch_live_playlist_in_tx(&mut tx, playlist_id).await?;
    if playlist.is_smart != 0 {
        return Err(format!(
            "Cannot sort tracks of smart playlist {}",
            playlist_id
        ));
    }

    let raw_rows: Vec<(
        i64,
        i64,
        i64,
        Option<String>,
        String,
        Option<String>,
        Option<String>,
        Option<i64>,
    )> = sqlx::query_as(
        r#"
        SELECT
            pt.id,
            pt.track_id,
            pt.position,
            pt.added_at,
            t.title,
            (SELECT a2.name FROM track_artists ta2
             JOIN artists a2 ON a2.id = ta2.artist_id
             WHERE ta2.track_id = t.id AND ta2.role = 'primary'
             LIMIT 1) AS artist_name,
            al.title AS album_name,
            t.duration_ms
        FROM playlist_tracks pt
        JOIN tracks t ON t.id = pt.track_id
        LEFT JOIN albums al ON al.id = t.album_id
        WHERE pt.playlist_id = ?
        ORDER BY pt.position ASC, pt.id ASC
        "#,
    )
    .bind(playlist_id)
    .fetch_all(&mut *tx)
    .await
    .map_err(|e| format!("Failed to read playlist tracks for sorting: {}", e))?;

    let mut rows: Vec<SortablePlaylistRow> = raw_rows
        .into_iter()
        .map(
            |(pt_id, track_id, position, added_at, title, artist_name, album_name, duration_ms)| {
                SortablePlaylistRow {
                    pt_id,
                    track_id,
                    position,
                    added_at,
                    title,
                    artist_name,
                    album_name,
                    duration_ms,
                }
            },
        )
        .collect();

    if rows.is_empty() {
        tx.commit()
            .await
            .map_err(|e| format!("Failed to commit empty sort: {}", e))?;
        return Ok(SortPlaylistTracksResult {
            playlist_id,
            track_count: 0,
            previous_order: Vec::new(),
        });
    }

    let previous_order: Vec<PlaylistTrackPosition> = rows
        .iter()
        .enumerate()
        .map(|(index, row)| PlaylistTrackPosition {
            track_id: row.track_id,
            new_position: index as i64,
        })
        .collect();

    match sort_by {
        PlaylistSortBy::Shuffle => {
            use rand::seq::SliceRandom;
            use rand::SeedableRng;
            let mut rng = rand::rngs::StdRng::from_entropy();
            rows.shuffle(&mut rng);
        }
        _ => {
            rows.sort_by(|a, b| {
                let primary = match sort_by {
                    PlaylistSortBy::Title => a.title.to_lowercase().cmp(&b.title.to_lowercase()),
                    PlaylistSortBy::Artist => a
                        .artist_name
                        .as_deref()
                        .unwrap_or("")
                        .to_lowercase()
                        .cmp(&b.artist_name.as_deref().unwrap_or("").to_lowercase()),
                    PlaylistSortBy::Album => a
                        .album_name
                        .as_deref()
                        .unwrap_or("")
                        .to_lowercase()
                        .cmp(&b.album_name.as_deref().unwrap_or("").to_lowercase()),
                    PlaylistSortBy::AddedAt => a
                        .added_at
                        .as_deref()
                        .unwrap_or("")
                        .cmp(b.added_at.as_deref().unwrap_or("")),
                    PlaylistSortBy::Duration => {
                        a.duration_ms.unwrap_or(0).cmp(&b.duration_ms.unwrap_or(0))
                    }
                    PlaylistSortBy::Shuffle => std::cmp::Ordering::Equal,
                };
                let directed = match direction {
                    PlaylistSortDirection::Asc => primary,
                    PlaylistSortDirection::Desc => primary.reverse(),
                };
                directed
                    .then_with(|| a.position.cmp(&b.position))
                    .then_with(|| a.pt_id.cmp(&b.pt_id))
            });
        }
    }

    // Negative-position staging to satisfy UNIQUE(playlist_id, position).
    sqlx::query("UPDATE playlist_tracks SET position = -(id + 1) WHERE playlist_id = ?")
        .bind(playlist_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Failed to stage playlist sort: {}", e))?;

    for (index, row) in rows.iter().enumerate() {
        sqlx::query("UPDATE playlist_tracks SET position = ? WHERE id = ?")
            .bind(index as i64)
            .bind(row.pt_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("Failed to assign sorted position: {}", e))?;
    }

    sqlx::query(
        "UPDATE playlists SET track_count = (SELECT COUNT(*) FROM playlist_tracks WHERE playlist_id = ?), updated_at = CURRENT_TIMESTAMP WHERE id = ?",
    )
    .bind(playlist_id)
    .bind(playlist_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| format!("Failed to update sorted playlist track count: {}", e))?;

    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit playlist sort: {}", e))?;

    if let Err(error) =
        crate::services::playlist_push::enqueue_after_local_save(db, playlist_id, None).await
    {
        tracing::warn!(
            playlist_id,
            %error,
            "no se pudo encolar el push tras ordenar"
        );
    }

    Ok(SortPlaylistTracksResult {
        playlist_id,
        track_count: rows.len(),
        previous_order,
    })
}

/// Sync playlists across connected services (Tidal, Qobuz, Spotify) into SQLite
#[tauri::command]
pub async fn sync_playlists(
    state: State<'_, AppState>,
    service: Option<String>,
) -> Result<SyncPlaylistsResult, String> {
    // S189-F2-5: lectura agregada REAL de la tabla playlists multi-servicio
    // (antes era un stub que contaba y presentaba el conteo como «sync»).
    // El alta/actualización contra proveedores vive en perform_sync_service;
    // este comando reporta el catálogo local enlazado, por servicio.
    let target_service = service.unwrap_or_else(|| "all".to_string());
    let filter_specific = !target_service.eq_ignore_ascii_case("all");

    let rows: Vec<(String, i64, i64, Option<String>)> = sqlx::query_as(
        r#"
        SELECT s.name,
               COUNT(DISTINCT p.id),
               COUNT(pt.id),
               MAX(p.last_synced)
        FROM playlists p
        JOIN accounts a ON a.id = p.account_id
        JOIN services s ON s.id = a.service_id
        LEFT JOIN playlist_tracks pt ON pt.playlist_id = p.id
        WHERE a.is_active = 1
          AND p.deleted_at IS NULL
          AND (? = 'all' OR LOWER(s.name) = LOWER(?))
        GROUP BY s.name
        ORDER BY s.name
        "#,
    )
    .bind(if filter_specific {
        target_service.as_str()
    } else {
        "all"
    })
    .bind(target_service.as_str())
    .fetch_all(&state.db)
    .await
    .map_err(|e| format!("Failed to aggregate playlists: {}", e))?;

    let services: Vec<PlaylistServiceSummary> = rows
        .into_iter()
        .map(
            |(name, playlists, tracks, last_synced)| PlaylistServiceSummary {
                service: name,
                playlists,
                tracks_linked: tracks,
                last_synced,
            },
        )
        .collect();

    let total_playlists: i64 = services.iter().map(|s| s.playlists).sum();
    let total_tracks: i64 = services.iter().map(|s| s.tracks_linked).sum();
    let service_names: Vec<String> = services.iter().map(|s| s.service.clone()).collect();

    let message = format!(
        "Catálogo local: {} playlists con {} pistas enlazadas ({})",
        total_playlists,
        total_tracks,
        if service_names.is_empty() {
            "sin servicios con playlists".to_string()
        } else {
            service_names.join(", ")
        }
    );

    Ok(SyncPlaylistsResult {
        playlists_synced: total_playlists,
        tracks_linked: total_tracks,
        message,
        services,
    })
}

// ==============================================
// S201 - MODO A: EXPORT M3U «SOLO LAS QUE YA TENGO»
// ==============================================

/// Una pista de la playlist con los datos mínimos para el M3U.
#[derive(Debug, Clone, serde::Serialize, sqlx::FromRow)]
pub struct PlaylistM3uEntry {
    pub track_id: i64,
    pub title: String,
    pub artist_name: Option<String>,
    pub duration_ms: Option<i64>,
    pub isrc: Option<String>,
    pub file_path: Option<String>,
}

/// Pista que NO pudo verificarse en disco (para la lista de faltantes en UI).
#[derive(Debug, Clone, serde::Serialize)]
pub struct MissingPlaylistFile {
    pub track_id: i64,
    pub title: String,
    pub artist_name: Option<String>,
    /// `sin_archivo_local` (sin fila en downloads) | `archivo_no_encontrado` (stat falló)
    pub reason: String,
}

/// Resultado honesto del export Modo A: conteos reales + contenido M3U.
#[derive(Debug, Clone, serde::Serialize)]
pub struct PlaylistM3uExportResult {
    pub playlist_id: i64,
    pub playlist_name: String,
    /// Pistas totales de la playlist.
    pub total_tracks: usize,
    /// Pistas cuyo archivo local fue verificado con stat() real.
    pub verified_count: usize,
    pub missing_count: usize,
    pub missing_tracks: Vec<MissingPlaylistFile>,
    /// Ruta escrita (None si solo se pidió el contenido).
    pub file_path: Option<String>,
    pub bytes_written: Option<u64>,
    /// Contenido generado (solo pistas verificadas), paridad CLI:
    /// `#EXTM3U` + `#EXTINF:<segundos>,<Artista - Título>` + ruta absoluta.
    pub m3u_content: String,
}

/// Lee las pistas de la playlist (orden de posición) con su file_path efectivo.
async fn fetch_playlist_m3u_entries(
    db: &sqlx::SqlitePool,
    playlist_id: i64,
) -> Result<Vec<PlaylistM3uEntry>, String> {
    sqlx::query_as::<_, PlaylistM3uEntry>(
        r#"
        SELECT
            t.id as track_id,
            t.title,
            (SELECT a2.name FROM track_artists ta2
             JOIN artists a2 ON a2.id = ta2.artist_id
             WHERE ta2.track_id = t.id AND ta2.role = 'primary'
             LIMIT 1) as artist_name,
            t.duration_ms,
            t.isrc,
            d.file_path
        FROM playlist_tracks pt
        INNER JOIN tracks t ON t.id = pt.track_id
        LEFT JOIN downloads d ON d.track_id = t.id
        WHERE pt.playlist_id = ?
        ORDER BY pt.position ASC, t.id ASC
        "#,
    )
    .bind(playlist_id)
    .fetch_all(db)
    .await
    .map_err(|e| format!("Database error: {}", e))
}

/// Formato estándar M3U (paridad con scripts/playlist_bridge.py export --format m3u):
/// `#EXTM3U`, una línea `#EXTINF:<segundos>,<Artista - Título>` por pista
/// seguida de su ruta absoluta. Solo recibe pistas ya verificadas.
pub fn build_m3u_content(tracks: &[PlaylistM3uEntry]) -> String {
    let mut lines: Vec<String> = vec!["#EXTM3U".to_string()];
    for t in tracks {
        let secs = (t.duration_ms.unwrap_or(0)).max(0) / 1000;
        let artist = t
            .artist_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Unknown");
        lines.push(format!("#EXTINF:{},{} - {}", secs, artist, t.title));
        if let Some(path) = &t.file_path {
            lines.push(path.clone());
        }
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// Verificación REAL en disco (stat por pista). Bloqueante: llamar desde
/// spawn_blocking. Devuelve (verificadas, faltantes, contenido m3u).
pub fn verify_playlist_files_for_m3u(
    entries: Vec<PlaylistM3uEntry>,
) -> (Vec<PlaylistM3uEntry>, Vec<MissingPlaylistFile>, String) {
    let mut verified: Vec<PlaylistM3uEntry> = Vec::new();
    let mut missing: Vec<MissingPlaylistFile> = Vec::new();

    for e in entries {
        match e.file_path.as_deref() {
            None => missing.push(MissingPlaylistFile {
                track_id: e.track_id,
                title: e.title.clone(),
                artist_name: e.artist_name.clone(),
                reason: "sin_archivo_local".to_string(),
            }),
            Some(path) => {
                let exists = std::fs::metadata(path)
                    .map(|m| m.is_file())
                    .unwrap_or(false);
                if exists {
                    verified.push(e);
                } else {
                    missing.push(MissingPlaylistFile {
                        track_id: e.track_id,
                        title: e.title.clone(),
                        artist_name: e.artist_name.clone(),
                        reason: "archivo_no_encontrado".to_string(),
                    });
                }
            }
        }
    }

    let content = build_m3u_content(&verified);
    (verified, missing, content)
}

/// Allowed extensions for M3U playlist files.
pub const ALLOWED_M3U_EXTENSIONS: &[&str] = &["m3u", "m3u8"];

/// Returns the set of allowed base directories for M3U export persistence.
/// Strictly confined to the user's Music/Audio, Downloads, Documents, and app data directory.
pub fn get_allowed_m3u_directories() -> Vec<std::path::PathBuf> {
    let mut bases = Vec::new();

    if let Some(audio) = dirs::audio_dir() {
        if let Ok(canon) = std::fs::canonicalize(&audio) {
            bases.push(canon);
        }
        bases.push(audio);
    }

    if let Some(home) = dirs::home_dir() {
        let music = home.join("Music");
        if let Ok(canon) = std::fs::canonicalize(&music) {
            bases.push(canon);
        }
        bases.push(music);
    }

    if let Some(download) = dirs::download_dir() {
        if let Ok(canon) = std::fs::canonicalize(&download) {
            bases.push(canon);
        }
        bases.push(download);
    }

    if let Some(doc) = dirs::document_dir() {
        if let Ok(canon) = std::fs::canonicalize(&doc) {
            bases.push(canon);
        }
        bases.push(doc);
    }

    if let Some(data_local) = dirs::data_local_dir() {
        let app_dir = data_local.join("com.syncify.app");
        if let Ok(canon) = std::fs::canonicalize(&app_dir) {
            bases.push(canon);
        }
        bases.push(app_dir);
    }

    if let Some(data) = dirs::data_dir() {
        let app_dir = data.join("com.syncify.app");
        if let Ok(canon) = std::fs::canonicalize(&app_dir) {
            bases.push(canon);
        }
        bases.push(app_dir);
    }

    bases.sort();
    bases.dedup();
    bases
}

fn disallowed_m3u_extension_error(ext: &str) -> String {
    format!(
        "Access denied: '.{}' files aren't allowed, only .m3u or .m3u8",
        ext
    )
}

/// Validates that an M3U export path conforms to sandbox confinement, path traversal
/// restrictions, and file extension whitelisting (.m3u / .m3u8).
pub fn validate_safe_m3u_write_path_with_bases(
    target_path: &std::path::Path,
    allowed_bases: &[std::path::PathBuf],
) -> Result<std::path::PathBuf, String> {
    let policy = super::path_confinement::WritePathPolicy {
        allowed_extensions: ALLOWED_M3U_EXTENSIONS,
        missing_extension_error: "Access denied: the file must end in .m3u or .m3u8",
        disallowed_extension_error: disallowed_m3u_extension_error,
        check_protected_system_paths: true,
    };
    super::path_confinement::validate_safe_write_path_with_policy(
        target_path,
        allowed_bases,
        &policy,
    )
}

/// Helper to validate an M3U export path against default allowed directories.
pub fn validate_safe_m3u_write_path(
    target_path: &std::path::Path,
) -> Result<std::path::PathBuf, String> {
    let allowed_bases = get_allowed_m3u_directories();
    validate_safe_m3u_write_path_with_bases(target_path, &allowed_bases)
}

/// Writes an M3U file validated against the supplied allowed base directories.
pub fn write_m3u_to_disk_with_bases(
    path: &str,
    contents: &str,
    allowed_bases: &[std::path::PathBuf],
) -> Result<u64, String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("Access denied: the path is empty".to_string());
    }
    let target = std::path::Path::new(trimmed);
    let safe_target = validate_safe_m3u_write_path_with_bases(target, allowed_bases)?;

    std::fs::write(&safe_target, contents)
        .map_err(|e| format!("Could not write {}: {}", safe_target.display(), e))?;
    Ok(contents.len() as u64)
}

/// Writes an M3U file strictly confined to the default allowed M3U directories.
pub fn write_m3u_to_disk(path: &str, contents: &str) -> Result<u64, String> {
    let allowed_bases = get_allowed_m3u_directories();
    write_m3u_to_disk_with_bases(path, contents, &allowed_bases)
}

/// Núcleo testeable del export Modo A: verifica archivos reales y, si se da
/// `file_path`, escribe el .m3u. Toda la IO de disco corre en spawn_blocking.
pub async fn export_playlist_m3u_core(
    db: &sqlx::SqlitePool,
    playlist_id: i64,
    file_path: Option<String>,
) -> Result<PlaylistM3uExportResult, String> {
    let allowed_bases = get_allowed_m3u_directories();
    export_playlist_m3u_core_with_bases(db, playlist_id, file_path, allowed_bases).await
}

async fn export_playlist_m3u_core_with_bases(
    db: &sqlx::SqlitePool,
    playlist_id: i64,
    file_path: Option<String>,
    allowed_bases: Vec<std::path::PathBuf>,
) -> Result<PlaylistM3uExportResult, String> {
    let name_row: Option<(String,)> = sqlx::query_as("SELECT name FROM playlists WHERE id = ?")
        .bind(playlist_id)
        .fetch_optional(db)
        .await
        .map_err(|e| format!("Database error: {}", e))?;
    let playlist_name = name_row
        .map(|(n,)| syncify_core_domain::playlist_display_name(Some(&n)).to_string())
        .ok_or_else(|| format!("Playlist {} not found", playlist_id))?;

    let entries = fetch_playlist_m3u_entries(db, playlist_id).await?;
    let total_tracks = entries.len();

    // stat() de cada archivo + render del contenido: fuera del runtime async.
    let (verified, missing, content) =
        tokio::task::spawn_blocking(move || verify_playlist_files_for_m3u(entries))
            .await
            .map_err(|e| format!("Error verifying local files: {}", e))?;

    let target = file_path
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty());

    if verified.is_empty() && target.is_some() {
        return Err(
            "No track has a downloaded file yet, so no .m3u was written. \
             Use \"Download missing tracks\" first."
                .to_string(),
        );
    }

    let mut bytes_written = None;
    let mut written_path = None;
    if let Some(path) = target {
        let path_for_result = path.clone();
        let content_for_write = content.clone();
        let bytes = tokio::task::spawn_blocking(move || {
            write_m3u_to_disk_with_bases(&path, &content_for_write, &allowed_bases)
        })
        .await
        .map_err(|e| format!("Error writing M3U file: {}", e))??;
        tracing::info!(
            "export_playlist_m3u: {} pistas verificadas -> {} ({} bytes)",
            verified.len(),
            path_for_result,
            bytes
        );
        bytes_written = Some(bytes);
        written_path = Some(path_for_result);
    }

    Ok(PlaylistM3uExportResult {
        playlist_id,
        playlist_name,
        total_tracks,
        verified_count: verified.len(),
        missing_count: missing.len(),
        missing_tracks: missing,
        file_path: written_path,
        bytes_written,
        m3u_content: content,
    })
}

/// S201 Modo A «Solo las que ya tengo»: verifica los archivos locales de las
/// pistas de la playlist (stat real, sin red) y exporta un .m3u con SOLO las
/// verificadas. Devuelve conteos honestos {total, verified, missing} y la
/// lista de faltantes para mostrarlos en UI. Con `file_path = None` devuelve
/// solo el contenido/conteos (dry-run).
#[tauri::command]
pub async fn export_playlist_m3u(
    state: State<'_, AppState>,
    grants: State<'_, crate::services::dialog_grants::DialogGrantState>,
    playlist_id: i64,
    file_path: Option<String>,
    grant_token: Option<String>,
) -> Result<PlaylistM3uExportResult, String> {
    let allowed_bases = match file_path
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        Some(path) => grants.resolve_allowed_bases(
            std::path::Path::new(path),
            grant_token.as_deref(),
            crate::services::dialog_grants::DialogGrantOp::Write,
            get_allowed_m3u_directories,
        )?,
        None => get_allowed_m3u_directories(),
    };
    export_playlist_m3u_core_with_bases(&state.db, playlist_id, file_path, allowed_bases).await
}

/// Allowed extensions for portable playlist file exports.
pub const ALLOWED_PLAYLIST_EXPORT_EXTENSIONS: &[&str] = &["csv", "json", "txt"];

/// Result of a portable playlist file export (.csv, .json, or .txt).
#[derive(Debug, Clone, serde::Serialize)]
pub struct PlaylistFileExportResult {
    pub playlist_id: i64,
    pub playlist_name: String,
    pub format: String,
    pub track_count: usize,
    pub file_path: String,
    pub bytes_written: u64,
}

#[derive(Debug, Clone, serde::Serialize)]
struct PlaylistJsonExportTrack {
    title: String,
    artist: Option<String>,
    duration_ms: Option<i64>,
    isrc: Option<String>,
    file_path: Option<String>,
}

#[derive(Debug, Clone, serde::Serialize)]
struct PlaylistJsonExport {
    playlist_id: i64,
    playlist_name: String,
    track_count: usize,
    tracks: Vec<PlaylistJsonExportTrack>,
}

/// Escapes a single CSV field according to RFC 4180 and neutralizes leading
/// spreadsheet formula triggers (`=`, `+`, `-`, `@`, `\t`, `\r`, or whitespace
/// preceding `=`, `+`, `-`, `@`) with a leading `'`.
pub fn csv_escape_field(value: &str) -> String {
    let formula_risk = value.starts_with(['=', '+', '-', '@', '\t', '\r'])
        || value.trim_start().starts_with(['=', '+', '-', '@']);
    let neutralized = if formula_risk {
        format!("'{value}")
    } else {
        value.to_string()
    };

    if neutralized.contains([',', '"', '\n', '\r']) {
        let escaped = neutralized.replace('"', "\"\"");
        format!("\"{escaped}\"")
    } else {
        neutralized
    }
}

/// Formats playlist entries as RFC 4180 CSV (`title,artist,duration_ms,isrc,file_path`)
/// compatible with `parse_playlist_file`.
pub fn build_playlist_csv_content(tracks: &[PlaylistM3uEntry]) -> String {
    let mut lines = Vec::with_capacity(tracks.len() + 1);
    lines.push("title,artist,duration_ms,isrc,file_path".to_string());
    for t in tracks {
        let duration = t.duration_ms.map(|ms| ms.to_string()).unwrap_or_default();
        let row = [
            csv_escape_field(&t.title),
            csv_escape_field(t.artist_name.as_deref().unwrap_or("")),
            csv_escape_field(&duration),
            csv_escape_field(t.isrc.as_deref().unwrap_or("")),
            csv_escape_field(t.file_path.as_deref().unwrap_or("")),
        ]
        .join(",");
        lines.push(row);
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// Formats playlist entries as pretty-printed JSON.
pub fn build_playlist_json_content(
    playlist_id: i64,
    playlist_name: &str,
    tracks: &[PlaylistM3uEntry],
) -> Result<String, String> {
    let payload = PlaylistJsonExport {
        playlist_id,
        playlist_name: playlist_name.to_string(),
        track_count: tracks.len(),
        tracks: tracks
            .iter()
            .map(|t| PlaylistJsonExportTrack {
                title: t.title.clone(),
                artist: t.artist_name.clone(),
                duration_ms: t.duration_ms,
                isrc: t.isrc.clone(),
                file_path: t.file_path.clone(),
            })
            .collect(),
    };
    let mut json = serde_json::to_string_pretty(&payload)
        .map_err(|e| format!("Failed to serialize playlist JSON: {}", e))?;
    json.push('\n');
    Ok(json)
}

/// Formats playlist entries as `Artist - Title` TXT lines compatible with `parse_playlist_file`.
pub fn build_playlist_txt_content(tracks: &[PlaylistM3uEntry]) -> String {
    let mut lines = Vec::with_capacity(tracks.len());
    for t in tracks {
        let title = t.title.replace(['\r', '\n'], " ");
        let title = title.trim();
        let artist = t
            .artist_name
            .as_deref()
            .map(|a| a.replace(['\r', '\n'], " "))
            .map(|a| a.trim().to_string())
            .filter(|a| !a.is_empty());
        match artist {
            Some(a) => lines.push(format!("{a} - {title}")),
            None => lines.push(title.to_string()),
        }
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

fn disallowed_playlist_export_extension_error(ext: &str) -> String {
    format!(
        "Access denied: '.{}' files aren't allowed, only .csv, .json, or .txt",
        ext
    )
}

/// Validates that a portable playlist export path conforms to sandbox confinement,
/// path traversal restrictions, and `.csv`/`.json`/`.txt` extension whitelisting.
pub fn validate_safe_playlist_export_write_path_with_bases(
    target_path: &std::path::Path,
    allowed_bases: &[std::path::PathBuf],
) -> Result<std::path::PathBuf, String> {
    let policy = super::path_confinement::WritePathPolicy {
        allowed_extensions: ALLOWED_PLAYLIST_EXPORT_EXTENSIONS,
        missing_extension_error: "Access denied: the file must end in .csv, .json, or .txt",
        disallowed_extension_error: disallowed_playlist_export_extension_error,
        check_protected_system_paths: true,
    };
    super::path_confinement::validate_safe_write_path_with_policy(
        target_path,
        allowed_bases,
        &policy,
    )
}

/// Testable core for portable playlist export (.csv, .json, .txt) without checking
/// local files on disk. Writes the serialized file on `spawn_blocking`.
pub async fn export_playlist_file_core_with_bases(
    db: &sqlx::SqlitePool,
    playlist_id: i64,
    file_path: String,
    allowed_bases: Vec<std::path::PathBuf>,
) -> Result<PlaylistFileExportResult, String> {
    let trimmed = file_path.trim().to_string();
    if trimmed.is_empty() {
        return Err("Access denied: the path is empty".to_string());
    }

    let ext = std::path::Path::new(&trimmed)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_lowercase())
        .ok_or_else(|| "Access denied: the file must end in .csv, .json, or .txt".to_string())?;
    if !ALLOWED_PLAYLIST_EXPORT_EXTENSIONS.contains(&ext.as_str()) {
        return Err(disallowed_playlist_export_extension_error(&ext));
    }

    let name_row: Option<(String,)> = sqlx::query_as("SELECT name FROM playlists WHERE id = ?")
        .bind(playlist_id)
        .fetch_optional(db)
        .await
        .map_err(|e| format!("Database error: {}", e))?;
    let playlist_name = name_row
        .map(|(n,)| syncify_core_domain::playlist_display_name(Some(&n)).to_string())
        .ok_or_else(|| format!("Playlist {} not found", playlist_id))?;

    let entries = fetch_playlist_m3u_entries(db, playlist_id).await?;
    if entries.is_empty() {
        return Err("This playlist has no tracks to export.".to_string());
    }

    let content = match ext.as_str() {
        "csv" => build_playlist_csv_content(&entries),
        "json" => build_playlist_json_content(playlist_id, &playlist_name, &entries)?,
        "txt" => build_playlist_txt_content(&entries),
        other => return Err(disallowed_playlist_export_extension_error(other)),
    };

    let path_for_write = trimmed.clone();
    let bytes_written = tokio::task::spawn_blocking(move || -> Result<u64, String> {
        let target = std::path::Path::new(&path_for_write);
        let safe_target =
            validate_safe_playlist_export_write_path_with_bases(target, &allowed_bases)?;
        std::fs::write(&safe_target, &content)
            .map_err(|e| format!("Could not write {}: {}", safe_target.display(), e))?;
        Ok(content.len() as u64)
    })
    .await
    .map_err(|e| format!("Error writing playlist export file: {}", e))??;

    tracing::info!(
        "export_playlist_file: {} tracks ({}) -> {} ({} bytes)",
        entries.len(),
        ext,
        trimmed,
        bytes_written
    );

    Ok(PlaylistFileExportResult {
        playlist_id,
        playlist_name,
        format: ext,
        track_count: entries.len(),
        file_path: trimmed,
        bytes_written,
    })
}

/// Exports any playlist to a portable `.csv`, `.json`, or `.txt` file without
/// requiring tracks to be downloaded locally.
#[tauri::command]
pub async fn export_playlist_file(
    state: State<'_, AppState>,
    grants: State<'_, crate::services::dialog_grants::DialogGrantState>,
    playlist_id: i64,
    file_path: String,
    grant_token: Option<String>,
) -> Result<PlaylistFileExportResult, String> {
    let trimmed = file_path.trim();
    if trimmed.is_empty() {
        return Err("Access denied: the path is empty".to_string());
    }
    let allowed_bases = grants.resolve_allowed_bases(
        std::path::Path::new(trimmed),
        grant_token.as_deref(),
        crate::services::dialog_grants::DialogGrantOp::Write,
        get_allowed_m3u_directories,
    )?;
    export_playlist_file_core_with_bases(&state.db, playlist_id, file_path, allowed_bases).await
}

// ============================================================================
// #874 — .m3u8 AUTOMÁTICO EN LA BIBLIOTECA AL CERRAR UNA DESCARGA DE PLAYLIST
// ============================================================================

/// Carpeta de la biblioteca donde se escriben las listas para Symfonium.
pub const LIBRARY_PLAYLISTS_DIR: &str = "Playlists";

/// Nombre de fichero seguro (sin extensión) para una playlist: sin separadores,
/// caracteres reservados de Windows ni puntos iniciales (la validación de
/// escritura rechaza los ocultos).
pub fn m3u_playlist_file_stem(name: &str) -> String {
    let effective = syncify_core_domain::playlist_display_name(Some(name));
    let cleaned: String = effective
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let limited: String = cleaned.trim().chars().take(120).collect();
    let stem = limited.trim_matches(|c: char| c == '.' || c.is_whitespace());
    if stem.is_empty() {
        "playlist".to_string()
    } else {
        stem.to_string()
    }
}

/// Ruta de `target` relativa a `base_dir`, con `/` como separador (lo que lee
/// Symfonium). `None` si no comparten raíz (p. ej. otra unidad en Windows).
fn relative_path_from(base_dir: &std::path::Path, target: &std::path::Path) -> Option<String> {
    use std::path::Component;
    let base: Vec<Component<'_>> = base_dir.components().collect();
    let tgt: Vec<Component<'_>> = target.components().collect();
    let common = base
        .iter()
        .zip(tgt.iter())
        .take_while(|(a, b)| a == b)
        .count();
    if common == 0 {
        return None;
    }
    let mut parts: Vec<String> = Vec::new();
    for c in &base[common..] {
        match c {
            Component::Normal(_) => parts.push("..".to_string()),
            _ => return None,
        }
    }
    for c in &tgt[common..] {
        match c {
            Component::Normal(s) => parts.push(s.to_string_lossy().into_owned()),
            _ => return None,
        }
    }
    if parts.is_empty() {
        return None;
    }
    Some(parts.join("/"))
}

/// Nombre de fichero estable para una playlist. El nombre saneado se comparte
/// entre playlists homónimas (y entre nombres distintos que sanean igual), así
/// que solo la de menor id local conserva `<nombre>.m3u8`; las demás añaden
/// ` [<id local>]`. La regla no depende del orden de escritura y reescribir la
/// misma playlist reutiliza siempre su fichero.
async fn playlist_m3u8_file_stem(
    db: &sqlx::SqlitePool,
    playlist_id: i64,
    name: &str,
) -> Result<String, String> {
    let plain = m3u_playlist_file_stem(name);
    let rows: Vec<(i64, String)> = sqlx::query_as("SELECT id, name FROM playlists")
        .fetch_all(db)
        .await
        .map_err(|e| format!("Database error: {}", e))?;
    let taken = rows.iter().any(|(id, other)| {
        let other = m3u_playlist_file_stem(other);
        // La segunda parte evita que una playlist llamada «Mix [2]» ocupe el
        // nombre que le toca a la homónima con id 2.
        *id < playlist_id && other == plain
            || *id != playlist_id && plain == format!("{} [{}]", other, id)
    });
    Ok(if taken {
        format!("{} [{}]", plain, playlist_id)
    } else {
        plain
    })
}

/// Escribe o reescribe `<library_root>/Playlists/<nombre saneado>.m3u8` con las
/// pistas de la playlist que existen en disco (orden de la playlist, rutas
/// relativas a esa carpeta). Reutiliza la verificación, `build_m3u_content` y la
/// validación de escritura del export manual; la raíz de la biblioteca se añade
/// a los directorios permitidos. `Ok(None)` si ninguna pista existe en disco:
/// no se escribe un fichero vacío.
///
/// El nombre escrito queda en `playlists.library_m3u8` (#888). Si la playlist
/// tenía otro fichero (se renombró, aquí o en el proveedor), se borra el
/// anterior; si el nombre nuevo era el de otra playlist, el de la otra pasa a su
/// propio nombre.
pub async fn write_playlist_m3u8_to_library(
    db: &sqlx::SqlitePool,
    playlist_id: i64,
    library_root: &std::path::Path,
) -> Result<Option<std::path::PathBuf>, String> {
    write_library_m3u8(db, playlist_id, library_root, None).await
}

/// `kept` es el contenido que se conserva si ninguna pista está en disco: al
/// renombrar, el fichero cambia de nombre aunque no se pueda rehacer.
async fn write_library_m3u8(
    db: &sqlx::SqlitePool,
    playlist_id: i64,
    library_root: &std::path::Path,
    kept: Option<String>,
) -> Result<Option<std::path::PathBuf>, String> {
    let mut result = None;
    let mut seen = std::collections::HashSet::new();
    let mut queue = vec![(playlist_id, kept)];
    while let Some((id, kept)) = queue.pop() {
        if !seen.insert(id) {
            continue;
        }
        let row: Option<(String, Option<String>)> =
            sqlx::query_as("SELECT name, library_m3u8 FROM playlists WHERE id = ?")
                .bind(id)
                .fetch_optional(db)
                .await
                .map_err(|e| format!("Database error: {}", e))?;
        let (name, previous) = row.ok_or_else(|| format!("Playlist {} not found", id))?;
        let Some(content) = render_library_m3u8(db, id, library_root).await?.or(kept) else {
            continue;
        };
        let (file_name, displaced) =
            library_m3u8_target(db, id, &name, previous.as_deref(), library_root).await?;
        // El contenido ajeno se lee antes de pisarlo.
        for other in displaced {
            let content = if previous.as_deref() == Some(file_name.as_str()) {
                None
            } else {
                read_library_m3u8(library_root, &file_name).await?
            };
            queue.push((other, content));
        }

        let path = store_library_m3u8(library_root, &file_name, content).await?;
        sqlx::query(
            "UPDATE playlists SET library_m3u8 = CASE WHEN id = ?1 THEN ?2 END
             WHERE id = ?1 OR library_m3u8 = ?2",
        )
        .bind(id)
        .bind(&file_name)
        .execute(db)
        .await
        .map_err(|e| format!("Database error: {}", e))?;
        if let Some(previous) = previous.filter(|previous| *previous != file_name) {
            remove_library_m3u8(db, library_root, &previous, Some(&file_name)).await?;
        }
        if id == playlist_id {
            result = Some(path);
        }
    }
    Ok(result)
}

/// Contenido del `.m3u8` con las pistas que existen en disco; `None` si ninguna.
async fn render_library_m3u8(
    db: &sqlx::SqlitePool,
    playlist_id: i64,
    library_root: &std::path::Path,
) -> Result<Option<String>, String> {
    let entries = fetch_playlist_m3u_entries(db, playlist_id).await?;
    // Las rutas salen de la carpeta real, con los enlaces simbólicos resueltos.
    let root = library_root.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let (verified, _missing, _content) = verify_playlist_files_for_m3u(entries);
        if verified.is_empty() {
            return None;
        }
        let dir = std::fs::canonicalize(&root)
            .unwrap_or(root)
            .join(LIBRARY_PLAYLISTS_DIR);
        let dir = std::fs::canonicalize(&dir).unwrap_or(dir);
        let relative: Vec<PlaylistM3uEntry> = verified
            .into_iter()
            .map(|mut e| {
                if let Some(p) = e.file_path.clone() {
                    let abs = std::fs::canonicalize(&p).unwrap_or_else(|_| p.clone().into());
                    e.file_path = Some(
                        relative_path_from(&dir, &abs)
                            .unwrap_or_else(|| abs.to_string_lossy().replace('\\', "/")),
                    );
                }
                e
            })
            .collect();
        Some(build_m3u_content(&relative))
    })
    .await
    .map_err(|e| format!("Error reading playlist files: {}", e))
}

/// Nombre que le toca al fichero y playlists que lo tenían y hay que mover.
///
/// Un fichero que no es de ninguna playlist es del usuario: al renombrar no se
/// pisa, y la playlist usa ` [<id>]`.
async fn library_m3u8_target(
    db: &sqlx::SqlitePool,
    playlist_id: i64,
    name: &str,
    previous: Option<&str>,
    library_root: &std::path::Path,
) -> Result<(String, Vec<i64>), String> {
    let plain = m3u_playlist_file_stem(name);
    let rows: Vec<(i64, String, Option<String>)> = sqlx::query_as(
        "SELECT id, name, library_m3u8 FROM playlists
         WHERE id != ? AND deleted_at IS NULL ORDER BY id",
    )
    .bind(playlist_id)
    .fetch_all(db)
    .await
    .map_err(|e| format!("Database error: {}", e))?;

    let stem = playlist_m3u8_file_stem(db, playlist_id, name).await?;
    for stem in [stem, format!("{} [{}]", plain, playlist_id)] {
        let file_name = format!("{}.m3u8", stem);
        let mut owners: Vec<i64> = rows
            .iter()
            .filter(|(_, _, recorded)| recorded.as_deref() == Some(file_name.as_str()))
            .map(|(id, _, _)| *id)
            .collect();
        // Sin nombre anterior no hay cómo saber de quién es: el fichero que ya
        // estuviera ahí es el de esta playlist, de antes de la 0156.
        let own = previous.is_none_or(|previous| previous.eq_ignore_ascii_case(&file_name));
        if !own && owners.is_empty() {
            let exists = library_root
                .join(LIBRARY_PLAYLISTS_DIR)
                .join(&file_name)
                .exists();
            if exists {
                match rows.iter().find(|(_, other, recorded)| {
                    recorded.is_none() && m3u_playlist_file_stem(other) == stem
                }) {
                    Some((id, _, _)) => owners.push(*id),
                    None => continue,
                }
            }
        }
        return Ok((file_name, owners));
    }
    Err(format!(
        "Could not name the .m3u8 of \"{}\": a file with that name already exists in {}",
        name, LIBRARY_PLAYLISTS_DIR
    ))
}

async fn read_library_m3u8(
    library_root: &std::path::Path,
    file_name: &str,
) -> Result<Option<String>, String> {
    let path = library_root.join(LIBRARY_PLAYLISTS_DIR).join(file_name);
    match tokio::fs::read(&path).await {
        Ok(bytes) => Ok(Some(String::from_utf8_lossy(&bytes).into_owned())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("Could not read {}: {}", path.display(), e)),
    }
}

async fn store_library_m3u8(
    library_root: &std::path::Path,
    file_name: &str,
    content: String,
) -> Result<std::path::PathBuf, String> {
    let library_root = library_root.to_path_buf();
    let file_name = file_name.to_string();
    tokio::task::spawn_blocking(move || -> Result<std::path::PathBuf, String> {
        let mut bases = get_allowed_m3u_directories();
        if let Ok(canon) = std::fs::canonicalize(&library_root) {
            bases.push(canon);
        }
        bases.push(library_root.clone());

        let target = library_root.join(LIBRARY_PLAYLISTS_DIR).join(&file_name);
        let safe_target = validate_safe_m3u_write_path_with_bases(&target, &bases)?;
        let dir = safe_target
            .parent()
            .ok_or_else(|| "The playlist path has no parent folder".to_string())?
            .to_path_buf();

        // Fichero temporal + rename: Symfonium nunca ve una lista a medias.
        // `create_new` no sigue symlinks: un `.tmp` preexistente (incluso uno
        // que apunta fuera de la biblioteca) se borra por su propia entrada, y
        // si reaparece en la carrera la creación falla en vez de escribir a
        // través de él.
        let tmp = dir.join(format!(".{}.tmp", file_name));
        match std::fs::symlink_metadata(&tmp) {
            Ok(_) => std::fs::remove_file(&tmp)
                .map_err(|e| format!("Could not remove {}: {}", tmp.display(), e))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("Could not inspect {}: {}", tmp.display(), e)),
        }
        let mut tmp_file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .map_err(|e| format!("Could not create {}: {}", tmp.display(), e))?;
        use std::io::Write;
        tmp_file
            .write_all(content.as_bytes())
            .map_err(|e| format!("Could not write {}: {}", tmp.display(), e))?;
        drop(tmp_file);
        if let Err(e) = std::fs::rename(&tmp, &safe_target) {
            let _ = std::fs::remove_file(&tmp);
            return Err(format!("Could not write {}: {}", safe_target.display(), e));
        }
        Ok(safe_target)
    })
    .await
    .map_err(|e| format!("Error writing M3U file: {}", e))?
}

/// Borra un `.m3u8` que escribió Syncify, salvo que ahora sea de otra playlist.
/// Solo admite un nombre de fichero, nunca una ruta, y solo toca un fichero
/// normal que empiece como los que genera [`build_m3u_content`]. `written` es el
/// fichero que lo sustituye, si acaba de escribirse.
async fn remove_library_m3u8(
    db: &sqlx::SqlitePool,
    library_root: &std::path::Path,
    file_name: &str,
    written: Option<&str>,
) -> Result<bool, String> {
    let in_use: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM playlists WHERE library_m3u8 = ?)")
            .bind(file_name)
            .fetch_one(db)
            .await
            .map_err(|e| format!("Database error: {}", e))?;
    let is_plain_name = std::path::Path::new(file_name)
        .file_name()
        .is_some_and(|name| name == file_name);
    if in_use || !is_plain_name || !file_name.ends_with(".m3u8") {
        return Ok(false);
    }
    let dir = library_root.join(LIBRARY_PLAYLISTS_DIR);
    let file_name = file_name.to_string();
    let written = written.map(str::to_string);
    tokio::task::spawn_blocking(move || {
        // Se busca por nombre exacto: en un disco que no distingue mayúsculas,
        // `mix.m3u8` y `Mix.m3u8` son el mismo fichero, y es el recién escrito.
        let entries: Vec<_> = match std::fs::read_dir(&dir) {
            Ok(entries) => entries.flatten().collect(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(format!("Could not list {}: {}", dir.display(), e)),
        };
        let find = |name: &str| {
            entries
                .iter()
                .find(|entry| entry.file_name().to_string_lossy() == name)
        };
        if written.is_some_and(|written| find(&written).is_none()) {
            return Ok(false);
        }
        let Some(entry) = find(&file_name) else {
            return Ok(false);
        };
        let path = entry.path();
        // `DirEntry::file_type` no sigue enlaces simbólicos.
        if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            return Ok(false);
        }
        let content = std::fs::read(&path)
            .map_err(|e| format!("Could not read {}: {}", path.display(), e))?;
        if !content.starts_with(b"#EXTM3U\n") {
            return Ok(false);
        }
        std::fs::remove_file(&path)
            .map(|_| true)
            .map_err(|e| format!("Could not remove {}: {}", path.display(), e))
    })
    .await
    .map_err(|e| format!("Error removing M3U file: {}", e))?
}

/// El `.m3u8` de una playlist antes de renombrarla o borrarla. Uno escrito antes
/// de la 0156, que no se apuntaba, se reconoce solo si su contenido es el que
/// Syncify escribiría ahora; cualquier otro puede ser del usuario y no se toca.
pub async fn current_playlist_m3u8(
    db: &sqlx::SqlitePool,
    playlist_id: i64,
    library_root: &std::path::Path,
) -> Result<Option<String>, String> {
    let row: Option<(String, Option<String>)> = sqlx::query_as(
        "SELECT name, library_m3u8 FROM playlists WHERE id = ? AND deleted_at IS NULL",
    )
    .bind(playlist_id)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Database error: {}", e))?;
    let name = match row {
        None => return Ok(None),
        Some((_, Some(file_name))) => return Ok(Some(file_name)),
        Some((name, None)) => name,
    };
    let file_name = format!(
        "{}.m3u8",
        playlist_m3u8_file_stem(db, playlist_id, &name).await?
    );
    let on_disk = read_library_m3u8(library_root, &file_name).await?;
    if on_disk.is_none() || on_disk != render_library_m3u8(db, playlist_id, library_root).await? {
        return Ok(None);
    }
    sqlx::query("UPDATE playlists SET library_m3u8 = ? WHERE id = ?")
        .bind(&file_name)
        .bind(playlist_id)
        .execute(db)
        .await
        .map_err(|e| format!("Database error: {}", e))?;
    Ok(Some(file_name))
}

/// Tras renombrar: si la playlist tenía su `.m3u8` en la biblioteca, lo pasa al
/// nombre nuevo. Si nunca lo tuvo, no crea ninguno.
pub async fn rename_playlist_m3u8(
    db: &sqlx::SqlitePool,
    playlist_id: i64,
    previous: &str,
    library_root: &std::path::Path,
) -> Result<(), String> {
    let Some(content) = read_library_m3u8(library_root, previous).await? else {
        return Ok(());
    };
    write_library_m3u8(db, playlist_id, library_root, Some(content))
        .await
        .map(|_| ())
}

/// Tras borrar: retira el `.m3u8` que tenía la playlist.
pub async fn delete_playlist_m3u8(
    db: &sqlx::SqlitePool,
    playlist_id: i64,
    previous: &str,
    library_root: &std::path::Path,
) -> Result<(), String> {
    // Una importada borrada sigue en la tabla como tombstone: suelta el nombre.
    sqlx::query("UPDATE playlists SET library_m3u8 = NULL WHERE id = ?")
        .bind(playlist_id)
        .execute(db)
        .await
        .map_err(|e| format!("Database error: {}", e))?;
    remove_library_m3u8(db, library_root, previous, None)
        .await
        .map(|_| ())
}

/// Playlist a la que pertenece un job de descarga (`kind = 'playlist'` con
/// `playlistId` en su filtro). `None` para cualquier otro job.
pub async fn playlist_id_for_download_job(
    db: &sqlx::SqlitePool,
    job_id: i64,
) -> Result<Option<i64>, String> {
    let row: Option<(String, Option<String>)> =
        sqlx::query_as("SELECT kind, filter_json FROM download_jobs WHERE id = ?")
            .bind(job_id)
            .fetch_optional(db)
            .await
            .map_err(|e| format!("Database error: {}", e))?;
    let Some((kind, filter_json)) = row else {
        return Ok(None);
    };
    if kind != "playlist" {
        return Ok(None);
    }
    Ok(filter_json
        .as_deref()
        .and_then(|json| serde_json::from_str::<serde_json::Value>(json).ok())
        .and_then(|value| value.get("playlistId").and_then(|id| id.as_i64())))
}

/// Cierre de un job de descarga de playlist con la raíz ya resuelta: reescribe
/// el .m3u8 de su playlist. `Ok(None)` si el job no es de playlist o no hay
/// pistas en disco.
pub async fn write_playlist_m3u8_for_job_in_root(
    db: &sqlx::SqlitePool,
    job_id: i64,
    library_root: &std::path::Path,
) -> Result<Option<std::path::PathBuf>, String> {
    let Some(playlist_id) = playlist_id_for_download_job(db, job_id).await? else {
        return Ok(None);
    };
    write_playlist_m3u8_to_library(db, playlist_id, library_root).await
}

/// Gancho del cierre del job: resuelve la raíz de la biblioteca de los ajustes
/// y escribe el .m3u8. Lo llama el watcher al ver la transición terminal.
pub async fn write_playlist_m3u8_for_job(
    db: &sqlx::SqlitePool,
    job_id: i64,
) -> Result<Option<std::path::PathBuf>, String> {
    if playlist_id_for_download_job(db, job_id).await?.is_none() {
        return Ok(None);
    }
    let paths = super::settings::resolve_effective_download_paths(db).await?;
    write_playlist_m3u8_for_job_in_root(db, job_id, std::path::Path::new(&paths.library_root)).await
}

/// Escribe el `.m3u8` de una playlist bajo demanda (#874): la UI lo invoca
/// cuando no hay nada que descargar y ningún job cerrará para escribirlo.
/// Reutiliza la misma resolución de raíz y el mismo escritor que el cierre
/// del job; `None` cuando no hay ninguna pista en disco.
#[tauri::command]
pub async fn write_playlist_m3u8(
    state: State<'_, AppState>,
    playlist_id: i64,
) -> Result<Option<String>, String> {
    let paths = super::settings::resolve_effective_download_paths(&state.db).await?;
    let written = write_playlist_m3u8_to_library(
        &state.db,
        playlist_id,
        std::path::Path::new(&paths.library_root),
    )
    .await?;
    Ok(written.map(|path| path.to_string_lossy().into_owned()))
}

// ============================================================================
// FE-6 — IMPORT DE PLAYLISTS DESDE ARCHIVO (.m3u/.m3u8, .csv, .txt)
// ============================================================================

/// Extensiones de audio reconocidas dentro de un M3U (paridad con scripts/scanner_bridge.py AUDIO_EXTENSIONS).
pub const AUDIO_FILE_EXTENSIONS: &[&str] =
    &["mp3", "flac", "m4a", "wav", "ogg", "aac", "wma", "opus"];

/// Entrada parseada del archivo de playlist, antes del matching con la biblioteca.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedPlaylistEntry {
    pub title: String,
    pub artist: Option<String>,
    pub duration_ms: Option<i64>,
    pub isrc: Option<String>,
    pub file_path: Option<String>,
    pub added_at: Option<String>,
}

/// Pista parseada que no pudo enlazarse a ninguna pista existente de la biblioteca.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnmatchedImportedEntry {
    pub title: String,
    pub artist: Option<String>,
}

/// Resultado honesto del import: playlist creada, conteos reales y faltantes.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportPlaylistFromFileResult {
    pub playlist_id: i64,
    pub playlist_name: String,
    /// Entradas totales parseadas del archivo.
    pub total_entries: usize,
    /// Entradas enlazadas a pistas existentes (las repeticiones cuentan).
    pub matched_count: usize,
    pub unmatched: Vec<UnmatchedImportedEntry>,
}

/// Divide "Artista - Título" en la PRIMERA ocurrencia de " - " (paridad con
/// scripts/playlist_bridge.py parse_m3u_file). Devuelve (artista, título).
fn split_artist_title(line: &str) -> (Option<String>, String) {
    match line.split_once(" - ") {
        Some((artist, title)) => {
            let artist = artist.trim();
            let title = title.trim();
            if artist.is_empty() || title.is_empty() {
                (None, line.trim().to_string())
            } else {
                (Some(artist.to_string()), title.to_string())
            }
        }
        None => (None, line.trim().to_string()),
    }
}

/// True si la línea parece una ruta/nombre de archivo de audio (por extensión).
fn looks_like_audio_path(line: &str) -> bool {
    let lowered = line.trim().to_lowercase();
    AUDIO_FILE_EXTENSIONS
        .iter()
        .any(|ext| lowered.rsplit('.').next() == Some(*ext) && lowered.contains('.'))
}

/// Parsea el contenido de un .m3u/.m3u8: cabecera `#EXTM3U`, directivas
/// `#EXTINF:<segundos>,<Artista - Título>` (+ `# ISRC:` opcional, paridad CLI)
/// seguidas de la ruta del archivo, o líneas sueltas "Artista - Título"/título.
pub fn parse_m3u_content(content: &str) -> Vec<ParsedPlaylistEntry> {
    let mut entries: Vec<ParsedPlaylistEntry> = Vec::new();
    let mut current_title: Option<String> = None;
    let mut current_artist: Option<String> = None;
    let mut current_duration_ms: Option<i64> = None;
    let mut current_isrc: Option<String> = None;

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }

        if let Some(extinf) = line
            .strip_prefix("#EXTINF:")
            .or_else(|| line.strip_prefix("#extinf:"))
        {
            // Formato: #EXTINF:<segundos>,<Artista - Título>
            let (secs_part, label) = match extinf.split_once(',') {
                Some((s, l)) => (s.trim(), l.trim()),
                None => (extinf.trim(), ""),
            };
            current_duration_ms = secs_part
                .parse::<i64>()
                .ok()
                .map(|secs| (secs.max(0)) * 1000);
            let (artist, title) = split_artist_title(label);
            current_artist = artist;
            current_title = if title.is_empty() { None } else { Some(title) };
        } else if let Some(isrc) = line
            .strip_prefix("# ISRC:")
            .or_else(|| line.strip_prefix("#ISRC:"))
        {
            let norm = isrc.trim();
            if !norm.is_empty() {
                current_isrc = Some(norm.to_string());
            }
        } else if line.starts_with('#') {
            // Otra directiva o comentario M3U: ignorar.
            continue;
        } else if looks_like_audio_path(line) {
            // Línea de ruta de archivo: usa los metadatos del #EXTINF previo.
            entries.push(ParsedPlaylistEntry {
                title: current_title.take().unwrap_or_else(|| line.to_string()),
                artist: current_artist.take(),
                duration_ms: current_duration_ms.take(),
                isrc: current_isrc.take(),
                file_path: Some(line.to_string()),
                added_at: None,
            });
        } else {
            // Línea "Artista - Título" o título suelto (M3U sin rutas).
            // Si había un #EXTINF pendiente sin ruta, se emite como entrada propia.
            if let Some(pending_title) = current_title.take() {
                entries.push(ParsedPlaylistEntry {
                    title: pending_title,
                    artist: current_artist.take(),
                    duration_ms: current_duration_ms.take(),
                    isrc: current_isrc.take(),
                    file_path: None,
                    added_at: None,
                });
            }
            let (artist, title) = split_artist_title(line);
            if !title.is_empty() {
                entries.push(ParsedPlaylistEntry {
                    title,
                    artist,
                    duration_ms: None,
                    isrc: None,
                    file_path: None,
                    added_at: None,
                });
            }
            current_title = None;
            current_artist = None;
        }
    }

    // Flush final: un #EXTINF sin línea de ruta al final del archivo.
    if let Some(pending_title) = current_title.take() {
        entries.push(ParsedPlaylistEntry {
            title: pending_title,
            artist: current_artist.take(),
            duration_ms: current_duration_ms.take(),
            isrc: current_isrc.take(),
            file_path: None,
            added_at: None,
        });
    }

    entries
}

/// Divide una línea CSV en campos respetando comillas dobles ("a,b" es un campo).
fn split_csv_line(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();

    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    current.push('"');
                    chars.next();
                } else {
                    in_quotes = false;
                }
            } else {
                current.push(c);
            }
        } else if c == '"' && current.is_empty() {
            in_quotes = true;
        } else if c == ',' {
            fields.push(current.trim().to_string());
            current = String::new();
        } else {
            current.push(c);
        }
    }
    fields.push(current.trim().to_string());
    fields
}

/// Normaliza una cabecera CSV para mapeo de columnas: minúsculas, cualquier
/// secuencia de no-alfanuméricos colapsa a '_' y se recortan los extremos.
/// "Duration (ms)" -> "duration_ms", "Artist Name" -> "artist_name".
fn norm_header(field: &str) -> String {
    let lowered = field.trim().to_lowercase();
    let mut out = String::with_capacity(lowered.len());
    let mut last_underscore = false;
    for c in lowered.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
            last_underscore = false;
        } else if !last_underscore {
            out.push('_');
            last_underscore = true;
        }
    }
    out.trim_matches('_').to_string()
}

/// Parsea el contenido de un .csv. Si la primera fila es una cabecera
/// (contiene title/track/song/artist/...) mapea columnas por nombre
/// (title|track|song|name, artist|author, isrc, duration|duration_ms|duration_s,
/// path|file|file_path|location); si no, asume `title,artist` (formato
/// "Title,Artist" de exportaciones habituales).
pub fn parse_csv_content(content: &str) -> Vec<ParsedPlaylistEntry> {
    let rows: Vec<&str> = content.lines().filter(|l| !l.trim().is_empty()).collect();
    if rows.is_empty() {
        return Vec::new();
    }

    // Detección de cabecera: nombres conocidos en la primera fila.
    let first_fields = split_csv_line(rows[0]);
    let header_keys: Vec<String> = first_fields.iter().map(|f| norm_header(f)).collect();
    let known = [
        "title",
        "track",
        "track_name",
        "song",
        "name",
        "artist",
        "artist_name",
        "author",
        "isrc",
        "duration",
        "duration_ms",
        "duration_s",
        "path",
        "file",
        "file_path",
        "location",
        "added_at",
        "date_added",
        "added",
    ];
    let has_header = header_keys.iter().any(|k| known.contains(&k.as_str()));

    let mut col: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    if has_header {
        for (idx, key) in header_keys.iter().enumerate() {
            // Primera ocurrencia gana (no sobrescribir duplicados).
            col.entry(key.clone()).or_insert(idx);
        }
    }
    // Con cabecera la primera fila son los nombres; sin cabecera, todas son datos.
    let data_rows: &[&str] = if has_header { &rows[1..] } else { &rows[..] };

    let get = |fields: &[String], names: &[&str]| -> Option<String> {
        for n in names {
            if let Some(&idx) = col.get(*n) {
                let v = fields.get(idx).map(|s| s.trim().to_string());
                if let Some(v) = v {
                    if !v.is_empty() {
                        return Some(v);
                    }
                }
            }
        }
        None
    };

    let mut entries = Vec::new();
    for row in data_rows {
        let fields = split_csv_line(row);
        if fields.iter().all(|f| f.is_empty()) {
            continue;
        }

        if has_header {
            let title =
                get(&fields, &["title", "track", "track_name", "song", "name"]).unwrap_or_default();
            if title.is_empty() {
                continue;
            }
            let duration_ms = get(&fields, &["duration_ms"])
                .and_then(|v| v.parse::<i64>().ok())
                .or_else(|| {
                    get(&fields, &["duration", "duration_s"])
                        .and_then(|v| v.parse::<f64>().ok().map(|s| (s.max(0.0) * 1000.0) as i64))
                });
            entries.push(ParsedPlaylistEntry {
                title,
                artist: get(&fields, &["artist", "artist_name", "author"]),
                duration_ms,
                isrc: get(&fields, &["isrc"]),
                file_path: get(&fields, &["path", "file", "file_path", "location"]),
                added_at: get(&fields, &["added_at", "date_added", "added"]).and_then(|v| {
                    crate::services::import_pagination::normalize_optional_added_at(Some(&v))
                }),
            });
        } else {
            // Sin cabecera: title,artist (formato habitual de exportación).
            let title = fields[0].trim().to_string();
            if title.is_empty() {
                continue;
            }
            entries.push(ParsedPlaylistEntry {
                title,
                artist: fields
                    .get(1)
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty()),
                duration_ms: None,
                isrc: None,
                file_path: None,
                added_at: None,
            });
        }
    }

    entries
}

/// Parsea el contenido de un .txt: una pista por línea, en formato
/// "Artista - Título", título suelto, o ruta de archivo de audio.
pub fn parse_txt_content(content: &str) -> Vec<ParsedPlaylistEntry> {
    let mut entries = Vec::new();
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if looks_like_audio_path(line) {
            // Ruta de archivo: título = stem del archivo (sin extensión) o
            // "Artista - Título" si el nombre tiene ese formato.
            let base = line
                .rsplit('/')
                .next()
                .unwrap_or(line)
                .rsplit('\\')
                .next()
                .unwrap_or(line);
            let stem = std::path::Path::new(base)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(base);
            let (artist, title) = split_artist_title(stem);
            entries.push(ParsedPlaylistEntry {
                title: if title.is_empty() {
                    base.to_string()
                } else {
                    title
                },
                artist,
                duration_ms: None,
                isrc: None,
                file_path: Some(line.to_string()),
                added_at: None,
            });
        } else {
            let (artist, title) = split_artist_title(line);
            if !title.is_empty() {
                entries.push(ParsedPlaylistEntry {
                    title,
                    artist,
                    duration_ms: None,
                    isrc: None,
                    file_path: None,
                    added_at: None,
                });
            }
        }
    }
    entries
}

/// Despacha el parseo según la extensión de `file_name`.
/// Soporta .m3u/.m3u8, .csv y .txt (case-insensitive).
pub fn parse_playlist_file(
    file_name: &str,
    content: &str,
) -> Result<Vec<ParsedPlaylistEntry>, String> {
    use crate::ipc_error::{IpcError, IpcErrorCode};

    let ext = std::path::Path::new(file_name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_lowercase())
        .ok_or_else(|| {
            IpcError::new(IpcErrorCode::PlaylistExtensionMissing)
                .with_detail(format!("playlist file without extension: {file_name}"))
                .into_ipc_json("parse_playlist_file")
        })?;

    let entries = match ext.as_str() {
        "m3u" | "m3u8" => parse_m3u_content(content),
        "csv" => parse_csv_content(content),
        "txt" => parse_txt_content(content),
        other => {
            return Err(IpcError::new(IpcErrorCode::PlaylistFormatUnsupported)
                .with_param("ext", other)
                .with_detail(format!(
                    "unsupported playlist extension '.{other}': {file_name}"
                ))
                .into_ipc_json("parse_playlist_file"))
        }
    };

    if entries.is_empty() {
        return Err(IpcError::new(IpcErrorCode::PlaylistFileEmpty)
            .with_detail(format!("no playlist entries found in {file_name}"))
            .into_ipc_json("parse_playlist_file"));
    }

    Ok(entries)
}

/// Nombre de playlist por defecto: stem del archivo ("Mi Lista.m3u8" -> "Mi Lista").
fn default_playlist_name(file_name: &str) -> String {
    std::path::Path::new(file_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Imported Playlist".to_string())
}

/// Tamaño de lote para las consultas `json_each` e inserciones de
/// `playlist_tracks` durante el import de archivos de playlist.
const PLAYLIST_IMPORT_BATCH_CHUNK_SIZE: usize = 500;

/// Consulta batched por ISRC (sargable sobre `idx_tracks_isrc_unique`).
pub const PLAYLIST_IMPORT_MATCH_ISRC_SQL: &str = r#"
SELECT t.isrc, MIN(t.id)
FROM json_each(?) j
JOIN tracks t ON t.isrc = j.value COLLATE NOCASE AND t.isrc IS NOT NULL
GROUP BY t.isrc
"#;

/// Consulta batched por ruta local de `downloads` (sargable sobre `idx_downloads_path`).
pub const PLAYLIST_IMPORT_MATCH_FILE_PATH_SQL: &str = r#"
SELECT d.file_path, MIN(d.track_id)
FROM json_each(?) j
JOIN downloads d ON d.file_path = j.value
GROUP BY d.file_path
"#;

/// Consulta batched por título + artista exactos case-insensitive
/// (sargable sobre `idx_tracks_title_search` e `idx_artists_canonical_name_unique`).
pub const PLAYLIST_IMPORT_MATCH_TITLE_ARTIST_SQL: &str = r#"
SELECT json_extract(j.value, '$.t') AS title_key,
       json_extract(j.value, '$.a') AS artist_key,
       MIN(t.id) AS track_id
FROM json_each(?) j
JOIN tracks t ON t.title = json_extract(j.value, '$.t') COLLATE NOCASE
JOIN track_artists ta ON ta.track_id = t.id
JOIN artists a ON a.id = ta.artist_id
WHERE LOWER(TRIM(a.name)) = json_extract(j.value, '$.a')
GROUP BY title_key, artist_key
"#;

/// Consulta batched por título exacto case-insensitive
/// (sargable sobre `idx_tracks_title_search`).
pub const PLAYLIST_IMPORT_MATCH_TITLE_SQL: &str = r#"
SELECT j.value, MIN(t.id)
FROM json_each(?) j
JOIN tracks t ON t.title = j.value COLLATE NOCASE
GROUP BY j.value
"#;

/// Filas cuyo ISRC o título no están guardados en la forma que buscan las
/// consultas por índice (guiones, espacios sobrantes). Se leen una sola vez por
/// import para que sigan casando como con la comparación `TRIM`/`REPLACE`.
const PLAYLIST_IMPORT_UNNORMALIZED_ISRC_SQL: &str = r#"
SELECT isrc, id FROM tracks
WHERE isrc IS NOT NULL AND isrc <> UPPER(REPLACE(TRIM(isrc), '-', ''))
"#;
const PLAYLIST_IMPORT_UNTRIMMED_TITLE_ARTIST_SQL: &str = r#"
SELECT LOWER(TRIM(t.title)), LOWER(TRIM(a.name)), t.id
FROM tracks t
JOIN track_artists ta ON ta.track_id = t.id
JOIN artists a ON a.id = ta.artist_id
WHERE t.title <> TRIM(t.title)
"#;
const PLAYLIST_IMPORT_UNTRIMMED_TITLE_SQL: &str =
    "SELECT LOWER(TRIM(title)), id FROM tracks WHERE title <> TRIM(title)";

#[derive(Serialize)]
struct TitleArtistLookupKey<'a> {
    t: &'a str,
    a: &'a str,
}

#[derive(Serialize)]
struct ImportedPlaylistTrackRow<'a> {
    t: i64,
    p: i64,
    d: Option<&'a str>,
}

/// Matching batched contra la biblioteca local, preservando exactamente el
/// orden de precedencia y desempate (`MIN(id)`):
/// (1) ISRC exacto (normalizado, paridad migration 0064),
/// (2) `file_path` de `downloads` (misma relación que el export M3U),
/// (3) título + artista exactos case-insensitive,
/// (4) título exacto case-insensitive.
async fn match_entries_to_tracks(
    db: &sqlx::SqlitePool,
    entries: &[ParsedPlaylistEntry],
) -> Result<Vec<Option<i64>>, String> {
    use std::collections::{HashMap, HashSet};

    let mut resolved: Vec<Option<i64>> = vec![None; entries.len()];
    if entries.is_empty() {
        return Ok(resolved);
    }

    // 1. ISRC exacto (normalizado: mayúsculas sin guiones; también incluye el
    //    valor recortado crudo cuando trae guiones para filas legacy).
    let mut isrc_candidates: Vec<String> = Vec::new();
    let mut seen_isrc_candidates: HashSet<String> = HashSet::new();
    let mut entry_norm_isrcs: Vec<Option<String>> = vec![None; entries.len()];
    for (idx, entry) in entries.iter().enumerate() {
        if let Some(raw_isrc) = &entry.isrc {
            let norm = crate::services::track_identity::normalize_isrc(raw_isrc);
            if !norm.is_empty() {
                if seen_isrc_candidates.insert(norm.clone()) {
                    isrc_candidates.push(norm.clone());
                }
                let trimmed = raw_isrc.trim();
                if trimmed.contains('-') && seen_isrc_candidates.insert(trimmed.to_string()) {
                    isrc_candidates.push(trimmed.to_string());
                }
                entry_norm_isrcs[idx] = Some(norm);
            }
        }
    }

    if !isrc_candidates.is_empty() {
        let mut isrc_map: HashMap<String, i64> = HashMap::new();
        for chunk in isrc_candidates.chunks(PLAYLIST_IMPORT_BATCH_CHUNK_SIZE) {
            let payload = serde_json::to_string(chunk)
                .map_err(|e| format!("Failed to serialize ISRC batch: {}", e))?;
            let rows: Vec<(String, i64)> = sqlx::query_as(PLAYLIST_IMPORT_MATCH_ISRC_SQL)
                .bind(&payload)
                .fetch_all(db)
                .await
                .map_err(|e| format!("Database error matching ISRC: {}", e))?;
            for (db_isrc, track_id) in rows {
                let norm = crate::services::track_identity::normalize_isrc(&db_isrc);
                if !norm.is_empty() {
                    isrc_map
                        .entry(norm)
                        .and_modify(|existing| *existing = (*existing).min(track_id))
                        .or_insert(track_id);
                }
            }
        }
        let legacy_rows: Vec<(String, i64)> = sqlx::query_as(PLAYLIST_IMPORT_UNNORMALIZED_ISRC_SQL)
            .fetch_all(db)
            .await
            .map_err(|e| format!("Database error matching ISRC: {}", e))?;
        for (db_isrc, track_id) in legacy_rows {
            isrc_map
                .entry(crate::services::track_identity::normalize_isrc(&db_isrc))
                .and_modify(|existing| *existing = (*existing).min(track_id))
                .or_insert(track_id);
        }
        for (idx, norm_isrc) in entry_norm_isrcs.iter().enumerate() {
            if let Some(norm) = norm_isrc {
                if let Some(&track_id) = isrc_map.get(norm) {
                    resolved[idx] = Some(track_id);
                }
            }
        }
    }

    // 2. Ruta de archivo local (tabla downloads, misma que usa el export M3U).
    let mut path_candidates: Vec<&str> = Vec::new();
    let mut seen_paths: HashSet<&str> = HashSet::new();
    for (idx, entry) in entries.iter().enumerate() {
        if resolved[idx].is_some() {
            continue;
        }
        if let Some(path) = entry.file_path.as_deref() {
            if seen_paths.insert(path) {
                path_candidates.push(path);
            }
        }
    }

    if !path_candidates.is_empty() {
        let mut path_map: HashMap<String, i64> = HashMap::new();
        for chunk in path_candidates.chunks(PLAYLIST_IMPORT_BATCH_CHUNK_SIZE) {
            let payload = serde_json::to_string(chunk)
                .map_err(|e| format!("Failed to serialize file path batch: {}", e))?;
            let rows: Vec<(String, i64)> = sqlx::query_as(PLAYLIST_IMPORT_MATCH_FILE_PATH_SQL)
                .bind(&payload)
                .fetch_all(db)
                .await
                .map_err(|e| format!("Database error matching file path: {}", e))?;
            for (file_path, track_id) in rows {
                path_map
                    .entry(file_path)
                    .and_modify(|existing| *existing = (*existing).min(track_id))
                    .or_insert(track_id);
            }
        }
        for (idx, entry) in entries.iter().enumerate() {
            if resolved[idx].is_some() {
                continue;
            }
            if let Some(path) = entry.file_path.as_deref() {
                if let Some(&track_id) = path_map.get(path) {
                    resolved[idx] = Some(track_id);
                }
            }
        }
    }

    // Precalcular título y artista normalizados solo para entradas aún sin match.
    let mut entry_titles: Vec<Option<String>> = vec![None; entries.len()];
    let mut entry_artists: Vec<Option<String>> = vec![None; entries.len()];
    let mut title_artist_pairs: Vec<(String, String)> = Vec::new();
    let mut seen_title_artists: HashSet<(String, String)> = HashSet::new();

    for (idx, entry) in entries.iter().enumerate() {
        if resolved[idx].is_some() {
            continue;
        }
        let title_norm = entry.title.trim().to_lowercase();
        if title_norm.is_empty() {
            continue;
        }
        if let Some(artist) = &entry.artist {
            let artist_norm = artist.trim().to_lowercase();
            if !artist_norm.is_empty() {
                let pair = (title_norm.clone(), artist_norm.clone());
                if seen_title_artists.insert(pair.clone()) {
                    title_artist_pairs.push(pair);
                }
                entry_artists[idx] = Some(artist_norm);
            }
        }
        entry_titles[idx] = Some(title_norm);
    }

    // 3. Título + artista exactos (case-insensitive).
    if !title_artist_pairs.is_empty() {
        let mut title_artist_map: HashMap<(String, String), i64> = HashMap::new();
        for chunk in title_artist_pairs.chunks(PLAYLIST_IMPORT_BATCH_CHUNK_SIZE) {
            let keys: Vec<TitleArtistLookupKey<'_>> = chunk
                .iter()
                .map(|(t, a)| TitleArtistLookupKey { t, a })
                .collect();
            let payload = serde_json::to_string(&keys)
                .map_err(|e| format!("Failed to serialize title+artist batch: {}", e))?;
            let rows: Vec<(String, String, i64)> =
                sqlx::query_as(PLAYLIST_IMPORT_MATCH_TITLE_ARTIST_SQL)
                    .bind(&payload)
                    .fetch_all(db)
                    .await
                    .map_err(|e| format!("Database error matching title+artist: {}", e))?;
            for (title_key, artist_key, track_id) in rows {
                title_artist_map
                    .entry((title_key, artist_key))
                    .and_modify(|existing| *existing = (*existing).min(track_id))
                    .or_insert(track_id);
            }
        }
        let untrimmed_rows: Vec<(String, String, i64)> =
            sqlx::query_as(PLAYLIST_IMPORT_UNTRIMMED_TITLE_ARTIST_SQL)
                .fetch_all(db)
                .await
                .map_err(|e| format!("Database error matching title+artist: {}", e))?;
        for (title_key, artist_key, track_id) in untrimmed_rows {
            title_artist_map
                .entry((title_key, artist_key))
                .and_modify(|existing| *existing = (*existing).min(track_id))
                .or_insert(track_id);
        }
        for idx in 0..entries.len() {
            if resolved[idx].is_some() {
                continue;
            }
            if let (Some(title_norm), Some(artist_norm)) =
                (entry_titles[idx].as_ref(), entry_artists[idx].as_ref())
            {
                if let Some(&track_id) =
                    title_artist_map.get(&(title_norm.clone(), artist_norm.clone()))
                {
                    resolved[idx] = Some(track_id);
                }
            }
        }
    }

    // 4. Título exacto (case-insensitive).
    let mut title_candidates: Vec<&str> = Vec::new();
    let mut seen_titles: HashSet<&str> = HashSet::new();
    for idx in 0..entries.len() {
        if resolved[idx].is_some() {
            continue;
        }
        if let Some(title_norm) = entry_titles[idx].as_deref() {
            if seen_titles.insert(title_norm) {
                title_candidates.push(title_norm);
            }
        }
    }

    if !title_candidates.is_empty() {
        let mut title_map: HashMap<String, i64> = HashMap::new();
        for chunk in title_candidates.chunks(PLAYLIST_IMPORT_BATCH_CHUNK_SIZE) {
            let payload = serde_json::to_string(chunk)
                .map_err(|e| format!("Failed to serialize title batch: {}", e))?;
            let rows: Vec<(String, i64)> = sqlx::query_as(PLAYLIST_IMPORT_MATCH_TITLE_SQL)
                .bind(&payload)
                .fetch_all(db)
                .await
                .map_err(|e| format!("Database error matching title: {}", e))?;
            for (title_key, track_id) in rows {
                title_map
                    .entry(title_key)
                    .and_modify(|existing| *existing = (*existing).min(track_id))
                    .or_insert(track_id);
            }
        }
        let untrimmed_rows: Vec<(String, i64)> =
            sqlx::query_as(PLAYLIST_IMPORT_UNTRIMMED_TITLE_SQL)
                .fetch_all(db)
                .await
                .map_err(|e| format!("Database error matching title: {}", e))?;
        for (title_key, track_id) in untrimmed_rows {
            title_map
                .entry(title_key)
                .and_modify(|existing| *existing = (*existing).min(track_id))
                .or_insert(track_id);
        }
        for idx in 0..entries.len() {
            if resolved[idx].is_some() {
                continue;
            }
            if let Some(title_norm) = entry_titles[idx].as_deref() {
                if let Some(&track_id) = title_map.get(title_norm) {
                    resolved[idx] = Some(track_id);
                }
            }
        }
    }

    Ok(resolved)
}

/// Núcleo testeable del import FE-6: parsea `content` según la extensión de
/// `file_name`, hace matching contra la biblioteca local y crea la playlist
/// con las pistas enlazadas (posiciones 0..n-1). NO inventa pistas: las
/// entradas sin match se reportan en `unmatched`.
pub async fn import_playlist_from_file_core(
    pool: &sqlx::SqlitePool,
    file_name: &str,
    content: &str,
    name: Option<String>,
    account_id: Option<i64>,
) -> Result<ImportPlaylistFromFileResult, String> {
    let entries = parse_playlist_file(file_name, content)?;

    let playlist_name = name
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| default_playlist_name(file_name));

    // Resolver cuenta destino: la dada (validada), la primera activa, o la primera.
    // playlists.account_id es NOT NULL REFERENCES accounts(id), así que sin
    // cuentas no hay import (error explícito en lugar de FK críptico).
    let resolved_account: Option<(i64,)> = if let Some(aid) = account_id {
        sqlx::query_as("SELECT id FROM accounts WHERE id = ?")
            .bind(aid)
            .fetch_optional(pool)
            .await
            .map_err(|e| format!("Database error resolving account: {}", e))?
    } else {
        let active: Option<(i64,)> =
            sqlx::query_as("SELECT id FROM accounts WHERE is_active = 1 ORDER BY id LIMIT 1")
                .fetch_optional(pool)
                .await
                .map_err(|e| format!("Database error resolving account: {}", e))?;
        match active {
            Some(a) => Some(a),
            None => sqlx::query_as("SELECT id FROM accounts ORDER BY id LIMIT 1")
                .fetch_optional(pool)
                .await
                .map_err(|e| format!("Database error resolving account: {}", e))?,
        }
    };
    let target_account_id = resolved_account.map(|(id,)| id).ok_or_else(|| {
        crate::ipc_error::IpcError::new(crate::ipc_error::IpcErrorCode::PlaylistAccountRequired)
            .with_detail("no configured account available for playlist import")
            .into_ipc_json("import_playlist_from_file_core")
    })?;

    // Matching batched de todas las entradas contra la biblioteca local.
    let resolved_matches = match_entries_to_tracks(pool, &entries).await?;
    let mut matched_tracks: Vec<(i64, Option<String>)> = Vec::new();
    let mut unmatched: Vec<UnmatchedImportedEntry> = Vec::new();
    for (entry, track_id) in entries.iter().zip(resolved_matches) {
        match track_id {
            Some(id) => {
                // PL00 (#153): las repeticiones se conservan. playlist_tracks
                // ya no tiene UNIQUE(playlist_id, track_id) (migration 0064) y
                // el modelo nuevo permite la misma pista dos veces, incluida
                // dos veces dentro del mismo archivo importado.
                matched_tracks.push((id, entry.added_at.clone()));
            }
            None => unmatched.push(UnmatchedImportedEntry {
                title: entry.title.clone(),
                artist: entry.artist.clone(),
            }),
        }
    }

    // Crear playlist + pistas enlazadas en una transacción.
    let service_playlist_id = format!("file_{}", uuid::Uuid::new_v4());
    let track_count = matched_tracks.len() as i64;

    let mut tx = pool
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| format!("Failed to start transaction: {}", e))?;

    let playlist_id: i64 = sqlx::query_scalar(
        r#"
        INSERT INTO playlists (
            account_id, service_playlist_id, name, description, is_public, track_count, created_at
        )
        VALUES (?, ?, ?, NULL, 0, ?, CURRENT_TIMESTAMP)
        RETURNING id
        "#,
    )
    .bind(target_account_id)
    .bind(&service_playlist_id)
    .bind(&playlist_name)
    .bind(track_count)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| format!("Failed to insert imported playlist: {}", e))?;

    let track_rows: Vec<ImportedPlaylistTrackRow<'_>> = matched_tracks
        .iter()
        .enumerate()
        .map(|(idx, (track_id, added_at))| ImportedPlaylistTrackRow {
            t: *track_id,
            p: idx as i64,
            d: added_at.as_deref(),
        })
        .collect();
    for chunk in track_rows.chunks(PLAYLIST_IMPORT_BATCH_CHUNK_SIZE) {
        let payload = serde_json::to_string(chunk)
            .map_err(|e| format!("Failed to serialize imported playlist tracks: {}", e))?;
        sqlx::query(
            r#"
            INSERT INTO playlist_tracks (playlist_id, track_id, position, added_at)
            SELECT ?1, json_extract(j.value, '$.t'), json_extract(j.value, '$.p'),
                   json_extract(j.value, '$.d')
            FROM json_each(?2) j
            ORDER BY CAST(j.key AS INTEGER)
            "#,
        )
        .bind(playlist_id)
        .bind(&payload)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Failed to add imported track to playlist: {}", e))?;
    }

    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit imported playlist: {}", e))?;

    tracing::info!(
        "import_playlist_from_file: '{}' -> playlist {} ({} entradas, {} matched, {} unmatched)",
        file_name,
        playlist_id,
        entries.len(),
        matched_tracks.len(),
        unmatched.len()
    );

    Ok(ImportPlaylistFromFileResult {
        playlist_id,
        playlist_name,
        total_entries: entries.len(),
        matched_count: matched_tracks.len(),
        unmatched,
    })
}

/// FE-6: importa una playlist desde el contenido de un archivo (.m3u/.m3u8,
/// .csv o .txt). El frontend lee el archivo (File API) y envía nombre+contenido;
/// las entradas se enlazan a pistas existentes por ISRC, ruta local o
/// título+artista; las que no se enlacen se reportan (no se inventan).
#[tauri::command]
pub async fn import_playlist_from_file(
    state: State<'_, AppState>,
    file_name: String,
    content: String,
    name: Option<String>,
    account_id: Option<i64>,
) -> Result<ImportPlaylistFromFileResult, String> {
    import_playlist_from_file_core(&state.db, &file_name, &content, name, account_id).await
}

// ============================================================================
// TASK-21 / PL04a (#429): Smart Playlists Rules & Persistence
// ============================================================================

/// Límite máximo de pistas que una smart playlist v2 puede materializar.
pub const SMART_PLAYLIST_MAX_LIMIT: i64 = 10_000;
/// Tamaño de página por defecto del preview (primera página).
pub const SMART_PLAYLIST_DEFAULT_PAGE_SIZE: i64 = 100;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SmartPlaylistRule {
    pub field: String,
    pub operator: String,
    pub value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SmartPlaylistPayload {
    #[serde(default)]
    pub name: Option<String>,
    pub rules: Vec<SmartPlaylistRule>,
    #[serde(default)]
    pub auto_update: Option<bool>,
}

/// Modo de combinación de un grupo de reglas. El nivel superior v1 es `All`
/// (AND plano); v2 permite anidar grupos `Any` sin romper la precedencia.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmartGroupMatch {
    All,
    Any,
}

#[derive(Debug, Clone)]
pub struct SmartRuleGroup {
    pub match_mode: SmartGroupMatch,
    pub nodes: Vec<SmartRuleNode>,
}

#[derive(Debug, Clone)]
pub enum SmartRuleNode {
    Rule(SmartPlaylistRule),
    Group(SmartRuleGroup),
}

#[derive(Debug, Clone)]
pub struct SmartSortSpec {
    pub field: String,
    pub descending: bool,
}

/// Documento de reglas ya versionado. `version == 1` es el AND plano
/// histórico; `version == 2` admite grupos anidados, orden y límite.
#[derive(Debug, Clone)]
pub struct SmartRulesDocument {
    pub version: u32,
    pub root: SmartRuleGroup,
    pub sort: Option<SmartSortSpec>,
    pub limit: Option<i64>,
}

impl Default for SmartRulesDocument {
    fn default() -> Self {
        Self {
            version: 1,
            root: SmartRuleGroup {
                match_mode: SmartGroupMatch::All,
                nodes: Vec::new(),
            },
            sort: None,
            limit: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct SmartPlaylistPreviewTrack {
    pub id: i64,
    pub title: String,
    pub artist_name: Option<String>,
    pub album_name: Option<String>,
    pub duration_ms: Option<i64>,
    pub genre: Option<String>,
    pub release_year: Option<i32>,
    pub play_count: i64,
    pub last_played: Option<String>,
    pub is_favorite: bool,
    pub downloaded: bool,
}

/// Recuento y primera página del resultado de una smart playlist. El recuento
/// ya aplica el límite del documento; `tracks` respeta `offset`/`limit` de
/// paginación además de ese tope.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SmartPlaylistPreview {
    pub count: i64,
    pub offset: i64,
    pub limit: i64,
    pub tracks: Vec<SmartPlaylistPreviewTrack>,
}

/// v1: array de reglas o payload `{rules: [...]}`. Se lee como AND plano y se
/// mantiene la validación laxa histórica (campo/operador desconocidos se
/// ignoran, valores vacíos no filtran).
///
/// v2: objeto versionado
/// ```text
/// {
///   "version": 2,
///   "match": "all",
///   "rules": [
///     {"field": "genre", "operator": "is", "value": "Rock"},
///     {"match": "any", "rules": [
///       {"field": "playCount", "operator": "greaterThan", "value": "10"},
///       {"field": "favorite", "operator": "is", "value": "true"}
///     ]}
///   ],
///   "sort": {"field": "playCount", "direction": "desc"},
///   "limit": 100
/// }
/// ```
/// v2 valida campo/operador contra lista blanca y exige que los valores
/// numéricos/booleanos parseen; todos los valores siguen ligados como
/// parámetros.
pub fn parse_smart_rules_document(rules_json: &str) -> Result<SmartRulesDocument, String> {
    let trimmed = rules_json.trim();
    if trimmed.is_empty() {
        return Ok(SmartRulesDocument::default());
    }
    let value: serde_json::Value = serde_json::from_str(trimmed)
        .map_err(|e| format!("Failed to parse smart playlist rules JSON: {}", e))?;
    match &value {
        serde_json::Value::Array(_) => parse_legacy_rules_value(&value),
        serde_json::Value::Object(map) => {
            if object_looks_like_v2(map) {
                parse_v2_object(map)
            } else {
                parse_legacy_rules_value(&value)
            }
        }
        _ => Err(
            "Smart playlist rules must be a JSON array (v1) or a versioned object (v2)".to_string(),
        ),
    }
}

fn object_looks_like_v2(map: &serde_json::Map<String, serde_json::Value>) -> bool {
    if map
        .get("version")
        .and_then(|v| v.as_u64())
        .map(|v| v >= 2)
        .unwrap_or(false)
    {
        return true;
    }
    if map.contains_key("match") || map.contains_key("sort") || map.contains_key("limit") {
        return true;
    }
    match map.get("rules") {
        Some(serde_json::Value::Array(items)) => items.iter().any(|item| {
            item.as_object()
                .map(|obj| obj.contains_key("rules"))
                .unwrap_or(false)
        }),
        _ => false,
    }
}

fn parse_legacy_rules_value(value: &serde_json::Value) -> Result<SmartRulesDocument, String> {
    let rules: Vec<SmartPlaylistRule> = match value {
        serde_json::Value::Array(_) => serde_json::from_value(value.clone())
            .map_err(|e| format!("Failed to parse smart playlist rules JSON: {}", e))?,
        serde_json::Value::Object(_) => {
            if let Ok(payload) = serde_json::from_value::<SmartPlaylistPayload>(value.clone()) {
                payload.rules
            } else {
                #[derive(Deserialize)]
                struct LoosePayload {
                    rules: Option<Vec<SmartPlaylistRule>>,
                }
                match serde_json::from_value::<LoosePayload>(value.clone()) {
                    Ok(loose) => loose.rules.ok_or_else(|| {
                        "Failed to parse smart playlist rules JSON: missing 'rules'".to_string()
                    })?,
                    Err(_) => {
                        return Err(
                            "Failed to parse smart playlist rules JSON: unrecognized shape"
                                .to_string(),
                        )
                    }
                }
            }
        }
        _ => {
            return Err(
                "Smart playlist rules must be a JSON array (v1) or a versioned object (v2)"
                    .to_string(),
            )
        }
    };

    Ok(SmartRulesDocument {
        version: 1,
        root: SmartRuleGroup {
            match_mode: SmartGroupMatch::All,
            nodes: rules.into_iter().map(SmartRuleNode::Rule).collect(),
        },
        sort: None,
        limit: None,
    })
}

fn parse_v2_object(
    map: &serde_json::Map<String, serde_json::Value>,
) -> Result<SmartRulesDocument, String> {
    let version = map.get("version").and_then(|v| v.as_u64()).unwrap_or(2);
    if version != 2 {
        return Err(format!(
            "Unsupported smart playlist rules version: {}",
            version
        ));
    }

    let root = parse_v2_group(map, true)?;
    let sort = match map.get("sort") {
        None | Some(serde_json::Value::Null) => None,
        Some(value) => Some(parse_smart_sort(value)?),
    };
    let limit = match map.get("limit") {
        None | Some(serde_json::Value::Null) => None,
        Some(value) => Some(parse_smart_limit(value)?),
    };

    Ok(SmartRulesDocument {
        version: 2,
        root,
        sort,
        limit,
    })
}

fn parse_v2_group(
    map: &serde_json::Map<String, serde_json::Value>,
    top_level: bool,
) -> Result<SmartRuleGroup, String> {
    let match_mode = parse_group_match(map.get("match"))?;
    let raw_rules = match map.get("rules") {
        Some(serde_json::Value::Array(items)) => items,
        Some(_) => return Err("Smart playlist 'rules' must be an array".to_string()),
        None => {
            return Err(if top_level {
                "Smart playlist v2 rules JSON must contain a 'rules' array".to_string()
            } else {
                "Smart playlist group must contain a 'rules' array".to_string()
            })
        }
    };

    let mut nodes = Vec::with_capacity(raw_rules.len());
    for raw in raw_rules {
        nodes.push(parse_v2_node(raw)?);
    }
    Ok(SmartRuleGroup { match_mode, nodes })
}

fn parse_v2_node(raw: &serde_json::Value) -> Result<SmartRuleNode, String> {
    let obj = raw
        .as_object()
        .ok_or_else(|| "Smart playlist rule must be a JSON object".to_string())?;
    if obj.contains_key("rules") {
        return Ok(SmartRuleNode::Group(parse_v2_group(obj, false)?));
    }

    let field = obj
        .get("field")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Smart playlist rule requires a string 'field'".to_string())?;
    let operator = obj
        .get("operator")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Smart playlist rule requires a string 'operator'".to_string())?;
    let value = obj
        .get("value")
        .ok_or_else(|| "Smart playlist rule requires a 'value'".to_string())?;
    let value = smart_value_to_string(value)?;

    if canonical_smart_field(field).is_none() {
        return Err(format!("Unsupported smart playlist field: {}", field));
    }
    if canonical_smart_operator(operator).is_none() {
        return Err(format!("Unsupported smart playlist operator: {}", operator));
    }

    Ok(SmartRuleNode::Rule(SmartPlaylistRule {
        field: field.to_string(),
        operator: operator.to_string(),
        value,
    }))
}

fn smart_value_to_string(value: &serde_json::Value) -> Result<String, String> {
    match value {
        serde_json::Value::String(s) => Ok(s.clone()),
        serde_json::Value::Number(n) => Ok(n.to_string()),
        serde_json::Value::Bool(b) => Ok(b.to_string()),
        serde_json::Value::Null => Ok(String::new()),
        _ => Err("Smart playlist rule 'value' must be a string, number or boolean".to_string()),
    }
}

fn parse_group_match(raw: Option<&serde_json::Value>) -> Result<SmartGroupMatch, String> {
    match raw {
        None | Some(serde_json::Value::Null) => Ok(SmartGroupMatch::All),
        Some(value) => {
            let text = value
                .as_str()
                .ok_or_else(|| "Smart playlist 'match' must be a string".to_string())?
                .trim()
                .to_lowercase();
            match text.as_str() {
                "all" | "and" => Ok(SmartGroupMatch::All),
                "any" | "or" => Ok(SmartGroupMatch::Any),
                other => Err(format!("Unsupported smart playlist match mode: {}", other)),
            }
        }
    }
}

fn parse_smart_sort(value: &serde_json::Value) -> Result<SmartSortSpec, String> {
    let obj = value
        .as_object()
        .ok_or_else(|| "Smart playlist 'sort' must be an object".to_string())?;
    let field = obj
        .get("field")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Smart playlist sort requires a string 'field'".to_string())?;
    let canonical = canonical_smart_sort_field(field)
        .ok_or_else(|| format!("Unsupported smart playlist sort field: {}", field))?;

    let descending = match obj.get("direction") {
        None | Some(serde_json::Value::Null) => false,
        Some(value) => {
            let direction = value
                .as_str()
                .ok_or_else(|| "Smart playlist sort 'direction' must be a string".to_string())?
                .trim()
                .to_lowercase();
            match direction.as_str() {
                "asc" | "ascending" => false,
                "desc" | "descending" => true,
                other => {
                    return Err(format!(
                        "Unsupported smart playlist sort direction: {}",
                        other
                    ))
                }
            }
        }
    };

    Ok(SmartSortSpec {
        field: canonical.to_string(),
        descending,
    })
}

fn parse_smart_limit(value: &serde_json::Value) -> Result<i64, String> {
    let limit = value
        .as_i64()
        .ok_or_else(|| "Smart playlist 'limit' must be an integer".to_string())?;
    if !(1..=SMART_PLAYLIST_MAX_LIMIT).contains(&limit) {
        return Err(format!(
            "Smart playlist 'limit' must be between 1 and {}",
            SMART_PLAYLIST_MAX_LIMIT
        ));
    }
    Ok(limit)
}

fn normalize_smart_token(raw: &str) -> String {
    raw.chars()
        .filter(|c| *c != '_' && *c != ' ' && *c != '-')
        .flat_map(|c| c.to_lowercase())
        .collect()
}

fn canonical_smart_field(raw: &str) -> Option<&'static str> {
    match normalize_smart_token(raw).as_str() {
        "genre" => Some("genre"),
        "quality" | "audioquality" => Some("quality"),
        "artist" => Some("artist"),
        "album" => Some("album"),
        "year" | "releaseyear" => Some("year"),
        "service" => Some("service"),
        "haslyrics" => Some("haslyrics"),
        "addeddate" | "dateadded" => Some("addeddate"),
        "title" => Some("title"),
        "duration" | "durationms" => Some("duration"),
        "playcount" | "plays" => Some("playcount"),
        "lastplayed" | "lastplay" => Some("lastplayed"),
        "favorite" | "favourite" | "isfavorite" => Some("favorite"),
        "downloaded" | "isdownloaded" | "downloadstatus" => Some("downloaded"),
        _ => None,
    }
}

fn canonical_smart_sort_field(raw: &str) -> Option<&'static str> {
    match normalize_smart_token(raw).as_str() {
        "title" => Some("title"),
        "artist" => Some("artist"),
        "album" => Some("album"),
        "genre" => Some("genre"),
        "year" | "releaseyear" => Some("year"),
        "duration" | "durationms" => Some("duration"),
        "quality" | "audioquality" => Some("quality"),
        "addeddate" | "dateadded" => Some("addeddate"),
        "playcount" | "plays" => Some("playcount"),
        "lastplayed" | "lastplay" => Some("lastplayed"),
        "favorite" | "favourite" | "isfavorite" => Some("favorite"),
        "downloaded" | "isdownloaded" => Some("downloaded"),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SmartRuleOp {
    Contains,
    Eq,
    Neq,
    Gt,
    Gte,
    Lt,
    Lte,
}

fn canonical_smart_operator(raw: &str) -> Option<SmartRuleOp> {
    match normalize_smart_token(raw).as_str() {
        "contains" | "like" => Some(SmartRuleOp::Contains),
        "is" | "eq" | "equals" | "=" | "==" => Some(SmartRuleOp::Eq),
        "isnot" | "neq" | "notequals" | "!=" => Some(SmartRuleOp::Neq),
        "greaterthan" | "gt" | ">" => Some(SmartRuleOp::Gt),
        "greaterthanorequal" | "greaterthanorequals" | "gte" | ">=" => Some(SmartRuleOp::Gte),
        "lessthan" | "lt" | "<" => Some(SmartRuleOp::Lt),
        "lessthanorequal" | "lessthanorequals" | "lte" | "<=" => Some(SmartRuleOp::Lte),
        _ => None,
    }
}

fn smart_field_allows_op(field: &str, op: SmartRuleOp) -> bool {
    match field {
        "genre" | "quality" | "artist" | "album" | "service" | "title" => {
            matches!(
                op,
                SmartRuleOp::Contains | SmartRuleOp::Eq | SmartRuleOp::Neq
            )
        }
        "haslyrics" | "favorite" | "downloaded" => {
            matches!(op, SmartRuleOp::Eq | SmartRuleOp::Neq)
        }
        "year" | "addeddate" | "duration" | "playcount" | "lastplayed" => matches!(
            op,
            SmartRuleOp::Eq
                | SmartRuleOp::Neq
                | SmartRuleOp::Gt
                | SmartRuleOp::Gte
                | SmartRuleOp::Lt
                | SmartRuleOp::Lte
        ),
        _ => false,
    }
}

fn smart_default_operator(field: &str) -> SmartRuleOp {
    match field {
        "genre" | "quality" | "artist" | "album" | "service" | "title" => SmartRuleOp::Contains,
        _ => SmartRuleOp::Eq,
    }
}

#[derive(Debug, Clone)]
enum SmartBindValue {
    Text(String),
    Int(i64),
}

/// Marcador interno de posición de bind. `QueryBuilder::push_bind` genera su
/// propio placeholder; si el SQL llevara `?` literales el recuento de
/// parámetros se rompe. Los fragmentos se escriben con `?` y se normalizan a
/// este carácter en `SmartSqlFragment::new`.
const SMART_BIND_MARKER: char = '\u{1}';

#[derive(Debug, Clone)]
struct SmartSqlFragment {
    sql: String,
    binds: Vec<SmartBindValue>,
}

impl SmartSqlFragment {
    fn new(sql: impl Into<String>, binds: Vec<SmartBindValue>) -> Self {
        Self {
            sql: sql.into().replace('?', &SMART_BIND_MARKER.to_string()),
            binds,
        }
    }

    fn text(sql: impl Into<String>, value: impl Into<String>) -> Self {
        Self::new(sql, vec![SmartBindValue::Text(value.into())])
    }

    fn int(sql: impl Into<String>, value: i64) -> Self {
        Self::new(sql, vec![SmartBindValue::Int(value)])
    }
}

fn smart_parse_int(value: &str, field: &str, strict: bool) -> Result<i64, String> {
    match value.parse::<i64>() {
        Ok(parsed) => Ok(parsed),
        Err(_) if strict => Err(format!(
            "Smart playlist field '{}' expects an integer value, got '{}'",
            field, value
        )),
        Err(_) => Ok(0),
    }
}

fn smart_parse_bool(value: &str, field: &str, strict: bool) -> Result<bool, String> {
    match value.trim().to_lowercase().as_str() {
        "true" | "1" | "yes" | "on" | "downloaded" | "available" => Ok(true),
        "false" | "0" | "no" | "off" | "not_downloaded" | "missing" => Ok(false),
        _ if strict => Err(format!(
            "Smart playlist field '{}' expects a boolean value, got '{}'",
            field, value
        )),
        _ => Ok(true),
    }
}

/// Compila una regla hoja a SQL con placeholders y binds. `strict` es el modo
/// v2: campo/operador deben existir en la lista blanca y los valores
/// numéricos/booleanos deben parsear. En modo v1 se conserva el
/// comportamiento histórico (ignorar desconocidos, defaults por campo).
fn compile_smart_rule(
    rule: &SmartPlaylistRule,
    strict: bool,
) -> Result<Option<SmartSqlFragment>, String> {
    let field_raw = rule.field.trim();
    let field = match canonical_smart_field(field_raw) {
        Some(field) => field,
        None if strict => return Err(format!("Unsupported smart playlist field: {}", field_raw)),
        None => return Ok(None),
    };

    let value = rule.value.trim().to_string();
    let boolean_field = matches!(field, "haslyrics" | "favorite" | "downloaded");
    if value.is_empty() && !boolean_field {
        return Ok(None);
    }

    let default_op = smart_default_operator(field);
    let op = match canonical_smart_operator(&rule.operator) {
        Some(op) if smart_field_allows_op(field, op) => op,
        Some(_) if strict => {
            return Err(format!(
                "Operator '{}' is not supported for smart playlist field '{}'",
                rule.operator, field_raw
            ))
        }
        None if strict => {
            return Err(format!(
                "Unsupported smart playlist operator: {}",
                rule.operator
            ))
        }
        _ => default_op,
    };

    let fragment = match field {
        "genre" => compile_smart_text_rule("LOWER(COALESCE(t.genre, ''))", op, &value),
        "quality" => compile_smart_text_rule("LOWER(COALESCE(t.audio_quality, ''))", op, &value),
        "artist" => compile_smart_artist_rule(op, &value),
        "album" => compile_smart_album_rule(op, &value),
        "service" => compile_smart_service_rule(op, &value),
        "title" => compile_smart_text_rule("LOWER(t.title)", op, &value),
        "year" => compile_smart_year_rule(op, &value, strict)?,
        "addeddate" => compile_smart_date_rule("t.created_at", op, &value),
        "lastplayed" => compile_smart_date_rule("t.last_played", op, &value),
        "duration" => compile_smart_duration_rule(op, &value, strict)?,
        "playcount" => compile_smart_play_count_rule(op, &value, strict)?,
        "haslyrics" => {
            let is_true = smart_parse_bool(&value, field, strict)?;
            // LY08b (#411): el filtro mira la unión de `lyrics_versions` y
            // `lyrics`; las filas sin texto (instrumentales) no cuentan.
            let exists = crate::services::lyrics_versions::unified_lyrics_exists_sql("t.id", true);
            compile_smart_bool_exists(is_true, op, &exists)
        }
        "favorite" => {
            let is_true = smart_parse_bool(&value, field, strict)?;
            compile_smart_bool_flag(is_true, op, "COALESCE(t.is_favorite, 0)")
        }
        "downloaded" => {
            let is_true = smart_parse_bool(&value, field, strict)?;
            compile_smart_bool_exists(
                is_true,
                op,
                "EXISTS (SELECT 1 FROM downloads d WHERE d.track_id = t.id AND d.file_path IS NOT NULL)",
            )
        }
        _ => return Ok(None),
    };
    Ok(Some(fragment))
}

/// «contains» busca el texto tal cual: `%` y `_` no son comodines.
fn contains_pattern(value: &str) -> String {
    let escaped = value
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_");
    format!("%{escaped}%")
}

fn compile_smart_text_rule(column: &str, op: SmartRuleOp, value: &str) -> SmartSqlFragment {
    let lower = value.to_lowercase();
    match op {
        SmartRuleOp::Eq => SmartSqlFragment::text(format!("({} = ?)", column), lower),
        SmartRuleOp::Neq => {
            SmartSqlFragment::text(format!("({} IS NULL OR {} != ?)", column, column), lower)
        }
        _ => SmartSqlFragment::text(
            format!("({} LIKE ? ESCAPE '\\')", column),
            contains_pattern(&lower),
        ),
    }
}

fn compile_smart_artist_rule(op: SmartRuleOp, value: &str) -> SmartSqlFragment {
    let lower = value.to_lowercase();
    let base = "SELECT 1 FROM track_artists ta JOIN artists a ON a.id = ta.artist_id WHERE ta.track_id = t.id AND LOWER(a.name)";
    match op {
        SmartRuleOp::Eq => SmartSqlFragment::text(format!("EXISTS ({} = ?)", base), lower),
        SmartRuleOp::Neq => SmartSqlFragment::text(format!("NOT EXISTS ({} = ?)", base), lower),
        _ => SmartSqlFragment::text(
            format!("EXISTS ({} LIKE ? ESCAPE '\\')", base),
            contains_pattern(&lower),
        ),
    }
}

fn compile_smart_album_rule(op: SmartRuleOp, value: &str) -> SmartSqlFragment {
    let lower = value.to_lowercase();
    let base = "SELECT 1 FROM albums al2 WHERE al2.id = t.album_id AND LOWER(al2.title)";
    match op {
        SmartRuleOp::Eq => SmartSqlFragment::text(format!("EXISTS ({} = ?)", base), lower),
        SmartRuleOp::Neq => SmartSqlFragment::text(format!("NOT EXISTS ({} = ?)", base), lower),
        _ => SmartSqlFragment::text(
            format!("EXISTS ({} LIKE ? ESCAPE '\\')", base),
            contains_pattern(&lower),
        ),
    }
}

fn compile_smart_service_rule(op: SmartRuleOp, value: &str) -> SmartSqlFragment {
    let lower = value.to_lowercase();
    let base = "SELECT 1 FROM track_sources ts JOIN services s ON s.id = ts.service_id WHERE ts.track_id = t.id AND LOWER(s.name)";
    match op {
        SmartRuleOp::Eq => SmartSqlFragment::text(format!("EXISTS ({} = ?)", base), lower),
        SmartRuleOp::Neq => SmartSqlFragment::text(format!("NOT EXISTS ({} = ?)", base), lower),
        _ => SmartSqlFragment::text(
            format!("EXISTS ({} LIKE ? ESCAPE '\\')", base),
            contains_pattern(&lower),
        ),
    }
}

fn compile_smart_year_rule(
    op: SmartRuleOp,
    value: &str,
    strict: bool,
) -> Result<SmartSqlFragment, String> {
    let year_column = "CAST(SUBSTR(COALESCE(al.release_date, '0000'), 1, 4) AS INTEGER)";
    match op {
        SmartRuleOp::Eq => Ok(SmartSqlFragment::text(
            "(SUBSTR(COALESCE(al.release_date, ''), 1, 4) = ?)",
            value.to_string(),
        )),
        SmartRuleOp::Neq => Ok(SmartSqlFragment::text(
            "(al.release_date IS NULL OR SUBSTR(COALESCE(al.release_date, ''), 1, 4) != ?)",
            value.to_string(),
        )),
        SmartRuleOp::Gt => {
            let year = smart_parse_int(value, "year", strict)?;
            Ok(SmartSqlFragment::int(
                format!("({} > ?)", year_column),
                year,
            ))
        }
        SmartRuleOp::Gte => {
            let year = smart_parse_int(value, "year", strict)?;
            Ok(SmartSqlFragment::int(
                format!("({} >= ?)", year_column),
                year,
            ))
        }
        SmartRuleOp::Lt => {
            let year = smart_parse_int(value, "year", strict)?;
            Ok(SmartSqlFragment::int(
                format!("({} < ? AND {} > 0)", year_column, year_column),
                year,
            ))
        }
        SmartRuleOp::Lte => {
            let year = smart_parse_int(value, "year", strict)?;
            Ok(SmartSqlFragment::int(
                format!("({} <= ? AND {} > 0)", year_column, year_column),
                year,
            ))
        }
        SmartRuleOp::Contains => Ok(SmartSqlFragment::text(
            "(COALESCE(al.release_date, '') LIKE ?)",
            format!("%{}%", value),
        )),
    }
}

fn compile_smart_date_rule(column: &str, op: SmartRuleOp, value: &str) -> SmartSqlFragment {
    match op {
        SmartRuleOp::Eq => {
            SmartSqlFragment::text(format!("(date({}) = date(?))", column), value.to_string())
        }
        SmartRuleOp::Neq => SmartSqlFragment::text(
            format!("({} IS NULL OR date({}) != date(?))", column, column),
            value.to_string(),
        ),
        SmartRuleOp::Gt => {
            SmartSqlFragment::text(format!("(date({}) > date(?))", column), value.to_string())
        }
        SmartRuleOp::Gte => {
            SmartSqlFragment::text(format!("(date({}) >= date(?))", column), value.to_string())
        }
        SmartRuleOp::Lt => {
            SmartSqlFragment::text(format!("(date({}) < date(?))", column), value.to_string())
        }
        SmartRuleOp::Lte => {
            SmartSqlFragment::text(format!("(date({}) <= date(?))", column), value.to_string())
        }
        SmartRuleOp::Contains => SmartSqlFragment::text(
            format!("(COALESCE({}, '') LIKE ?)", column),
            format!("%{}%", value),
        ),
    }
}

fn compile_smart_duration_rule(
    op: SmartRuleOp,
    value: &str,
    strict: bool,
) -> Result<SmartSqlFragment, String> {
    let seconds = smart_parse_int(value, "duration", strict)?;
    if strict && seconds < 0 {
        return Err("Smart playlist field 'duration' must not be negative".to_string());
    }
    let milliseconds = seconds
        .checked_mul(1000)
        .ok_or_else(|| "Smart playlist duration value is too large".to_string())?;
    match op {
        SmartRuleOp::Eq => Ok(SmartSqlFragment::int(
            "((t.duration_ms / 1000) = ?)",
            seconds,
        )),
        SmartRuleOp::Neq => Ok(SmartSqlFragment::int(
            "(t.duration_ms IS NULL OR (t.duration_ms / 1000) != ?)",
            seconds,
        )),
        SmartRuleOp::Gt => Ok(SmartSqlFragment::int("(t.duration_ms > ?)", milliseconds)),
        SmartRuleOp::Gte => Ok(SmartSqlFragment::int("(t.duration_ms >= ?)", milliseconds)),
        SmartRuleOp::Lt => Ok(SmartSqlFragment::int("(t.duration_ms < ?)", milliseconds)),
        SmartRuleOp::Lte => Ok(SmartSqlFragment::int("(t.duration_ms <= ?)", milliseconds)),
        SmartRuleOp::Contains => Ok(SmartSqlFragment::int(
            "((t.duration_ms / 1000) = ?)",
            seconds,
        )),
    }
}

fn compile_smart_play_count_rule(
    op: SmartRuleOp,
    value: &str,
    strict: bool,
) -> Result<SmartSqlFragment, String> {
    let plays = smart_parse_int(value, "playCount", strict)?;
    if strict && plays < 0 {
        return Err("Smart playlist field 'playCount' must not be negative".to_string());
    }
    let sql = match op {
        SmartRuleOp::Eq | SmartRuleOp::Contains => "(t.play_count = ?)",
        SmartRuleOp::Neq => "(t.play_count != ?)",
        SmartRuleOp::Gt => "(t.play_count > ?)",
        SmartRuleOp::Gte => "(t.play_count >= ?)",
        SmartRuleOp::Lt => "(t.play_count < ?)",
        SmartRuleOp::Lte => "(t.play_count <= ?)",
    };
    Ok(SmartSqlFragment::int(sql, plays))
}

fn compile_smart_bool_exists(is_true: bool, op: SmartRuleOp, exists_sql: &str) -> SmartSqlFragment {
    let expect_exists = if op == SmartRuleOp::Neq {
        !is_true
    } else {
        is_true
    };
    let sql = if expect_exists {
        format!("({})", exists_sql)
    } else {
        format!("(NOT {})", exists_sql)
    };
    SmartSqlFragment::new(sql, Vec::new())
}

fn compile_smart_bool_flag(is_true: bool, op: SmartRuleOp, flag_sql: &str) -> SmartSqlFragment {
    let expect_true = if op == SmartRuleOp::Neq {
        !is_true
    } else {
        is_true
    };
    let sql = if expect_true {
        format!("({} = 1)", flag_sql)
    } else {
        format!("({} = 0)", flag_sql)
    };
    SmartSqlFragment::new(sql, Vec::new())
}

fn compile_smart_group(
    group: &SmartRuleGroup,
    strict: bool,
) -> Result<Option<SmartSqlFragment>, String> {
    let mut fragments: Vec<SmartSqlFragment> = Vec::new();
    for node in &group.nodes {
        let compiled = match node {
            SmartRuleNode::Rule(rule) => compile_smart_rule(rule, strict)?,
            SmartRuleNode::Group(nested) => compile_smart_group(nested, strict)?,
        };
        if let Some(fragment) = compiled {
            fragments.push(fragment);
        }
    }

    if fragments.is_empty() {
        return Ok(None);
    }
    if fragments.len() == 1 {
        return Ok(fragments.pop());
    }

    let joiner = match group.match_mode {
        SmartGroupMatch::All => " AND ",
        SmartGroupMatch::Any => " OR ",
    };
    let mut sql = String::from("(");
    let mut binds = Vec::new();
    for (index, fragment) in fragments.into_iter().enumerate() {
        if index > 0 {
            sql.push_str(joiner);
        }
        sql.push_str(&fragment.sql);
        binds.extend(fragment.binds);
    }
    sql.push(')');
    Ok(Some(SmartSqlFragment { sql, binds }))
}

fn apply_smart_document<'a>(
    builder: &mut sqlx::QueryBuilder<'a, sqlx::Sqlite>,
    document: &SmartRulesDocument,
) -> Result<bool, String> {
    let compiled = compile_smart_group(&document.root, document.version >= 2)?;
    let Some(fragment) = compiled else {
        return Ok(false);
    };

    builder.push(" WHERE ");
    push_smart_fragment(builder, fragment)?;
    Ok(true)
}

fn push_smart_fragment<'a>(
    builder: &mut sqlx::QueryBuilder<'a, sqlx::Sqlite>,
    fragment: SmartSqlFragment,
) -> Result<(), String> {
    let mut bindings = fragment.binds.into_iter();
    let mut parts = fragment.sql.split(SMART_BIND_MARKER);
    if let Some(first) = parts.next() {
        builder.push(first);
    }
    for part in parts {
        let binding = bindings.next().ok_or_else(|| {
            "Smart playlist rule has a placeholder without a bound value".to_string()
        })?;
        match binding {
            SmartBindValue::Text(value) => {
                builder.push_bind(value);
            }
            SmartBindValue::Int(value) => {
                builder.push_bind(value);
            }
        }
        builder.push(part);
    }
    if bindings.next().is_some() {
        return Err("Smart playlist rule has a bound value without a placeholder".to_string());
    }
    Ok(())
}

fn smart_order_clause(sort: Option<&SmartSortSpec>) -> String {
    let Some(sort) = sort else {
        return "t.id ASC".to_string();
    };
    let direction = if sort.descending { "DESC" } else { "ASC" };
    let expression = match sort.field.as_str() {
        "title" => "t.title COLLATE NOCASE",
        "artist" => "(SELECT a.name FROM track_artists ta JOIN artists a ON a.id = ta.artist_id WHERE ta.track_id = t.id ORDER BY CASE WHEN ta.role = 'primary' THEN 0 ELSE 1 END, a.name LIMIT 1)",
        "album" => "al.title COLLATE NOCASE",
        "genre" => "t.genre COLLATE NOCASE",
        "year" => "CAST(SUBSTR(COALESCE(al.release_date, '0000'), 1, 4) AS INTEGER)",
        "duration" => "t.duration_ms",
        "quality" => "t.audio_quality COLLATE NOCASE",
        "addeddate" => "t.created_at",
        "playcount" => "t.play_count",
        "lastplayed" => "t.last_played",
        "favorite" => "COALESCE(t.is_favorite, 0)",
        "downloaded" => "CASE WHEN EXISTS (SELECT 1 FROM downloads d WHERE d.track_id = t.id AND d.file_path IS NOT NULL) THEN 1 ELSE 0 END",
        _ => "t.id",
    };
    format!("{} {}, t.id ASC", expression, direction)
}

async fn smart_playlist_count(
    pool: &sqlx::SqlitePool,
    document: &SmartRulesDocument,
) -> Result<i64, String> {
    match document.limit {
        Some(limit) => {
            let mut builder = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
                "SELECT COUNT(*) FROM (SELECT t.id FROM tracks t LEFT JOIN albums al ON al.id = t.album_id",
            );
            if !apply_smart_document(&mut builder, document)? {
                return Ok(0);
            }
            builder.push(" ORDER BY ");
            builder.push(smart_order_clause(document.sort.as_ref()));
            builder.push(" LIMIT ");
            builder.push_bind(limit);
            builder.push(")");
            let count: (i64,) = builder
                .build_query_as()
                .fetch_one(pool)
                .await
                .map_err(|e| format!("Failed to count tracks matching smart rules: {}", e))?;
            Ok(count.0)
        }
        None => {
            let mut builder = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
                "SELECT COUNT(*) FROM tracks t LEFT JOIN albums al ON al.id = t.album_id",
            );
            if !apply_smart_document(&mut builder, document)? {
                return Ok(0);
            }
            let count: (i64,) = builder
                .build_query_as()
                .fetch_one(pool)
                .await
                .map_err(|e| format!("Failed to count tracks matching smart rules: {}", e))?;
            Ok(count.0)
        }
    }
}

/// Recuento puro (contrato histórico y base del preview v2).
pub async fn preview_smart_playlist_count_core(
    pool: &sqlx::SqlitePool,
    rules_json: &str,
) -> Result<i64, String> {
    let document = parse_smart_rules_document(rules_json)?;
    smart_playlist_count(pool, &document).await
}

/// Preview v2: recuento + primera página con el mismo WHERE/ORDER BY que la
/// materialización. `count` ya aplica el `limit` del documento; `offset` y
/// `limit` de la página se recortan además contra ese tope.
pub async fn preview_smart_playlist_core(
    pool: &sqlx::SqlitePool,
    rules_json: &str,
    offset: i64,
    limit: Option<i64>,
) -> Result<SmartPlaylistPreview, String> {
    let count = preview_smart_playlist_count_core(pool, rules_json).await?;
    let document = parse_smart_rules_document(rules_json)?;

    let offset = offset.max(0);
    let page_limit = limit
        .unwrap_or(SMART_PLAYLIST_DEFAULT_PAGE_SIZE)
        .clamp(1, SMART_PLAYLIST_MAX_LIMIT);
    let page_limit = match document.limit {
        Some(max) if offset >= max => 0,
        Some(max) => page_limit.min(max - offset),
        None => page_limit,
    };

    if count == 0 || page_limit == 0 {
        return Ok(SmartPlaylistPreview {
            count,
            offset,
            limit: page_limit,
            tracks: Vec::new(),
        });
    }

    let mut builder = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
        r#"
        SELECT
            t.id,
            t.title,
            (SELECT a.name FROM track_artists ta
             JOIN artists a ON a.id = ta.artist_id
             WHERE ta.track_id = t.id AND ta.role = 'primary'
             LIMIT 1) AS artist_name,
            al.title AS album_name,
            t.duration_ms,
            t.genre,
            t.release_year,
            COALESCE(t.play_count, 0) AS play_count,
            t.last_played,
            COALESCE(t.is_favorite, 0) AS is_favorite,
            EXISTS (SELECT 1 FROM downloads d WHERE d.track_id = t.id AND d.file_path IS NOT NULL) AS downloaded
        FROM tracks t
        LEFT JOIN albums al ON al.id = t.album_id
        "#,
    );
    if !apply_smart_document(&mut builder, &document)? {
        return Ok(SmartPlaylistPreview {
            count,
            offset,
            limit: page_limit,
            tracks: Vec::new(),
        });
    }
    builder.push(" ORDER BY ");
    builder.push(smart_order_clause(document.sort.as_ref()));
    builder.push(" LIMIT ");
    builder.push_bind(page_limit);
    builder.push(" OFFSET ");
    builder.push_bind(offset);

    let tracks: Vec<SmartPlaylistPreviewTrack> = builder
        .build_query_as()
        .fetch_all(pool)
        .await
        .map_err(|e| format!("Failed to preview tracks matching smart rules: {}", e))?;

    Ok(SmartPlaylistPreview {
        count,
        offset,
        limit: page_limit,
        tracks,
    })
}
/// Evalúa el documento y devuelve los ids de pista en el orden/límite del
/// documento. Sin condiciones no materializa nada (una playlist vacía).
async fn evaluate_smart_track_ids<'e>(
    executor: impl sqlx::Executor<'e, Database = sqlx::Sqlite>,
    document: &SmartRulesDocument,
) -> Result<Vec<i64>, String> {
    let mut select_qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
        "SELECT t.id FROM tracks t LEFT JOIN albums al ON al.id = t.album_id",
    );
    let has_cond = apply_smart_document(&mut select_qb, document)?;
    if !has_cond {
        return Ok(Vec::new());
    }
    select_qb.push(" ORDER BY ");
    select_qb.push(smart_order_clause(document.sort.as_ref()));
    if let Some(limit) = document.limit {
        select_qb.push(" LIMIT ");
        select_qb.push_bind(limit);
    }
    select_qb
        .build_query_scalar::<i64>()
        .fetch_all(executor)
        .await
        .map_err(|e| format!("Failed to evaluate smart rules: {}", e))
}

/// Reemplaza la pertenencia materializada de una smart playlist con posiciones
/// contiguas 0..n-1 dentro de la transacción del guardado. `added_at` conserva la
/// fecha de alta de las pistas que ya estaban; las demás entran con la de ahora.
async fn replace_smart_playlist_tracks(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    playlist_id: i64,
    track_ids: &[i64],
    added_at: &std::collections::HashMap<i64, Option<String>>,
) -> Result<(), String> {
    sqlx::query("DELETE FROM playlist_tracks WHERE playlist_id = ?")
        .bind(playlist_id)
        .execute(&mut **tx)
        .await
        .map_err(|e| format!("Failed to clear smart playlist tracks: {}", e))?;
    for (idx, track_id) in track_ids.iter().enumerate() {
        sqlx::query(
            r#"
            INSERT INTO playlist_tracks (playlist_id, track_id, position, added_at)
            VALUES (?, ?, ?, COALESCE(?, CURRENT_TIMESTAMP))
            "#,
        )
        .bind(playlist_id)
        .bind(track_id)
        .bind(idx as i64)
        .bind(added_at.get(track_id).cloned().flatten())
        .execute(&mut **tx)
        .await
        .map_err(|e| format!("Failed to add track to smart playlist: {}", e))?;
    }
    Ok(())
}

async fn fetch_playlist_row(pool: &sqlx::SqlitePool, playlist_id: i64) -> Result<Playlist, String> {
    crate::commands::get_playlists_core(pool)
        .await?
        .into_iter()
        .find(|playlist| playlist.id == playlist_id)
        .ok_or_else(|| format!("Playlist {} not found", playlist_id))
}

pub async fn create_smart_playlist_core(
    pool: &sqlx::SqlitePool,
    name: &str,
    rules_json: &str,
    account_id: Option<i64>,
) -> Result<Playlist, String> {
    let document = parse_smart_rules_document(rules_json)?;
    let track_ids = evaluate_smart_track_ids(pool, &document).await?;

    let playlist_name = if name.trim().is_empty() {
        "Smart Playlist".to_string()
    } else {
        name.trim().to_string()
    };

    let service_playlist_id = format!("smart_{}", uuid::Uuid::new_v4());
    // P-01: una smart playlist es local (sin cuenta, con local_uuid), como las
    // playlists locales de 0110. Con cuenta 1 fija, borrar esa cuenta las
    // borraba todas y sin cuenta 1 no se podían crear. `account_id` se ignora.
    let _ = account_id;
    let local_uuid = uuid::Uuid::new_v4().to_string();
    let track_count = track_ids.len() as i64;

    let mut tx = pool
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| format!("Failed to start transaction: {}", e))?;

    let playlist_id: i64 = sqlx::query_scalar(
        r#"
        INSERT INTO playlists (
            account_id, local_uuid, service_playlist_id, name, description, is_public, track_count, is_smart, rules_json, created_at
        )
        VALUES (NULL, ?, ?, ?, NULL, 0, ?, 1, ?, CURRENT_TIMESTAMP)
        RETURNING id
        "#,
    )
    .bind(&local_uuid)
    .bind(&service_playlist_id)
    .bind(&playlist_name)
    .bind(track_count)
    .bind(rules_json)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| format!("Failed to insert smart playlist: {}", e))?;

    replace_smart_playlist_tracks(&mut tx, playlist_id, &track_ids, &Default::default()).await?;

    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit smart playlist: {}", e))?;

    fetch_playlist_row(pool, playlist_id).await
}

/// Edita una smart playlist existente: valida el documento, re-materializa la
/// pertenencia y persiste nombre/reglas/recuento en la misma transacción. Una
/// playlist que no sea smart (o tenga tombstone) se rechaza.
pub async fn update_smart_playlist_core(
    pool: &sqlx::SqlitePool,
    playlist_id: i64,
    name: Option<&str>,
    rules_json: &str,
) -> Result<Playlist, String> {
    let document = parse_smart_rules_document(rules_json)?;

    let existing: Option<(String, i64)> =
        sqlx::query_as("SELECT name, is_smart FROM playlists WHERE id = ? AND deleted_at IS NULL")
            .bind(playlist_id)
            .fetch_optional(pool)
            .await
            .map_err(|e| format!("Failed to read playlist {}: {}", playlist_id, e))?;

    let Some((current_name, is_smart)) = existing else {
        return Err(format!("Playlist {} not found", playlist_id));
    };
    if is_smart == 0 {
        return Err(format!("Playlist {} is not a smart playlist", playlist_id));
    }

    let playlist_name = match name.map(str::trim).filter(|value| !value.is_empty()) {
        Some(value) => value.to_string(),
        None => current_name,
    };
    let track_ids = evaluate_smart_track_ids(pool, &document).await?;
    let track_count = track_ids.len() as i64;

    let mut tx = pool
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| format!("Failed to start transaction: {}", e))?;

    sqlx::query(
        r#"
        UPDATE playlists
        SET name = ?, rules_json = ?, track_count = ?, updated_at = CURRENT_TIMESTAMP
        WHERE id = ? AND deleted_at IS NULL AND is_smart = 1
        "#,
    )
    .bind(&playlist_name)
    .bind(rules_json)
    .bind(track_count)
    .bind(playlist_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| format!("Failed to update smart playlist: {}", e))?;

    replace_smart_playlist_tracks(&mut tx, playlist_id, &track_ids, &Default::default()).await?;

    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit smart playlist update: {}", e))?;

    fetch_playlist_row(pool, playlist_id).await
}

/// Vuelve a evaluar las reglas guardadas de una smart playlist y pone al día su
/// pertenencia. Devuelve `true` si algo cambió.
///
/// Las reglas miran datos vivos (favoritos, reproducciones, descargas, altas),
/// así que lo materializado al guardar caduca. Si el resultado es el mismo no se
/// escribe nada; si cambia, las pistas que siguen conservan su `added_at`. Una
/// playlist que no es smart, no existe o no tiene condiciones queda intacta.
pub async fn refresh_smart_playlist_core(
    pool: &sqlx::SqlitePool,
    playlist_id: i64,
) -> Result<bool, String> {
    let Some((rules_json, stored_count)) = read_smart_rules(pool, playlist_id).await? else {
        return Ok(false);
    };
    let document = parse_smart_rules_document(&rules_json)?;
    // Sin ninguna condición efectiva las reglas no dicen nada: recalcular
    // vaciaría la lista.
    if !apply_smart_document(&mut sqlx::QueryBuilder::new(""), &document)? {
        return Ok(false);
    }
    // Primera pasada sin bloquear a nadie: lo normal es que no haya cambios.
    let track_ids = evaluate_smart_track_ids(pool, &document).await?;

    let current: Vec<i64> = sqlx::query_scalar(
        "SELECT track_id FROM playlist_tracks WHERE playlist_id = ? ORDER BY position ASC, id ASC",
    )
    .bind(playlist_id)
    .fetch_all(pool)
    .await
    .map_err(|e| format!("Failed to read smart playlist tracks: {}", e))?;
    if current == track_ids && stored_count == track_ids.len() as i64 {
        return Ok(false);
    }

    let mut tx = pool
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| format!("Failed to start transaction: {}", e))?;

    // Si las reglas se editaron mientras se evaluaban, manda esa edición: ella ya
    // materializó su propio resultado.
    match read_smart_rules(&mut *tx, playlist_id).await? {
        Some((rules, _)) if rules == rules_json => {}
        _ => return Ok(false),
    }
    // Lo que se escribe se evalúa con el turno de escritura ya tomado: otro
    // recálculo pudo guardar entretanto un resultado más nuevo que el de arriba.
    let track_ids = evaluate_smart_track_ids(&mut *tx, &document).await?;
    let track_count = track_ids.len() as i64;

    let added_at: std::collections::HashMap<i64, Option<String>> = sqlx::query_as(
        "SELECT track_id, CAST(added_at AS TEXT) FROM playlist_tracks WHERE playlist_id = ?",
    )
    .bind(playlist_id)
    .fetch_all(&mut *tx)
    .await
    .map_err(|e| format!("Failed to read smart playlist tracks: {}", e))?
    .into_iter()
    .collect();

    replace_smart_playlist_tracks(&mut tx, playlist_id, &track_ids, &added_at).await?;
    sqlx::query(
        "UPDATE playlists SET track_count = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?",
    )
    .bind(track_count)
    .bind(playlist_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| format!("Failed to update smart playlist: {}", e))?;

    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit smart playlist refresh: {}", e))?;
    Ok(true)
}

/// Reglas y recuento guardados de una smart playlist viva; `None` si no lo es.
async fn read_smart_rules<'e>(
    executor: impl sqlx::Executor<'e, Database = sqlx::Sqlite>,
    playlist_id: i64,
) -> Result<Option<(String, i64)>, String> {
    sqlx::query_as(
        "SELECT rules_json, COALESCE(track_count, 0) FROM playlists \
         WHERE id = ? AND deleted_at IS NULL AND is_smart = 1 AND rules_json IS NOT NULL",
    )
    .bind(playlist_id)
    .fetch_optional(executor)
    .await
    .map_err(|e| format!("Failed to read playlist {}: {}", playlist_id, e))
}

/// Pone al día todas las smart playlists. La llaman las sincronizaciones al
/// cerrar: un fallo se registra y no cambia el resultado del sync, y una playlist
/// con reglas rotas no impide recalcular las demás. Devuelve cuántas cambiaron.
pub async fn refresh_all_smart_playlists(pool: &sqlx::SqlitePool) -> usize {
    let ids: Vec<i64> = match sqlx::query_scalar(
        "SELECT id FROM playlists \
         WHERE deleted_at IS NULL AND is_smart = 1 AND rules_json IS NOT NULL ORDER BY id",
    )
    .fetch_all(pool)
    .await
    {
        Ok(ids) => ids,
        Err(error) => {
            tracing::warn!(%error, "[smart-playlists] no se pudieron listar para recalcular");
            return 0;
        }
    };
    let mut changed = 0;
    for playlist_id in ids {
        match refresh_smart_playlist_core(pool, playlist_id).await {
            Ok(true) => changed += 1,
            Ok(false) => {}
            Err(error) => {
                tracing::warn!(playlist_id, %error, "[smart-playlists] no se pudo recalcular")
            }
        }
    }
    changed
}

/// Calculate dynamic count of tracks matching smart playlist rules
#[tauri::command]
pub async fn preview_smart_playlist_count(
    state: State<'_, AppState>,
    rules_json: String,
) -> Result<i64, String> {
    preview_smart_playlist_count_core(&state.db, &rules_json).await
}

/// Recuento y primera página del resultado de las reglas, sin persistir nada.
#[tauri::command]
pub async fn preview_smart_playlist(
    state: State<'_, AppState>,
    rules_json: String,
    offset: Option<i64>,
    limit: Option<i64>,
) -> Result<SmartPlaylistPreview, String> {
    preview_smart_playlist_core(&state.db, &rules_json, offset.unwrap_or(0), limit).await
}

/// Edita una smart playlist existente y vuelve a materializar sus pistas.
#[tauri::command]
pub async fn update_smart_playlist(
    state: State<'_, AppState>,
    playlist_id: i64,
    name: Option<String>,
    rules_json: String,
) -> Result<Playlist, String> {
    update_smart_playlist_core(&state.db, playlist_id, name.as_deref(), &rules_json).await
}

/// Create a smart playlist, evaluate its rules against library tracks, and persist it
#[tauri::command]
pub async fn create_smart_playlist(
    state: State<'_, AppState>,
    name: String,
    rules_json: String,
    account_id: Option<i64>,
) -> Result<Playlist, String> {
    create_smart_playlist_core(&state.db, &name, &rules_json, account_id).await
}

#[cfg(test)]
mod playlist_import_parser_tests {
    use super::*;

    #[test]
    fn test_parse_m3u_full() {
        let content = "#EXTM3U\n\
                      #EXTINF:304,Daft Punk - One More Time\n\
                      # ISRC: USUM71100999\n\
                      /music/daft_punk/one_more_time.flac\n\
                      #EXTINF:-12,Bad Duration Artist - Song B\n\
                      /music/song_b.mp3\n\
                      #EXTM3U\n";
        let entries = parse_m3u_content(content);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].title, "One More Time");
        assert_eq!(entries[0].artist.as_deref(), Some("Daft Punk"));
        assert_eq!(entries[0].duration_ms, Some(304_000));
        assert_eq!(entries[0].isrc.as_deref(), Some("USUM71100999"));
        assert_eq!(
            entries[0].file_path.as_deref(),
            Some("/music/daft_punk/one_more_time.flac")
        );
        // Duración negativa se satura a 0*1000.
        assert_eq!(entries[1].duration_ms, Some(0));
        assert_eq!(entries[1].title, "Song B");
    }

    #[test]
    fn test_parse_csv_with_header_and_quotes() {
        let content = "Title,Artist,ISRC,Duration (ms),Path\n\
                       \"Song, With Comma\",Daft Punk,USUM71100999,304000,/music/a.flac\n\
                       Second Song,Other Artist,,,\n";
        let entries = parse_csv_content(content);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].title, "Song, With Comma");
        assert_eq!(entries[0].artist.as_deref(), Some("Daft Punk"));
        assert_eq!(entries[0].isrc.as_deref(), Some("USUM71100999"));
        assert_eq!(entries[0].duration_ms, Some(304_000));
        assert_eq!(entries[0].file_path.as_deref(), Some("/music/a.flac"));
        assert_eq!(entries[1].title, "Second Song");
        assert_eq!(entries[1].duration_ms, None, "duracion no numérica -> None");
        assert!(entries[1].file_path.is_none());
    }

    #[test]
    fn test_parse_txt_one_per_line() {
        let content = "# comentario\n\
                      Artist A - Song A\n\
                      Song B\n\
                      /music/song_c.mp3\n\
                      \n";
        let entries = parse_txt_content(content);
        assert_eq!(entries.len(), 3);
        assert_eq!(
            entries[0].artist.as_deref(),
            Some("Artist A"),
            "la primera línea no debe heredar el título de la siguiente"
        );
        assert_eq!(entries[1].title, "Song B");
        assert_eq!(entries[2].file_path.as_deref(), Some("/music/song_c.mp3"));
        assert_eq!(entries[2].title, "song_c");
    }

    #[test]
    fn test_parse_playlist_file_dispatch_and_errors() {
        let entry = |title: &str, artist: Option<&str>| ParsedPlaylistEntry {
            title: title.to_string(),
            artist: artist.map(str::to_string),
            duration_ms: None,
            isrc: None,
            file_path: None,
            added_at: None,
        };

        // (fichero, contenido, entradas esperadas)
        let valid = [
            ("list.m3u", "#EXTM3U\nA - B\n", vec![entry("B", Some("A"))]),
            ("list.M3U8", "A - B\n", vec![entry("B", Some("A"))]),
            (
                "list.csv",
                "Title,Artist\nA,B\n",
                vec![entry("A", Some("B"))],
            ),
            ("list.txt", "A - B\n", vec![entry("B", Some("A"))]),
        ];
        for (file_name, content, expected) in valid {
            assert_eq!(
                parse_playlist_file(file_name, content),
                Ok(expected),
                "{file_name}"
            );
        }

        // (fichero, contenido, código de error esperado)
        let invalid = [
            (
                "list.json",
                "[]",
                r#"{"code":"PLAYLIST_FORMAT_UNSUPPORTED","params":{"ext":"json"}}"#,
            ),
            (
                "list.txt",
                "   \n# solo comentarios\n",
                r#"{"code":"PLAYLIST_FILE_EMPTY"}"#,
            ),
            ("noext", "A - B", r#"{"code":"PLAYLIST_EXTENSION_MISSING"}"#),
        ];
        for (file_name, content, expected) in invalid {
            assert_eq!(
                parse_playlist_file(file_name, content).unwrap_err(),
                expected,
                "{file_name}"
            );
        }
    }
}

#[cfg(test)]
mod playlist_canonical_command_tests {
    use super::*;

    use sqlx::{Pool, Sqlite};

    async fn migrated_pool() -> Pool<Sqlite> {
        let pool = crate::db::test_migrated_memory_pool().await;
        pool
    }

    async fn seed_account(pool: &Pool<Sqlite>, service: &str, label: &str) -> i64 {
        sqlx::query_scalar(
            "INSERT INTO accounts (service_id, display_name, email)
             SELECT id, ?, ? FROM services WHERE name = ? RETURNING id",
        )
        .bind(label)
        .bind(format!("{label}@example.test"))
        .bind(service)
        .fetch_one(pool)
        .await
        .expect("cuenta")
    }

    async fn seed_remote(
        pool: &Pool<Sqlite>,
        account_id: i64,
        remote_id: &str,
        name: &str,
        track_ids: &[i64],
    ) -> i64 {
        let playlist_id = sqlx::query_scalar(
            "INSERT INTO playlists
                (account_id, service_playlist_id, name, track_count, created_at)
             VALUES (?, ?, ?, ?, datetime('now', '-' || ? || ' seconds')) RETURNING id",
        )
        .bind(account_id)
        .bind(remote_id)
        .bind(name)
        .bind(track_ids.len() as i64)
        .bind(1000 - remote_id.len() as i64)
        .fetch_one(pool)
        .await
        .expect("playlist");
        sqlx::query(
            "INSERT INTO playlist_sources (playlist_id, account_id, service_id, service_playlist_id)
             SELECT ?, ?, service_id, ? FROM accounts WHERE id = ?",
        )
        .bind(playlist_id)
        .bind(account_id)
        .bind(remote_id)
        .bind(account_id)
        .execute(pool)
        .await
        .expect("fuente");
        for (position, track_id) in track_ids.iter().enumerate() {
            sqlx::query(
                "INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?, ?, ?)",
            )
            .bind(playlist_id)
            .bind(track_id)
            .bind(position as i64 + 1)
            .execute(pool)
            .await
            .expect("pista");
        }
        playlist_id
    }

    async fn seed_tracks(pool: &Pool<Sqlite>) -> [i64; 3] {
        let mut ids = [0; 3];
        for (index, slot) in ids.iter_mut().enumerate() {
            *slot =
                sqlx::query_scalar("INSERT INTO tracks (title, isrc) VALUES (?, ?) RETURNING id")
                    .bind(format!("Command track {index}"))
                    .bind(format!("CMD-{}-{index}", uuid::Uuid::new_v4()))
                    .fetch_one(pool)
                    .await
                    .expect("track");
        }
        ids
    }

    #[tokio::test]
    async fn detail_lists_every_canonical_source_and_local_has_none() {
        let pool = migrated_pool().await;
        let spotify = seed_account(&pool, "spotify", "Detail Spotify").await;
        let qobuz = seed_account(&pool, "qobuz", "Detail Qobuz").await;
        let tracks = seed_tracks(&pool).await;
        let primary = seed_remote(
            &pool,
            spotify,
            "detail-sp",
            "Detail",
            &[tracks[0], tracks[1]],
        )
        .await;
        let copy = seed_remote(&pool, qobuz, "detail-qb", "detail", &tracks[..2]).await;
        for playlist_id in [primary, copy] {
            crate::services::playlist_canonical::record_playlist_source_expansion(
                &pool,
                playlist_id,
            )
            .await
            .expect("expansión completa");
        }
        crate::services::playlist_canonical::canonicalize_playlists(&pool)
            .await
            .expect("canonicalización");

        let detail = get_playlist_detail_core(&pool, copy)
            .await
            .expect("detalle")
            .expect("playlist existe");
        assert_eq!(detail.playlist.id, copy);
        assert_eq!(detail.playlist.name, "detail");
        assert!(!detail.is_primary);
        assert_eq!(detail.sources.len(), 2);
        assert_eq!(detail.sources[0].playlist_id, primary);
        assert!(detail.sources[0].is_primary);
        assert!(detail
            .sources
            .iter()
            .any(|source| source.account_id == spotify && source.service_name == "spotify"));
        assert!(detail
            .sources
            .iter()
            .any(|source| source.account_id == qobuz && source.service_name == "qobuz"));

        let local = create_playlist_core(&pool, "Local detail".into(), None)
            .await
            .expect("local");
        let local_detail = get_playlist_detail_core(&pool, local)
            .await
            .expect("detalle local")
            .expect("local existe");
        assert!(local_detail.canonical_id.is_none());
        assert!(local_detail.sources.is_empty());
        assert!(get_playlist_detail_core(&pool, -1)
            .await
            .expect("inexistente")
            .is_none());
    }

    #[tokio::test]
    async fn explicit_expansion_rename_and_remove_keep_membership_in_sync() {
        let pool = migrated_pool().await;
        let account = seed_account(&pool, "qobuz", "Mutation").await;
        let tracks = seed_tracks(&pool).await;
        let first = seed_remote(&pool, account, "mutation-a", "Mutation", &tracks[..2]).await;
        let second = seed_remote(&pool, account, "mutation-b", "mutation", &tracks[..2]).await;

        recompact_playlist_positions(&pool, first)
            .await
            .expect("recompactar primera");
        recompact_playlist_positions(&pool, second)
            .await
            .expect("recompactar segunda");
        for playlist_id in [first, second] {
            assert!(
                crate::services::playlist_canonical::record_playlist_source_expansion(
                    &pool,
                    playlist_id,
                )
                .await
                .expect("expansión completa")
            );
            crate::services::playlist_canonical::canonicalize_playlist(&pool, playlist_id)
                .await
                .expect("canonicalizar tras expansión");
        }
        let first_detail = get_playlist_detail_core(&pool, first)
            .await
            .unwrap()
            .unwrap();
        let second_detail = get_playlist_detail_core(&pool, second)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(first_detail.canonical_id, second_detail.canonical_id);
        assert_eq!(second_detail.sources.len(), 2);

        update_playlist_core(&pool, second, Some("Different".into()), None, None)
            .await
            .expect("renombrar");
        let renamed = get_playlist_detail_core(&pool, second)
            .await
            .unwrap()
            .unwrap();
        assert_ne!(renamed.canonical_id, first_detail.canonical_id);
        assert_eq!(renamed.sources.len(), 1);

        update_playlist_core(&pool, second, Some("Mutation".into()), None, None)
            .await
            .expect("devolver nombre");
        assert_eq!(
            get_playlist_detail_core(&pool, second)
                .await
                .unwrap()
                .unwrap()
                .canonical_id,
            first_detail.canonical_id
        );

        remove_from_playlist_core(
            &pool,
            second,
            &[PlaylistTrackOccurrence {
                track_id: tracks[0],
                position: 1,
            }],
        )
        .await
        .expect("quitar pista");
        let incomplete = get_playlist_detail_core(&pool, second)
            .await
            .unwrap()
            .unwrap();
        assert!(incomplete.canonical_id.is_none());
        let surviving = get_playlist_detail_core(&pool, first)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(surviving.sources.len(), 1);
        assert!(surviving.is_primary);
    }

    #[tokio::test]
    async fn generic_sanitization_never_certifies_provider_expansion() {
        let pool = migrated_pool().await;
        let account = seed_account(&pool, "tidal", "No certification").await;
        let tracks = seed_tracks(&pool).await;
        let first = seed_remote(&pool, account, "uncertified-a", "Pending", &tracks[..2]).await;
        let second = seed_remote(&pool, account, "uncertified-b", "pending", &tracks[..2]).await;

        sanitize_playlists_in_pool(&pool)
            .await
            .expect("sanitización sin certificar");

        assert!(get_playlist_detail_core(&pool, first)
            .await
            .unwrap()
            .unwrap()
            .canonical_id
            .is_none());
        assert!(get_playlist_detail_core(&pool, second)
            .await
            .unwrap()
            .unwrap()
            .canonical_id
            .is_none());
        let pending: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM playlist_sources WHERE expansion_complete IS NULL",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(pending, 2);
    }

    #[tokio::test]
    async fn sanitization_keeps_exact_copies_together_and_disambiguates_only_the_other_content() {
        let pool = migrated_pool().await;
        let account = seed_account(&pool, "spotify", "Sanitize").await;
        let tracks = seed_tracks(&pool).await;
        let first = seed_remote(&pool, account, "sanitize-a", "Mix", &tracks[..2]).await;
        let different =
            seed_remote(&pool, account, "sanitize-c", "MIX", &[tracks[0], tracks[2]]).await;
        let copy = seed_remote(&pool, account, "sanitize-b", " mix ", &tracks[..2]).await;
        let different_copy =
            seed_remote(&pool, account, "sanitize-d", "mix", &[tracks[0], tracks[2]]).await;
        for playlist_id in [first, different, copy, different_copy] {
            crate::services::playlist_canonical::record_playlist_source_expansion(
                &pool,
                playlist_id,
            )
            .await
            .expect("expansión completa");
        }

        let stats = sanitize_playlists_in_pool(&pool)
            .await
            .expect("sanitización global");

        assert_eq!(stats.playlist_names_disambiguated, 2);
        let first_detail = get_playlist_detail_core(&pool, first)
            .await
            .unwrap()
            .unwrap();
        let copy_detail = get_playlist_detail_core(&pool, copy)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(first_detail.canonical_id, copy_detail.canonical_id);
        assert_eq!(copy_detail.sources.len(), 2);
        assert_eq!(copy_detail.playlist.name, " mix ");
        let different_detail = get_playlist_detail_core(&pool, different)
            .await
            .unwrap()
            .unwrap();
        let different_copy_detail = get_playlist_detail_core(&pool, different_copy)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            different_detail.canonical_id,
            different_copy_detail.canonical_id
        );
        assert_eq!(different_detail.sources.len(), 2);
        assert_eq!(different_detail.playlist.name, "MIX (2)");
        assert_eq!(different_copy_detail.playlist.name, "MIX (2)");
    }
}

#[cfg(test)]
mod playlist_manipulation_tests {
    use super::*;
    use sqlx::{Pool, Sqlite};

    async fn setup_pool_with_metadata_tracks() -> (Pool<Sqlite>, Vec<i64>) {
        let pool = crate::db::test_migrated_memory_pool().await;

        let artist_b: i64 =
            sqlx::query_scalar("INSERT INTO artists (name) VALUES ('Beta Artist') RETURNING id")
                .fetch_one(&pool)
                .await
                .unwrap();
        let artist_a: i64 =
            sqlx::query_scalar("INSERT INTO artists (name) VALUES ('Alpha Artist') RETURNING id")
                .fetch_one(&pool)
                .await
                .unwrap();
        let artist_c: i64 =
            sqlx::query_scalar("INSERT INTO artists (name) VALUES ('Gamma Artist') RETURNING id")
                .fetch_one(&pool)
                .await
                .unwrap();

        let album_z: i64 =
            sqlx::query_scalar("INSERT INTO albums (title) VALUES ('Zeta Album') RETURNING id")
                .fetch_one(&pool)
                .await
                .unwrap();
        let album_a: i64 =
            sqlx::query_scalar("INSERT INTO albums (title) VALUES ('Amber Album') RETURNING id")
                .fetch_one(&pool)
                .await
                .unwrap();
        let album_m: i64 =
            sqlx::query_scalar("INSERT INTO albums (title) VALUES ('Mid Album') RETURNING id")
                .fetch_one(&pool)
                .await
                .unwrap();

        let specs = [
            ("Charlie", artist_b, album_z, 300_000_i64),
            ("alpha", artist_c, album_a, 120_000_i64),
            ("Bravo", artist_a, album_m, 240_000_i64),
        ];
        let mut ids = Vec::new();
        for (title, artist_id, album_id, duration_ms) in specs {
            let tid: i64 = sqlx::query_scalar(
                "INSERT INTO tracks (title, album_id, duration_ms) VALUES (?, ?, ?) RETURNING id",
            )
            .bind(title)
            .bind(album_id)
            .bind(duration_ms)
            .fetch_one(&pool)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')",
            )
            .bind(tid)
            .bind(artist_id)
            .execute(&pool)
            .await
            .unwrap();
            ids.push(tid);
        }
        (pool, ids)
    }

    async fn seed_local_playlist(
        pool: &Pool<Sqlite>,
        name: &str,
        entries: &[(i64, &str)],
        is_smart: bool,
    ) -> i64 {
        let local_uuid = uuid::Uuid::new_v4().to_string();
        let pid: i64 = sqlx::query_scalar(
            "INSERT INTO playlists (account_id, service_playlist_id, local_uuid, name, description, track_count, is_smart) \
             VALUES (NULL, 'local_' || ?, ?, ?, 'desc', ?, ?) RETURNING id",
        )
        .bind(&local_uuid)
        .bind(&local_uuid)
        .bind(name)
        .bind(entries.len() as i64)
        .bind(i64::from(is_smart))
        .fetch_one(pool)
        .await
        .unwrap();

        for (pos, (tid, added_at)) in entries.iter().enumerate() {
            sqlx::query(
                "INSERT INTO playlist_tracks (playlist_id, track_id, position, added_at) VALUES (?, ?, ?, ?)",
            )
            .bind(pid)
            .bind(tid)
            .bind(pos as i64)
            .bind(added_at)
            .execute(pool)
            .await
            .unwrap();
        }
        pid
    }

    async fn ordered_track_ids(pool: &Pool<Sqlite>, playlist_id: i64) -> Vec<(i64, i64)> {
        sqlx::query_as(
            "SELECT position, track_id FROM playlist_tracks WHERE playlist_id = ? ORDER BY position ASC, id ASC",
        )
        .bind(playlist_id)
        .fetch_all(pool)
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn clone_playlist_preserves_order_and_duplicate_occurrences() {
        let (pool, tracks) = setup_pool_with_metadata_tracks().await;
        let src = seed_local_playlist(
            &pool,
            "Roadtrip",
            &[
                (tracks[0], "2026-01-01 10:00:00"),
                (tracks[1], "2026-01-02 10:00:00"),
                (tracks[0], "2026-01-03 10:00:00"),
            ],
            false,
        )
        .await;

        let cloned = clone_playlist_core(&pool, src, None).await.expect("clone");
        assert_ne!(cloned.playlist_id, src);
        assert_eq!(cloned.name, "Roadtrip (Copy)");
        assert_eq!(cloned.track_count, 3);
        assert_eq!(
            ordered_track_ids(&pool, cloned.playlist_id).await,
            vec![(0, tracks[0]), (1, tracks[1]), (2, tracks[0])]
        );

        let local_uuid: Option<String> =
            sqlx::query_scalar("SELECT local_uuid FROM playlists WHERE id = ?")
                .bind(cloned.playlist_id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert!(local_uuid.is_some());
    }

    #[tokio::test]
    async fn merge_playlists_append_and_join_with_deduplication() {
        let (pool, tracks) = setup_pool_with_metadata_tracks().await;
        let p1 = seed_local_playlist(
            &pool,
            "Mix A",
            &[
                (tracks[0], "2026-01-01 10:00:00"),
                (tracks[1], "2026-01-02 10:00:00"),
            ],
            false,
        )
        .await;
        let p2 = seed_local_playlist(
            &pool,
            "Mix B",
            &[
                (tracks[1], "2026-01-03 10:00:00"),
                (tracks[2], "2026-01-04 10:00:00"),
            ],
            false,
        )
        .await;

        let joined = merge_playlists_core(
            &pool,
            MergePlaylistsMode::Join,
            &[p1, p2],
            None,
            Some("Combined".to_string()),
            true,
        )
        .await
        .expect("join merge");
        assert_eq!(joined.name, "Combined");
        assert_eq!(joined.track_count, 3);
        assert_eq!(joined.added_count, 3);
        assert_eq!(joined.duplicates_skipped, 1);
        assert_eq!(
            ordered_track_ids(&pool, joined.playlist_id).await,
            vec![(0, tracks[0]), (1, tracks[1]), (2, tracks[2])]
        );

        let appended = merge_playlists_core(
            &pool,
            MergePlaylistsMode::Append,
            &[p2],
            Some(p1),
            None,
            true,
        )
        .await
        .expect("append merge");
        assert_eq!(appended.playlist_id, p1);
        assert_eq!(appended.track_count, 3);
        assert_eq!(appended.added_count, 1);
        assert_eq!(appended.duplicates_skipped, 1);
        assert_eq!(
            ordered_track_ids(&pool, p1).await,
            vec![(0, tracks[0]), (1, tracks[1]), (2, tracks[2])]
        );
    }

    #[tokio::test]
    async fn split_playlist_by_parts_and_track_count_and_rejects_invalid() {
        let (pool, tracks) = setup_pool_with_metadata_tracks().await;
        let src = seed_local_playlist(
            &pool,
            "Long Set",
            &[
                (tracks[0], "2026-01-01 10:00:00"),
                (tracks[1], "2026-01-02 10:00:00"),
                (tracks[2], "2026-01-03 10:00:00"),
                (tracks[0], "2026-01-04 10:00:00"),
                (tracks[1], "2026-01-05 10:00:00"),
            ],
            false,
        )
        .await;

        let by_parts = split_playlist_core(&pool, src, SplitPlaylistMode::ByPartCount, 2, None)
            .await
            .expect("split by part count");
        assert_eq!(by_parts.parts.len(), 2);
        assert_eq!(by_parts.parts[0].name, "Long Set (Part 1/2)");
        assert_eq!(by_parts.parts[0].track_count, 3);
        assert_eq!(by_parts.parts[1].track_count, 2);
        assert_eq!(
            ordered_track_ids(&pool, by_parts.parts[1].playlist_id).await,
            vec![(0, tracks[0]), (1, tracks[1])]
        );

        let by_count = split_playlist_core(
            &pool,
            src,
            SplitPlaylistMode::ByTrackCount,
            2,
            Some("Chunk".to_string()),
        )
        .await
        .expect("split by track count");
        assert_eq!(by_count.parts.len(), 3);
        assert_eq!(by_count.parts[2].name, "Chunk (Part 3/3)");
        assert_eq!(by_count.parts[2].track_count, 1);

        assert!(
            split_playlist_core(&pool, src, SplitPlaylistMode::ByPartCount, 1, None)
                .await
                .is_err()
        );
        assert!(
            split_playlist_core(&pool, src, SplitPlaylistMode::ByPartCount, 6, None)
                .await
                .is_err()
        );
        assert!(
            split_playlist_core(&pool, src, SplitPlaylistMode::ByTrackCount, 5, None)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn sort_playlist_tracks_by_metadata_and_shuffle() {
        let (pool, tracks) = setup_pool_with_metadata_tracks().await;
        // tracks[0]: Charlie / Beta Artist / Zeta Album / 300s
        // tracks[1]: alpha / Gamma Artist / Amber Album / 120s
        // tracks[2]: Bravo / Alpha Artist / Mid Album / 240s
        let pid = seed_local_playlist(
            &pool,
            "Sortable",
            &[
                (tracks[0], "2026-01-03 10:00:00"),
                (tracks[1], "2026-01-01 10:00:00"),
                (tracks[2], "2026-01-02 10:00:00"),
                (tracks[0], "2026-01-04 10:00:00"),
            ],
            false,
        )
        .await;

        sort_playlist_tracks_core(
            &pool,
            pid,
            PlaylistSortBy::Title,
            PlaylistSortDirection::Asc,
        )
        .await
        .expect("sort by title asc");
        assert_eq!(
            ordered_track_ids(&pool, pid).await,
            vec![
                (0, tracks[1]),
                (1, tracks[2]),
                (2, tracks[0]),
                (3, tracks[0])
            ]
        );

        sort_playlist_tracks_core(
            &pool,
            pid,
            PlaylistSortBy::Artist,
            PlaylistSortDirection::Asc,
        )
        .await
        .expect("sort by artist asc");
        assert_eq!(
            ordered_track_ids(&pool, pid).await,
            vec![
                (0, tracks[2]),
                (1, tracks[0]),
                (2, tracks[0]),
                (3, tracks[1])
            ]
        );

        sort_playlist_tracks_core(
            &pool,
            pid,
            PlaylistSortBy::Duration,
            PlaylistSortDirection::Desc,
        )
        .await
        .expect("sort by duration desc");
        assert_eq!(
            ordered_track_ids(&pool, pid).await,
            vec![
                (0, tracks[0]),
                (1, tracks[0]),
                (2, tracks[2]),
                (3, tracks[1])
            ]
        );

        sort_playlist_tracks_core(
            &pool,
            pid,
            PlaylistSortBy::AddedAt,
            PlaylistSortDirection::Asc,
        )
        .await
        .expect("sort by added_at asc");
        assert_eq!(
            ordered_track_ids(&pool, pid).await,
            vec![
                (0, tracks[1]),
                (1, tracks[2]),
                (2, tracks[0]),
                (3, tracks[0])
            ]
        );

        let shuffled = sort_playlist_tracks_core(
            &pool,
            pid,
            PlaylistSortBy::Shuffle,
            PlaylistSortDirection::Asc,
        )
        .await
        .expect("shuffle");
        assert_eq!(shuffled.track_count, 4);
        let rows = ordered_track_ids(&pool, pid).await;
        let positions: Vec<i64> = rows.iter().map(|(p, _)| *p).collect();
        assert_eq!(positions, vec![0, 1, 2, 3]);
        let mut multiset: Vec<i64> = rows.iter().map(|(_, t)| *t).collect();
        multiset.sort();
        let mut expected = vec![tracks[0], tracks[0], tracks[1], tracks[2]];
        expected.sort();
        assert_eq!(multiset, expected);
    }

    #[tokio::test]
    async fn sort_playlist_tracks_returns_previous_order_snapshot_for_undo() {
        let (pool, tracks) = setup_pool_with_metadata_tracks().await;
        // Include duplicate occurrences of tracks[0] at positions 0 and 3.
        let pid = seed_local_playlist(
            &pool,
            "Undoable",
            &[
                (tracks[0], "2026-01-03 10:00:00"),
                (tracks[1], "2026-01-01 10:00:00"),
                (tracks[2], "2026-01-02 10:00:00"),
                (tracks[0], "2026-01-04 10:00:00"),
            ],
            false,
        )
        .await;

        let initial_order = ordered_track_ids(&pool, pid).await;
        let sort_res = sort_playlist_tracks_core(
            &pool,
            pid,
            PlaylistSortBy::Title,
            PlaylistSortDirection::Asc,
        )
        .await
        .expect("sort by title asc");

        assert_eq!(sort_res.track_count, 4);
        assert_eq!(
            sort_res
                .previous_order
                .iter()
                .map(|p| (p.new_position, p.track_id))
                .collect::<Vec<_>>(),
            initial_order
        );
        assert_ne!(ordered_track_ids(&pool, pid).await, initial_order);

        reorder_playlist_tracks_core(&pool, pid, &sort_res.previous_order)
            .await
            .expect("undo via reorder_playlist_tracks_core");
        assert_eq!(ordered_track_ids(&pool, pid).await, initial_order);
    }

    #[tokio::test]
    async fn rejects_smart_and_deleted_playlists_for_in_place_mutations() {
        let (pool, tracks) = setup_pool_with_metadata_tracks().await;
        let smart = seed_local_playlist(
            &pool,
            "Smart Mix",
            &[
                (tracks[0], "2026-01-01 10:00:00"),
                (tracks[1], "2026-01-02 10:00:00"),
            ],
            true,
        )
        .await;
        let regular = seed_local_playlist(
            &pool,
            "Regular",
            &[(tracks[2], "2026-01-03 10:00:00")],
            false,
        )
        .await;

        assert!(sort_playlist_tracks_core(
            &pool,
            smart,
            PlaylistSortBy::Title,
            PlaylistSortDirection::Asc
        )
        .await
        .is_err());

        assert!(merge_playlists_core(
            &pool,
            MergePlaylistsMode::Append,
            &[regular],
            Some(smart),
            None,
            false
        )
        .await
        .is_err());

        sqlx::query("UPDATE playlists SET deleted_at = CURRENT_TIMESTAMP WHERE id = ?")
            .bind(regular)
            .execute(&pool)
            .await
            .unwrap();

        assert!(clone_playlist_core(&pool, regular, None).await.is_err());
        assert!(
            split_playlist_core(&pool, regular, SplitPlaylistMode::ByPartCount, 2, None)
                .await
                .is_err()
        );
        assert!(sort_playlist_tracks_core(
            &pool,
            regular,
            PlaylistSortBy::Title,
            PlaylistSortDirection::Asc
        )
        .await
        .is_err());
        assert!(merge_playlists_core(
            &pool,
            MergePlaylistsMode::Append,
            &[smart],
            Some(regular),
            None,
            false
        )
        .await
        .is_err());
    }
}
