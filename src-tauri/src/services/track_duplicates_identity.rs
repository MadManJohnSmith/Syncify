//! Fusión de un grupo propuesto por la puerta de identidad (#779). Es un
//! submódulo de `track_duplicates`: el registro y sus ítems se escriben allí.
//!
//! Además de lo que mueve cualquier fusión, la fila que queda recibe:
//!
//!   * **se mueve**: cola y derechos de descarga, escuchas, cola del
//!     reproductor, letras, apariciones en playlists y revisiones;
//!   * **se copia**: artistas, créditos, ledger de ediciones, marcas de letras
//!     y los álbumes de la fila plegada (`track_album_links`);
//!   * **se combina**: favorito, reproducciones, fechas de alta y los
//!     metadatos que tenía vacíos.
//!
//! La fila plegada no se borra. Conserva lo que no cabe en el destino por una
//! clave única (segunda descarga, letra del mismo formato) y deja de contar
//! como pista por [`super::not_merged_sql`].
//!
//! El ledger es lo que evita que el siguiente sync recree el duplicado: cada
//! fuente de la fila plegada, se haya movido o retirado, queda enlazada a la
//! fila que queda (`enrichment.rs::resolver_identidad_de_item`).

use super::*;

/// Lo que la fusión por identidad mueve además de [`super::MOVED_TABLES`].
pub(super) const IDENTITY_TABLES: &[MovedTable] = &[
    MovedTable {
        name: "download_queue",
        // Con el destino ya encolado, la segunda petición sobra.
        conflict_sql: Some(
            "SELECT t.rowid FROM download_queue s
             JOIN download_queue t
               ON t.track_id = ?2 AND t.status IN ('queued', 'downloading')
             WHERE s.rowid = ?1 AND s.status IN ('queued', 'downloading')",
        ),
        on_conflict: OnConflict::Absorb,
    },
    MovedTable {
        name: "download_entitlements",
        conflict_sql: Some(
            "SELECT t.rowid FROM download_entitlements s
             JOIN download_entitlements t
               ON t.track_id = ?2
              AND t.service_name = s.service_name
              AND t.account_id = s.account_id
             WHERE s.rowid = ?1",
        ),
        on_conflict: OnConflict::Keep,
    },
    MovedTable {
        name: "playback_listens",
        conflict_sql: None,
        on_conflict: OnConflict::Keep,
    },
    MovedTable {
        name: "player_queue_entries",
        conflict_sql: None,
        on_conflict: OnConflict::Keep,
    },
    MovedTable {
        name: "lyrics",
        conflict_sql: Some(
            "SELECT t.rowid FROM lyrics s
             JOIN lyrics t ON t.track_id = ?2 AND t.format = s.format
             WHERE s.rowid = ?1",
        ),
        on_conflict: OnConflict::Keep,
    },
    MovedTable {
        name: "lyrics_versions",
        conflict_sql: Some(
            "SELECT t.rowid FROM lyrics_versions s
             JOIN lyrics_versions t
               ON t.track_id = ?2
              AND t.provider_id = s.provider_id
              AND t.language = s.language
              AND t.format = s.format
              AND t.content_hash = s.content_hash
             WHERE s.rowid = ?1",
        ),
        on_conflict: OnConflict::Keep,
    },
    MovedTable {
        name: "track_appearances",
        conflict_sql: Some(
            "SELECT t.rowid FROM track_appearances s
             JOIN track_appearances t
               ON t.track_id = ?2 AND t.playlist_source_id = s.playlist_source_id
             WHERE s.rowid = ?1",
        ),
        on_conflict: OnConflict::Absorb,
    },
    MovedTable {
        name: "library_signal_decisions",
        conflict_sql: Some(
            "SELECT t.rowid FROM library_signal_decisions s
             JOIN library_signal_decisions t
               ON t.track_id = ?2 AND t.code = s.code AND t.evidence = s.evidence
             WHERE s.rowid = ?1",
        ),
        on_conflict: OnConflict::Absorb,
    },
    MovedTable {
        name: "metadata_reviews",
        conflict_sql: Some(
            "SELECT t.rowid FROM metadata_reviews s
             JOIN metadata_reviews t
               ON t.track_id = ?2 AND t.field = s.field
              AND t.service_id = s.service_id AND t.status = 'pending'
             WHERE s.rowid = ?1 AND s.status = 'pending'",
        ),
        on_conflict: OnConflict::Keep,
    },
    MovedTable {
        name: "track_identity_review_candidates",
        conflict_sql: Some(
            "SELECT t.rowid FROM track_identity_review_candidates s
             JOIN track_identity_review_candidates t
               ON t.track_id = ?2 AND t.review_id = s.review_id
             WHERE s.rowid = ?1",
        ),
        on_conflict: OnConflict::Absorb,
    },
];

/// Tablas que solo reciben copias o cambios de columnas.
pub(super) const IDENTITY_WRITTEN_TABLES: &[&str] = &[
    "tracks",
    "track_artists",
    "track_credits",
    "edition_provider_items",
    "edition_item_tracks",
    "lyrics_deletion_marks",
    "lyrics_restored_formats",
    "track_album_links",
];

/// Fuentes de la fila plegada antes de moverlas.
pub(super) type ProviderItems = Vec<(i64, String)>;

/// La fecha de alta más antigua de las dos filas.
const EARLIEST_ADDED_AT: &str = "CASE WHEN t.added_at IS NULL THEN o.added_at \
     WHEN o.added_at IS NULL THEN t.added_at ELSE MIN(t.added_at, o.added_at) END";

/// Lo que hay que combinar mientras las filas del origen siguen en su sitio:
/// después de moverlas, las que chocan ya se han retirado.
pub(super) async fn before_move(
    conn: &mut SqliteConnection,
    merge_id: i64,
    source: i64,
    target: i64,
) -> Result<ProviderItems, TrackMergeError> {
    let items: ProviderItems = sqlx::query_as(
        "SELECT service_id, service_track_id FROM track_sources WHERE track_id = ? ORDER BY id",
    )
    .bind(source)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_error("track merge source lookup failed"))?;

    let memberships: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT s.id, t.id FROM library_memberships s
         JOIN library_memberships t
           ON t.track_id = ?2
          AND t.account_id = s.account_id
          AND t.collection_type = s.collection_type
          AND ifnull(t.collection_id, -1) = ifnull(s.collection_id, -1)
         WHERE s.track_id = ?1",
    )
    .bind(source)
    .bind(target)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_error("track merge membership lookup failed"))?;
    for (source_row, target_row) in memberships {
        // Una pertenencia viva no puede quedar oculta tras otra en cuarentena.
        let live: bool = sqlx::query_scalar(
            "SELECT NOT EXISTS (SELECT 1 FROM sync_quarantine WHERE membership_id = ?)",
        )
        .bind(source_row)
        .fetch_one(&mut *conn)
        .await
        .map_err(db_error("track merge quarantine lookup failed"))?;
        if live {
            absorb_quarantine(conn, merge_id, target_row, source_row).await?;
        }
        update_row(
            conn,
            merge_id,
            "library_memberships",
            (target_row, source_row),
            &[
                ("added_at", EARLIEST_ADDED_AT),
                (
                    "provider_item",
                    "COALESCE(t.provider_item, o.provider_item)",
                ),
            ],
        )
        .await?;
    }

    let entries: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT s.id, t.id FROM library_entries s
         JOIN library_entries t ON t.track_id = ?2 AND t.account_id = s.account_id
         WHERE s.track_id = ?1",
    )
    .bind(source)
    .bind(target)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_error("track merge entry lookup failed"))?;
    for (source_row, target_row) in entries {
        update_row(
            conn,
            merge_id,
            "library_entries",
            (target_row, source_row),
            &[
                (
                    "is_liked",
                    "MAX(COALESCE(t.is_liked, 0), COALESCE(o.is_liked, 0))",
                ),
                ("is_purchased", "MAX(t.is_purchased, o.is_purchased)"),
                ("added_at", EARLIEST_ADDED_AT),
            ],
        )
        .await?;
    }

    // Solo puede haber una versión de letra fijada por pista: manda la del
    // destino y la del origen llega sin fijar.
    let pinned: Vec<i64> = sqlx::query_scalar(
        "SELECT id FROM lyrics_versions
         WHERE track_id = ?1 AND pinned_at IS NOT NULL
           AND EXISTS (SELECT 1 FROM lyrics_versions
                       WHERE track_id = ?2 AND pinned_at IS NOT NULL)",
    )
    .bind(source)
    .bind(target)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_error("track merge pinned lyrics lookup failed"))?;
    for row in pinned {
        update_row(
            conn,
            merge_id,
            "lyrics_versions",
            (row, row),
            &[("pinned_at", "NULL")],
        )
        .await?;
    }

    Ok(items)
}

/// Copias, ledger y metadatos, con las filas ya movidas.
pub(super) async fn after_move(
    conn: &mut SqliteConnection,
    merge_id: i64,
    source: i64,
    target: i64,
    items: &ProviderItems,
) -> Result<(), TrackMergeError> {
    // Un artista que el destino no acredita entra; si ya tiene principal, como
    // invitado, para no cambiar el nombre que muestra la biblioteca.
    insert_rows(
        conn,
        merge_id,
        "track_artists",
        "INSERT OR IGNORE INTO track_artists (track_id, artist_id, role)
         SELECT ?1, s.artist_id,
                CASE WHEN s.role = 'primary' AND EXISTS (
                         SELECT 1 FROM track_artists p
                         WHERE p.track_id = ?1 AND p.role = 'primary')
                     THEN 'featured' ELSE s.role END
         FROM track_artists s
         WHERE s.track_id = ?2
           AND NOT EXISTS (SELECT 1 FROM track_artists t
                           WHERE t.track_id = ?1 AND t.artist_id = s.artist_id)
         RETURNING rowid",
        (target, source),
    )
    .await?;
    insert_rows(
        conn,
        merge_id,
        "track_credits",
        "INSERT OR IGNORE INTO track_credits (track_id, artist_id, role)
         SELECT ?1, artist_id, role FROM track_credits WHERE track_id = ?2
         RETURNING rowid",
        (target, source),
    )
    .await?;
    insert_rows(
        conn,
        merge_id,
        "lyrics_deletion_marks",
        "INSERT OR IGNORE INTO lyrics_deletion_marks (track_id, format)
         SELECT ?1, m.format FROM lyrics_deletion_marks m
         WHERE m.track_id = ?2
           AND NOT EXISTS (SELECT 1 FROM lyrics l
                           WHERE l.track_id = ?1 AND l.format = m.format)
         RETURNING rowid",
        (target, source),
    )
    .await?;
    insert_rows(
        conn,
        merge_id,
        "lyrics_restored_formats",
        "INSERT OR IGNORE INTO lyrics_restored_formats (track_id, format)
         SELECT ?1, format FROM lyrics_restored_formats WHERE track_id = ?2
         RETURNING rowid",
        (target, source),
    )
    .await?;

    link_ledger(conn, merge_id, source, target, items).await?;
    combine_tracks(conn, merge_id, source, target).await?;

    // Después de `combine_tracks`: un destino sin álbum ya ha heredado el del
    // origen y no necesita enlace.
    insert_rows(
        conn,
        merge_id,
        "track_album_links",
        "INSERT OR IGNORE INTO track_album_links (track_id, album_id, track_number, disc_number)
         SELECT ?1, x.album_id, x.track_number, x.disc_number
         FROM (SELECT album_id, track_number, disc_number FROM tracks
                WHERE id = ?2 AND album_id IS NOT NULL
               UNION ALL
               SELECT album_id, track_number, disc_number FROM track_album_links
                WHERE track_id = ?2) x
         WHERE x.album_id IS NOT (SELECT album_id FROM tracks WHERE id = ?1)
         RETURNING rowid",
        (target, source),
    )
    .await
}

/// Enlaza en el ledger de ediciones el destino con todo ítem de proveedor que
/// era del origen.
async fn link_ledger(
    conn: &mut SqliteConnection,
    merge_id: i64,
    source: i64,
    target: i64,
    items: &ProviderItems,
) -> Result<(), TrackMergeError> {
    insert_rows(
        conn,
        merge_id,
        "edition_item_tracks",
        "INSERT OR IGNORE INTO edition_item_tracks
             (item_id, track_id, validation_status, provenance)
         SELECT item_id, ?1, validation_status, provenance
         FROM edition_item_tracks WHERE track_id = ?2
         RETURNING rowid",
        (target, source),
    )
    .await?;
    // Un ítem enlazado a dos pistas es una contradicción para el sync.
    let links: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT s.rowid, t.rowid FROM edition_item_tracks s
         JOIN edition_item_tracks t ON t.item_id = s.item_id AND t.track_id = ?2
         WHERE s.track_id = ?1",
    )
    .bind(source)
    .bind(target)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_error("track merge ledger lookup failed"))?;
    for (row_id, conflict) in links {
        absorb_row(conn, merge_id, "edition_item_tracks", row_id, conflict).await?;
    }

    for (service_id, service_track_id) in items {
        let item: Option<i64> = sqlx::query_scalar(
            "INSERT OR IGNORE INTO edition_provider_items
                 (service_id, service_track_id, evidence_status, provenance)
             VALUES (?, ?, 'observed', 'identity_merge') RETURNING rowid",
        )
        .bind(service_id)
        .bind(service_track_id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db_error("track merge ledger item failed"))?;
        if let Some(row_id) = item {
            record_inserted(conn, merge_id, "edition_provider_items", row_id).await?;
        }
        // Un enlace previo a una tercera pista es evidencia ajena: no se toca.
        let link: Option<i64> = sqlx::query_scalar(
            "INSERT OR IGNORE INTO edition_item_tracks
                 (item_id, track_id, validation_status, provenance)
             SELECT i.id, ?1, 'verified', 'identity_merge'
             FROM edition_provider_items i
             WHERE i.service_id = ?2 AND i.service_track_id = ?3
               AND NOT EXISTS (SELECT 1 FROM edition_item_tracks x WHERE x.item_id = i.id)
             RETURNING rowid",
        )
        .bind(target)
        .bind(service_id)
        .bind(service_track_id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db_error("track merge ledger link failed"))?;
        if let Some(row_id) = link {
            record_inserted(conn, merge_id, "edition_item_tracks", row_id).await?;
        }
    }
    Ok(())
}

/// El destino completa sus huecos y suma favorito y reproducciones; el origen
/// las pierde para no contarse dos veces.
async fn combine_tracks(
    conn: &mut SqliteConnection,
    merge_id: i64,
    source: i64,
    target: i64,
) -> Result<(), TrackMergeError> {
    /// Columnas que el destino solo toma si las tiene vacías.
    const FILL: &[&str] = &[
        "album_id",
        "track_number",
        "disc_number",
        "musicbrainz_id",
        "acoustid_fingerprint",
        "genre",
        "subgenre",
        "release_year",
        "record_label",
        "bpm",
        "musical_key",
        "energy",
        "danceability",
        "valence",
        "acousticness",
        "instrumentalness",
        "tempo_confidence",
        "tempo_source",
        "tempo_analyzed_at",
        "loudness",
        "replaygain_track_gain",
        "replaygain_track_peak",
        "replaygain_album_gain",
        "replaygain_album_peak",
        "popularity",
        "preview_url",
        "spotify_id",
        "qobuz_id",
        "audio_quality",
        "display_title",
        "source_title",
    ];
    let filled: Vec<(&str, String)> = FILL
        .iter()
        .map(|column| {
            (
                *column,
                format!("COALESCE(NULLIF(t.{column}, ''), o.{column})"),
            )
        })
        .collect();
    let mut columns: Vec<(&str, &str)> = filled
        .iter()
        .map(|(column, expr)| (*column, expr.as_str()))
        .collect();
    columns.extend([
        (
            "explicit",
            "CASE WHEN o.explicit = 1 THEN 1 ELSE t.explicit END",
        ),
        // La decisión local del destino (0163, ya combinada) manda.
        (
            "is_favorite",
            "COALESCE((SELECT f.is_favorite FROM favorite_local_overrides f \
              WHERE f.entity_type = 'track' AND f.entity_id = t.id), \
              MAX(t.is_favorite, o.is_favorite))",
        ),
        (
            "favorite_at",
            "CASE WHEN EXISTS (SELECT 1 FROM favorite_local_overrides f \
              WHERE f.entity_type = 'track' AND f.entity_id = t.id AND f.is_favorite = 0) \
             THEN NULL \
             WHEN t.favorite_at IS NULL THEN o.favorite_at \
             WHEN o.favorite_at IS NULL THEN t.favorite_at \
             ELSE MIN(t.favorite_at, o.favorite_at) END",
        ),
        ("play_count", "t.play_count + o.play_count"),
        (
            "last_played",
            "CASE WHEN t.last_played IS NULL THEN o.last_played \
             WHEN o.last_played IS NULL THEN t.last_played \
             ELSE MAX(t.last_played, o.last_played) END",
        ),
    ]);
    update_row(conn, merge_id, "tracks", (target, source), &columns).await?;
    update_row(
        conn,
        merge_id,
        "tracks",
        (source, source),
        &[
            ("is_favorite", "0"),
            ("favorite_at", "NULL"),
            ("play_count", "0"),
        ],
    )
    .await
}

/// Cambia columnas de la fila `rows.0` (`t`), leyendo de `rows.1` (`o`), y
/// registra solo las que cambian de valor.
async fn update_row(
    conn: &mut SqliteConnection,
    merge_id: i64,
    table: &str,
    rows: (i64, i64),
    columns: &[(&str, &str)],
) -> Result<(), TrackMergeError> {
    let (row_id, other_id) = rows;
    let before = parse_object(&require_snapshot(conn, table, row_id).await?)?;
    let assignments = columns
        .iter()
        .map(|(column, expr)| format!("{column} = {expr}"))
        .collect::<Vec<_>>()
        .join(", ");
    sqlx::query(&format!(
        "UPDATE {table} AS t SET {assignments} FROM {table} AS o
         WHERE t.rowid = ?1 AND o.rowid = ?2"
    ))
    .bind(row_id)
    .bind(other_id)
    .execute(&mut *conn)
    .await
    .map_err(db_error("track merge row update failed"))?;
    let after = parse_object(&require_snapshot(conn, table, row_id).await?)?;

    let mut old = Map::new();
    let mut new = Map::new();
    for (column, _) in columns {
        if before.get(*column) != after.get(*column) {
            old.insert(
                column.to_string(),
                before.get(*column).cloned().unwrap_or(Value::Null),
            );
            new.insert(
                column.to_string(),
                after.get(*column).cloned().unwrap_or(Value::Null),
            );
        }
    }
    if new.is_empty() {
        return Ok(());
    }
    record_item(
        conn,
        merge_id,
        NewItem {
            table_name: table,
            row_id,
            action: "updated",
            before_json: &Value::Object(old).to_string(),
            after_json: Some(&Value::Object(new).to_string()),
            conflict_row_id: None,
        },
    )
    .await
}

/// Ejecuta un `INSERT … RETURNING rowid` con (?1, ?2) = `binds` y registra
/// cada fila creada.
async fn insert_rows(
    conn: &mut SqliteConnection,
    merge_id: i64,
    table: &str,
    sql: &str,
    binds: (i64, i64),
) -> Result<(), TrackMergeError> {
    let row_ids: Vec<i64> = sqlx::query_scalar(sql)
        .bind(binds.0)
        .bind(binds.1)
        .fetch_all(&mut *conn)
        .await
        .map_err(db_error("track merge row copy failed"))?;
    for row_id in row_ids {
        record_inserted(conn, merge_id, table, row_id).await?;
    }
    Ok(())
}

async fn record_inserted(
    conn: &mut SqliteConnection,
    merge_id: i64,
    table: &str,
    row_id: i64,
) -> Result<(), TrackMergeError> {
    let after = require_snapshot(conn, table, row_id).await?;
    record_item(
        conn,
        merge_id,
        NewItem {
            table_name: table,
            row_id,
            action: "inserted",
            before_json: "{}",
            after_json: Some(&after),
            conflict_row_id: None,
        },
    )
    .await
}
