//! Clústeres y fusión reversible (107a, #446) contra el esquema real: todas
//! las migraciones sobre `:memory:` y, para el upgrade, el migrador truncado
//! en 0130 con un catálogo ya escrito antes de aplicar 0131.

use std::borrow::Cow;

use sqlx::migrate::Migrator;
use sqlx::sqlite::SqlitePoolOptions;
use sqlx::{Pool, Sqlite};

use super::*;

const MIGRATOR: Migrator = sqlx::migrate!("./migrations");

async fn pool_through(max_version: Option<i64>) -> Pool<Sqlite> {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("pool :memory:");
    sqlx::query("PRAGMA foreign_keys = ON")
        .execute(&pool)
        .await
        .expect("foreign keys");
    run_migrations(&pool, max_version).await;
    pool
}

async fn run_migrations(pool: &Pool<Sqlite>, max_version: Option<i64>) {
    let migrator = Migrator {
        migrations: Cow::Owned(
            MIGRATOR
                .iter()
                .filter(|m| max_version.is_none_or(|max| m.version <= max))
                .cloned()
                .collect(),
        ),
        ..Migrator::DEFAULT
    };
    migrator.run(pool).await.expect("migraciones reales");
}

async fn migrated_pool() -> Pool<Sqlite> {
    pool_through(None).await
}

async fn service_id(pool: &Pool<Sqlite>, name: &str) -> i64 {
    sqlx::query_scalar("SELECT id FROM services WHERE name = ?")
        .bind(name)
        .fetch_one(pool)
        .await
        .expect("servicio sembrado")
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

/// Pista con artista y claves opcionales; título y artista son los que se
/// le pasan, para poder sembrar pistas idénticas salvo en las claves.
async fn seed_track(
    pool: &Pool<Sqlite>,
    title: &str,
    artist: &str,
    isrc: Option<&str>,
    fingerprint: Option<&str>,
) -> i64 {
    // `artists` es único por LOWER(TRIM(name)) (0079): se reutiliza el artista.
    sqlx::query("INSERT INTO artists (name) VALUES (?) ON CONFLICT DO NOTHING")
        .bind(artist)
        .execute(pool)
        .await
        .expect("artista");
    let artist_id: i64 =
        sqlx::query_scalar("SELECT id FROM artists WHERE LOWER(TRIM(name)) = LOWER(TRIM(?))")
            .bind(artist)
            .fetch_one(pool)
            .await
            .expect("artista sembrado");
    let track_id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, duration_ms, isrc, acoustid_fingerprint)
         VALUES (?, 200000, ?, ?) RETURNING id",
    )
    .bind(title)
    .bind(isrc)
    .bind(fingerprint)
    .fetch_one(pool)
    .await
    .expect("track");
    sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')")
        .bind(track_id)
        .bind(artist_id)
        .execute(pool)
        .await
        .expect("track_artists");
    track_id
}

async fn add_source(pool: &Pool<Sqlite>, track_id: i64, service: &str, item: &str) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO track_sources (track_id, service_id, service_track_id, format, quality_score)
         SELECT ?, id, ?, 'FLAC', 80 FROM services WHERE name = ? RETURNING id",
    )
    .bind(track_id)
    .bind(item)
    .bind(service)
    .fetch_one(pool)
    .await
    .expect("fuente")
}

async fn add_entry(pool: &Pool<Sqlite>, account_id: i64, track_id: i64, purchased: i64) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO library_entries (account_id, track_id, added_at, is_liked, is_purchased)
         VALUES (?, ?, '2024-01-01T00:00:00Z', 1, ?) RETURNING id",
    )
    .bind(account_id)
    .bind(track_id)
    .bind(purchased)
    .fetch_one(pool)
    .await
    .expect("entrada")
}

async fn add_membership(pool: &Pool<Sqlite>, account_id: i64, track_id: i64, added: &str) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO library_memberships (account_id, track_id, collection_type, added_at)
         VALUES (?, ?, 'favorite', ?) RETURNING id",
    )
    .bind(account_id)
    .bind(track_id)
    .bind(added)
    .fetch_one(pool)
    .await
    .expect("pertenencia")
}

async fn add_playlist_row(pool: &Pool<Sqlite>, account_id: i64, track_id: i64) -> i64 {
    let playlist_id: i64 = sqlx::query_scalar(
        "INSERT INTO playlists (account_id, service_playlist_id, name)
         VALUES (?, ?, 'Mix') RETURNING id",
    )
    .bind(account_id)
    .bind(format!("pl-{track_id}"))
    .fetch_one(pool)
    .await
    .expect("playlist");
    sqlx::query_scalar(
        "INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?, ?, 0) RETURNING id",
    )
    .bind(playlist_id)
    .bind(track_id)
    .fetch_one(pool)
    .await
    .expect("fila de playlist")
}

async fn add_download(pool: &Pool<Sqlite>, track_id: i64, path: &str) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO downloads (track_id, file_path, file_format, file_hash)
         VALUES (?, ?, 'FLAC', ?) RETURNING id",
    )
    .bind(track_id)
    .bind(path)
    .bind(format!("hash-{path}"))
    .fetch_one(pool)
    .await
    .expect("descarga")
}

/// Foto de las tablas que fusionar y deshacer tocan, más la fila de cada
/// pista: deshacer debe devolverla idéntica. Antes asienta
/// `tracks.library_added_at`, que el motor mantiene al escribir pertenencias
/// y que la siembra directa de estos tests no recalcula.
async fn library_snapshot(pool: &Pool<Sqlite>) -> Vec<String> {
    sqlx::query(&format!(
        "UPDATE tracks SET {}",
        crate::services::library_membership::LIBRARY_ADDED_AT_SET_SQL
    ))
    .execute(pool)
    .await
    .expect("library_added_at");
    let queries = [
        "SELECT json_group_array(json_object('id', id, 'title', title, 'isrc', isrc, 'fp', acoustid_fingerprint, 'library_added_at', library_added_at)) FROM (SELECT * FROM tracks ORDER BY id)",
        "SELECT json_group_array(json_object('id', id, 'track_id', track_id, 'service_id', service_id, 'item', service_track_id, 'q', quality_score)) FROM (SELECT * FROM track_sources ORDER BY id)",
        "SELECT json_group_array(json_object('id', id, 'account_id', account_id, 'track_id', track_id, 'added_at', added_at, 'liked', is_liked, 'purchased', is_purchased)) FROM (SELECT * FROM library_entries ORDER BY id)",
        "SELECT json_group_array(json_object('id', id, 'account_id', account_id, 'track_id', track_id, 'type', collection_type, 'added_at', added_at)) FROM (SELECT * FROM library_memberships ORDER BY id)",
        "SELECT json_group_array(json_object('id', id, 'membership_id', membership_id, 'at', quarantined_at)) FROM (SELECT * FROM sync_quarantine ORDER BY id)",
        "SELECT json_group_array(json_object('id', id, 'playlist_id', playlist_id, 'track_id', track_id, 'position', position)) FROM (SELECT * FROM playlist_tracks ORDER BY id)",
        "SELECT json_group_array(json_object('id', id, 'track_id', track_id, 'file_path', file_path, 'hash', file_hash, 'mb', musicbrainz_release_id)) FROM (SELECT * FROM downloads ORDER BY id)",
        "SELECT json_group_array(json_object('id', id, 'external_id', external_id, 'service', service)) FROM (SELECT * FROM library_items ORDER BY id)",
    ];
    let mut snapshot = Vec::new();
    for query in queries {
        let rows: String = sqlx::query_scalar(query)
            .fetch_one(pool)
            .await
            .expect("foto de la biblioteca");
        snapshot.push(rows);
    }
    snapshot
}

async fn count(pool: &Pool<Sqlite>, sql: &str, track_id: i64) -> i64 {
    sqlx::query_scalar(sql)
        .bind(track_id)
        .fetch_one(pool)
        .await
        .expect("contador")
}

fn actions(merge: &TrackMerge) -> Vec<(String, String)> {
    merge
        .items
        .iter()
        .map(|item| (item.table_name.clone(), item.action.clone()))
        .collect()
}

// ── Clústeres ───────────────────────────────────────────────────────────

#[tokio::test]
async fn el_mismo_isrc_canonico_forma_un_grupo() {
    let pool = migrated_pool().await;
    // `tracks.isrc` es UNIQUE NOCASE: dos filas solo pueden compartir ISRC en
    // forma canónica si una lo guarda con guiones o espacios.
    let a = seed_track(&pool, "Song", "Artist", Some("USABC1234567"), None).await;
    let b = seed_track(
        &pool,
        "Other title",
        "Other",
        Some(" us-abc-12-34567 "),
        None,
    )
    .await;
    seed_track(&pool, "Song", "Artist", Some("USABC7654321"), None).await;

    let clusters = list_clusters(&pool).await.unwrap();
    assert_eq!(clusters.len(), 1);
    assert_eq!(clusters[0].cluster_id, a);
    assert_eq!(clusters[0].track_ids, vec![a, b]);
    assert_eq!(clusters[0].reasons, BTreeSet::from([DuplicateReason::Isrc]));
    assert!(clusters[0]
        .keys
        .iter()
        .all(|key| key.key_value == "USABC1234567"));
}

#[tokio::test]
async fn compartir_ambas_claves_no_duplica_el_grupo_y_la_union_es_transitiva() {
    let pool = migrated_pool().await;
    let a = seed_track(&pool, "A", "X", Some("GBAAA0000001"), Some("fp-1")).await;
    let b = seed_track(&pool, "B", "X", Some("gb-aaa-00-00001"), Some("fp-1")).await;
    // C solo comparte huella con D, y D comparte ISRC con A: un clúster.
    let c = seed_track(&pool, "C", "X", None, Some("fp-2")).await;
    let d = seed_track(&pool, "D", "X", Some("GB AAA 00 00001"), Some("fp-2")).await;

    let clusters = list_clusters(&pool).await.unwrap();
    assert_eq!(clusters.len(), 1, "{clusters:?}");
    assert_eq!(clusters[0].track_ids, vec![a, b, c, d]);
    assert_eq!(
        clusters[0].reasons,
        BTreeSet::from([DuplicateReason::Isrc, DuplicateReason::Fingerprint])
    );
    let per_track: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM track_duplicate_clusters WHERE track_id = ?")
            .bind(a)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(per_track, 1, "una pista pertenece a un solo clúster");
}

#[tokio::test]
async fn titulo_y_artista_solos_nunca_agrupan() {
    let pool = migrated_pool().await;
    let a = seed_track(&pool, "Same Song", "Same Artist", None, None).await;
    let b = seed_track(&pool, "Same Song", "Same Artist", None, None).await;
    // Claves vacías o que se vacían al normalizar tampoco son clave.
    let c = seed_track(&pool, "Same Song", "Same Artist", Some(" - "), Some("   ")).await;
    let d = seed_track(&pool, "Same Song", "Same Artist", Some("--"), Some("")).await;

    assert!(list_clusters(&pool).await.unwrap().is_empty());
    for (source, target) in [(a, b), (c, d)] {
        let err = merge_tracks(&pool, source, target).await.unwrap_err();
        assert!(
            matches!(&err, TrackMergeError::Invalid(m) if m.contains("not duplicates")),
            "{err:?}"
        );
    }
    let merges: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM track_merges")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(merges, 0);
}

// ── Fusión ──────────────────────────────────────────────────────────────

#[tokio::test]
async fn fusionar_mueve_fuentes_pertenencias_playlist_y_descarga_al_destino() {
    let pool = migrated_pool().await;
    let account = seed_account(&pool, "qobuz", "fan").await;
    let target = seed_track(&pool, "Song", "Artist", None, Some("fp")).await;
    let source = seed_track(&pool, "Song (Remaster)", "Artist", None, Some("fp")).await;
    add_source(&pool, target, "qobuz", "qb-1").await;
    let moved_source = add_source(&pool, source, "deezer", "dz-1").await;
    let entry = add_entry(&pool, account, source, 1).await;
    let membership = add_membership(&pool, account, source, "2023-05-01T00:00:00Z").await;
    let playlist_row = add_playlist_row(&pool, account, source).await;
    let download = add_download(&pool, source, "/fixtures/song.flac").await;

    let merge = merge_tracks(&pool, source, target).await.unwrap();

    assert_eq!(merge.status, "applied");
    assert_eq!(merge.reason, "fingerprint");
    assert_eq!(
        (merge.source_track_id, merge.target_track_id),
        (source, target)
    );
    let evidence: Value = serde_json::from_str(&merge.evidence_json).unwrap();
    assert_eq!(
        evidence["cluster_track_ids"],
        serde_json::json!([target, source])
    );
    assert_eq!(
        actions(&merge),
        [
            ("track_sources", "moved"),
            ("library_entries", "moved"),
            ("library_memberships", "moved"),
            ("playlist_tracks", "moved"),
            ("downloads", "moved"),
            ("edition_provider_items", "inserted"),
            ("edition_item_tracks", "inserted"),
        ]
        .map(|(t, a)| (t.to_string(), a.to_string()))
    );
    for (table, id) in [
        ("track_sources", moved_source),
        ("library_entries", entry),
        ("library_memberships", membership),
        ("playlist_tracks", playlist_row),
        ("downloads", download),
    ] {
        let owner: i64 = sqlx::query_scalar(&format!("SELECT track_id FROM {table} WHERE id = ?"))
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(owner, target, "{table} {id}");
    }

    // La pista origen sigue existiendo (deshacer no la reconstruye), pero ya
    // no está en la biblioteca ni en ningún clúster.
    assert_eq!(
        count(&pool, "SELECT COUNT(*) FROM tracks WHERE id = ?", source).await,
        1
    );
    let in_library = count(
        &pool,
        "SELECT (EXISTS (SELECT 1 FROM library_entries WHERE track_id = ?1)
              OR EXISTS (SELECT 1 FROM playlist_tracks WHERE track_id = ?1)
              OR EXISTS (SELECT 1 FROM library_memberships WHERE track_id = ?1))",
        source,
    )
    .await;
    assert_eq!(in_library, 0);
    assert!(list_clusters(&pool).await.unwrap().is_empty());
    let library_added_at: Option<String> =
        sqlx::query_scalar("SELECT library_added_at FROM tracks WHERE id = ?")
            .bind(target)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(library_added_at.is_some_and(|at| at.starts_with("2024-01-01")));

    let listed = list_merges(&pool).await.unwrap();
    assert_eq!(listed, vec![merge]);
}

#[tokio::test]
async fn lo_que_no_puede_coexistir_queda_en_el_registro_y_el_audio_no_se_toca() {
    let pool = migrated_pool().await;
    let account = seed_account(&pool, "deezer", "fan").await;
    let target = seed_track(&pool, "Song", "Artist", Some("USX000000001"), None).await;
    let source = seed_track(&pool, "Song", "Artist", Some("us-x00-00-00001"), None).await;
    let target_source = add_source(&pool, target, "deezer", "dz-target").await;
    let absorbed_source = add_source(&pool, source, "deezer", "dz-source").await;
    let target_entry = add_entry(&pool, account, target, 0).await;
    let absorbed_entry = add_entry(&pool, account, source, 1).await;
    let target_membership = add_membership(&pool, account, target, "2024-02-01T00:00:00Z").await;
    let absorbed_membership = add_membership(&pool, account, source, "2022-02-01T00:00:00Z").await;
    let quarantine: i64 =
        sqlx::query_scalar("INSERT INTO sync_quarantine (membership_id) VALUES (?) RETURNING id")
            .bind(absorbed_membership)
            .fetch_one(&pool)
            .await
            .unwrap();
    let target_download = add_download(&pool, target, "/fixtures/target.flac").await;
    let kept_download = add_download(&pool, source, "/fixtures/source.flac").await;

    let merge = merge_tracks(&pool, source, target).await.unwrap();

    assert_eq!(merge.reason, "isrc");
    assert_eq!(
        actions(&merge),
        [
            ("library_memberships", "updated"),
            ("library_entries", "updated"),
            ("track_sources", "absorbed"),
            ("library_entries", "absorbed"),
            ("sync_quarantine", "absorbed"),
            ("library_memberships", "absorbed"),
            ("downloads", "kept"),
            ("edition_provider_items", "inserted"),
            ("edition_item_tracks", "inserted"),
        ]
        .map(|(t, a)| (t.to_string(), a.to_string()))
    );
    let item = |table: &str| {
        merge
            .items
            .iter()
            .find(|item| item.table_name == table && item.action != "updated")
            .unwrap()
            .clone()
    };
    // La Evidencia retirada se conserva entera en el registro.
    let source_item = item("track_sources");
    assert_eq!(source_item.row_id, absorbed_source);
    assert_eq!(source_item.conflict_row_id, Some(target_source));
    let before: Value = serde_json::from_str(&source_item.before_json).unwrap();
    assert_eq!(before["service_track_id"], "dz-source");
    assert_eq!(before["track_id"], source);
    assert_eq!(before["format"], "FLAC");
    assert_eq!(item("library_entries").row_id, absorbed_entry);
    assert_eq!(item("library_entries").conflict_row_id, Some(target_entry));
    let entry_before: Value = serde_json::from_str(&item("library_entries").before_json).unwrap();
    assert_eq!(entry_before["is_purchased"], 1);
    assert_eq!(item("sync_quarantine").row_id, quarantine);
    assert_eq!(
        item("library_memberships").conflict_row_id,
        Some(target_membership)
    );
    assert_eq!(item("downloads").row_id, kept_download);
    assert_eq!(item("downloads").conflict_row_id, Some(target_download));

    // Ninguna descarga se borra ni cambia de fichero.
    let downloads: Vec<(i64, i64, String)> =
        sqlx::query_as("SELECT id, track_id, file_path FROM downloads ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        downloads,
        vec![
            (target_download, target, "/fixtures/target.flac".to_string()),
            (kept_download, source, "/fixtures/source.flac".to_string()),
        ]
    );
    // S-64: el destino combina lo favorable de la fila retirada.
    let target_entry_row: (i64, i64) =
        sqlx::query_as("SELECT track_id, is_purchased FROM library_entries WHERE id = ?")
            .bind(target_entry)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(target_entry_row, (target, 1));
}

#[tokio::test]
async fn fusion_invalida_no_escribe_nada() {
    let pool = migrated_pool().await;
    let a = seed_track(&pool, "A", "X", None, Some("fp")).await;
    let b = seed_track(&pool, "B", "X", None, Some("fp")).await;
    let c = seed_track(&pool, "C", "X", None, Some("fp")).await;

    assert!(matches!(
        merge_tracks(&pool, a, a).await,
        Err(TrackMergeError::Invalid(_))
    ));
    assert!(matches!(
        merge_tracks(&pool, a, 9_999).await,
        Err(TrackMergeError::Invalid(m)) if m.contains("does not exist")
    ));

    merge_tracks(&pool, b, a).await.unwrap();
    // Una pista plegada no es origen ni destino de otra fusión.
    for (source, target) in [(b, c), (c, b)] {
        let err = merge_tracks(&pool, source, target).await.unwrap_err();
        assert!(
            matches!(&err, TrackMergeError::Invalid(m) if m.contains("already merged")),
            "{err:?}"
        );
    }
    let merges: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM track_merges")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(merges, 1);
}

// ── Deshacer ────────────────────────────────────────────────────────────

/// Biblioteca con ambos casos: filas que se mueven y filas que chocan.
async fn seed_mixed(pool: &Pool<Sqlite>) -> (i64, i64) {
    let account = seed_account(pool, "deezer", "fan").await;
    let other = seed_account(pool, "qobuz", "other").await;
    let target = seed_track(pool, "Song", "Artist", None, Some("fp")).await;
    let source = seed_track(pool, "Song", "Artist", None, Some("fp")).await;
    add_source(pool, target, "deezer", "dz-t").await;
    add_source(pool, source, "deezer", "dz-s").await;
    add_source(pool, source, "qobuz", "qb-s").await;
    add_entry(pool, account, target, 0).await;
    add_entry(pool, account, source, 1).await;
    add_entry(pool, other, source, 0).await;
    add_membership(pool, account, target, "2024-01-01T00:00:00Z").await;
    let absorbed = add_membership(pool, account, source, "2021-01-01T00:00:00Z").await;
    add_membership(pool, other, source, "2020-06-01T00:00:00Z").await;
    sqlx::query("INSERT INTO sync_quarantine (membership_id) VALUES (?)")
        .bind(absorbed)
        .execute(pool)
        .await
        .unwrap();
    add_playlist_row(pool, account, source).await;
    add_download(pool, target, "/fixtures/t.flac").await;
    add_download(pool, source, "/fixtures/s.flac").await;
    (source, target)
}

#[tokio::test]
async fn deshacer_restaura_fuentes_pertenencias_y_audio_exactamente() {
    let pool = migrated_pool().await;
    let (source, target) = seed_mixed(&pool).await;
    let before = library_snapshot(&pool).await;

    let merge = merge_tracks(&pool, source, target).await.unwrap();
    assert_ne!(library_snapshot(&pool).await, before);
    assert!(undo_blockers(&pool, merge.id).await.unwrap().is_empty());

    let undone = undo_merge(&pool, merge.id).await.unwrap();

    assert_eq!(undone.status, "undone");
    assert!(undone.undone_at.is_some());
    assert_eq!(undone.items, merge.items, "el registro no se borra");
    assert_eq!(library_snapshot(&pool).await, before);
    assert_eq!(list_clusters(&pool).await.unwrap().len(), 1);

    // Deshecha, la misma pareja puede volver a fusionarse; dos veces no.
    assert!(matches!(
        undo_merge(&pool, merge.id).await,
        Err(TrackMergeError::Invalid(m)) if m.contains("already undone")
    ));
    merge_tracks(&pool, source, target).await.unwrap();
}

#[tokio::test]
async fn deshacer_restaura_columnas_que_un_trigger_cambio_al_mover() {
    let pool = migrated_pool().await;
    // `trg_downloads_sync_musicbrainz_release_upd` rellena el release al
    // cambiar `track_id`: deshacer debe devolver el NULL original.
    let album: i64 = sqlx::query_scalar(
        "INSERT INTO albums (title, musicbrainz_id) VALUES ('Album', 'mb-release') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let target = seed_track(&pool, "Song", "Artist", None, Some("fp")).await;
    let source = seed_track(&pool, "Song", "Artist", None, Some("fp")).await;
    sqlx::query("UPDATE tracks SET album_id = ? WHERE id = ?")
        .bind(album)
        .bind(target)
        .execute(&pool)
        .await
        .unwrap();
    let download = add_download(&pool, source, "/fixtures/s.flac").await;
    let before = library_snapshot(&pool).await;

    let merge = merge_tracks(&pool, source, target).await.unwrap();
    let release: Option<String> =
        sqlx::query_scalar("SELECT musicbrainz_release_id FROM downloads WHERE id = ?")
            .bind(download)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(release.as_deref(), Some("mb-release"));

    undo_merge(&pool, merge.id).await.unwrap();
    assert_eq!(library_snapshot(&pool).await, before);
}

#[tokio::test]
async fn deshacer_no_fuerza_si_una_clave_unica_ya_esta_ocupada() {
    let pool = migrated_pool().await;
    let (source, target) = seed_mixed(&pool).await;
    let merge = merge_tracks(&pool, source, target).await.unwrap();
    // Después de la fusión, el origen vuelve a recibir una fuente de Deezer:
    // la fuente retirada ya no puede volver sin chocar.
    sqlx::query(
        "INSERT INTO track_sources (track_id, service_id, service_track_id) VALUES (?, ?, 'dz-new')",
    )
    .bind(source)
    .bind(service_id(&pool, "deezer").await)
    .execute(&pool)
    .await
    .unwrap();
    let after_change = library_snapshot(&pool).await;

    let err = undo_merge(&pool, merge.id).await.unwrap_err();
    let TrackMergeError::Conflict(reasons) = &err else {
        panic!("se esperaba conflicto: {err:?}");
    };
    assert_eq!(reasons.len(), 1, "{reasons:?}");
    assert!(reasons[0].starts_with("track_sources "), "{reasons:?}");
    assert_eq!(library_snapshot(&pool).await, after_change, "todo o nada");
}

#[tokio::test]
async fn una_fusion_encadenada_bloquea_deshacer_la_anterior_hasta_deshacerla() {
    let pool = migrated_pool().await;
    let account = seed_account(&pool, "deezer", "fan").await;
    let a = seed_track(&pool, "A", "X", None, Some("fp")).await;
    let b = seed_track(&pool, "B", "X", None, Some("fp")).await;
    let c = seed_track(&pool, "C", "X", None, Some("fp")).await;
    add_entry(&pool, account, a, 0).await;
    add_source(&pool, a, "deezer", "dz-a").await;
    let before = library_snapshot(&pool).await;

    let first = merge_tracks(&pool, a, b).await.unwrap();
    let second = merge_tracks(&pool, b, c).await.unwrap();

    // La segunda fusión plegó el destino y volvió a mover las filas de la primera.
    let err = undo_merge(&pool, first.id).await.unwrap_err();
    let TrackMergeError::Conflict(reasons) = &err else {
        panic!("se esperaba conflicto: {err:?}");
    };
    assert_eq!(reasons.len(), 3, "{reasons:?}");
    assert_eq!(
        reasons[0],
        format!("track {b} was merged into track {c} afterwards")
    );
    assert!(
        reasons.iter().any(|r| r.starts_with("track_sources ")),
        "{reasons:?}"
    );
    assert!(
        reasons.iter().any(|r| r.starts_with("library_entries ")),
        "{reasons:?}"
    );

    undo_merge(&pool, second.id).await.unwrap();
    undo_merge(&pool, first.id).await.unwrap();
    assert_eq!(library_snapshot(&pool).await, before);
}

// ── Esquema y upgrade ───────────────────────────────────────────────────

#[tokio::test]
async fn el_esquema_rechaza_registros_incoherentes() {
    let pool = migrated_pool().await;
    let invalid = [
        "INSERT INTO track_merges (source_track_id, target_track_id, reason, evidence_json)
         VALUES (1, 1, 'isrc', '{}')",
        "INSERT INTO track_merges (source_track_id, target_track_id, reason, evidence_json)
         VALUES (1, 2, 'title', '{}')",
        "INSERT INTO track_merges (source_track_id, target_track_id, reason, evidence_json)
         VALUES (1, 2, 'isrc', 'not json')",
        "INSERT INTO track_merges (source_track_id, target_track_id, reason, evidence_json, status)
         VALUES (1, 2, 'isrc', '{}', 'undone')",
    ];
    for sql in invalid {
        assert!(sqlx::query(sql).execute(&pool).await.is_err(), "{sql}");
    }
    sqlx::query(
        "INSERT INTO track_merges (source_track_id, target_track_id, reason, evidence_json)
         VALUES (1, 2, 'isrc', '{}')",
    )
    .execute(&pool)
    .await
    .unwrap();
    // Una pista, una sola fusión vigente como origen.
    assert!(sqlx::query(
        "INSERT INTO track_merges (source_track_id, target_track_id, reason, evidence_json)
         VALUES (1, 3, 'fingerprint', '{}')",
    )
    .execute(&pool)
    .await
    .is_err());
    let invalid_items = [
        "INSERT INTO track_merge_items (merge_id, table_name, row_id, action, before_json)
         VALUES (1, 'lyrics', 1, 'absorbed', '{}')",
        "INSERT INTO track_merge_items (merge_id, table_name, row_id, action, before_json)
         VALUES (1, 'downloads', 1, 'moved', '{}')",
        "INSERT INTO track_merge_items (merge_id, table_name, row_id, action, before_json, after_json)
         VALUES (1, 'downloads', 1, 'kept', '{}', '{}')",
        "INSERT INTO track_merge_items (merge_id, table_name, row_id, action, before_json, after_json, conflict_row_id)
         VALUES (1, 'downloads', 1, 'moved', '{}', '{}', 4)",
        "INSERT INTO track_merge_items (merge_id, table_name, row_id, action, before_json)
         VALUES (99, 'downloads', 1, 'kept', '{}')",
    ];
    for sql in invalid_items {
        assert!(sqlx::query(sql).execute(&pool).await.is_err(), "{sql}");
    }
}

#[tokio::test]
async fn upgrade_desde_0130_con_datos_deja_el_catalogo_intacto() {
    let pool = pool_through(Some(130)).await;
    let account = seed_account(&pool, "deezer", "fan").await;
    let a = seed_track(&pool, "Song", "Artist", Some("USABC1234567"), Some("fp")).await;
    let b = seed_track(&pool, "Song", "Artist", None, Some("fp")).await;
    add_source(&pool, a, "deezer", "dz-a").await;
    add_entry(&pool, account, b, 0).await;
    add_download(&pool, b, "/fixtures/b.flac").await;
    let before = library_snapshot(&pool).await;

    run_migrations(&pool, None).await;

    assert_eq!(library_snapshot(&pool).await, before);
    let merges: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM track_merges")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(merges, 0);
    let clusters = list_clusters(&pool).await.unwrap();
    assert_eq!(clusters.len(), 1);
    assert_eq!(clusters[0].track_ids, vec![a, b]);
    let merge = merge_tracks(&pool, b, a).await.unwrap();
    undo_merge(&pool, merge.id).await.unwrap();
    assert_eq!(library_snapshot(&pool).await, before);
}

// ── Fusión por la puerta de identidad (#779) ────────────────────────────

/// Foto de todas las columnas de las tablas que la fusión por identidad toca.
/// `updated_at` cambia con cada escritura y no es parte del dato.
async fn full_snapshot(pool: &Pool<Sqlite>) -> Vec<(String, String)> {
    sqlx::query(&format!(
        "UPDATE tracks SET {}",
        crate::services::library_membership::LIBRARY_ADDED_AT_SET_SQL
    ))
    .execute(pool)
    .await
    .expect("library_added_at");
    let tables = [
        "tracks",
        "track_sources",
        "library_entries",
        "library_memberships",
        "sync_quarantine",
        "playlist_tracks",
        "downloads",
        "download_queue",
        "playback_listens",
        "player_queue_entries",
        "lyrics",
        "lyrics_versions",
        "track_artists",
        "track_credits",
        "edition_provider_items",
        "edition_item_tracks",
        "track_album_links",
    ];
    let mut snapshot = Vec::new();
    for table in tables {
        let columns: Vec<String> =
            sqlx::query_scalar("SELECT name FROM pragma_table_info(?) ORDER BY cid")
                .bind(table)
                .fetch_all(pool)
                .await
                .expect("columnas");
        let pairs = columns
            .iter()
            .filter(|column| *column != "updated_at")
            .map(|column| format!("'{column}', \"{column}\""))
            .collect::<Vec<_>>()
            .join(", ");
        let rows: Vec<String> = sqlx::query_scalar(&format!(
            "SELECT json_object({pairs}) AS line FROM {table} ORDER BY line"
        ))
        .fetch_all(pool)
        .await
        .expect("foto de tabla");
        snapshot.push((table.to_string(), rows.join("\n")));
    }
    snapshot
}

async fn exec(pool: &Pool<Sqlite>, sql: String) {
    sqlx::query(&sql)
        .execute(pool)
        .await
        .unwrap_or_else(|e| panic!("{e}: {sql}"));
}

/// Álbum favorito del artista, sin pistas todavía.
async fn seed_album(pool: &Pool<Sqlite>, title: &str, favorite: bool) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO albums (title, is_favorite, total_tracks) VALUES (?, ?, 10) RETURNING id",
    )
    .bind(title)
    .bind(favorite)
    .fetch_one(pool)
    .await
    .expect("álbum")
}

struct IdentityFixture {
    keep: i64,
    fold: i64,
    kept_album: i64,
    favorite_album: i64,
    spotify_account: i64,
}

/// La misma grabación dos veces: la fila con ISRC y fuente de Tidal, y la de
/// Spotify sin ISRC con favorito, cuenta, playlist, escuchas, descarga, cola,
/// letras, créditos y ledger.
async fn seed_identity_pair(pool: &Pool<Sqlite>) -> IdentityFixture {
    let spotify_account = seed_account(pool, "spotify", "fan").await;
    let tidal_account = seed_account(pool, "tidal", "fan2").await;
    let spotify = service_id(pool, "spotify").await;
    let keep = seed_track(pool, "Marea", "Los Inventados", Some("XXAAA0000001"), None).await;
    let fold = seed_track(pool, "Marea", "Los Inventados", None, None).await;
    let kept_album = seed_album(pool, "Edicion", false).await;
    let favorite_album = seed_album(pool, "Disco favorito", true).await;
    exec(
        pool,
        format!("UPDATE tracks SET album_id = {kept_album}, track_number = 1 WHERE id = {keep}"),
    )
    .await;
    exec(
        pool,
        format!(
            "UPDATE tracks SET album_id = {favorite_album}, track_number = 3, disc_number = 1,
                 duration_ms = 201000, is_favorite = 1, favorite_at = '2023-01-02T00:00:00Z',
                 play_count = 2, genre = 'Pop'
             WHERE id = {fold}"
        ),
    )
    .await;

    add_source(pool, keep, "tidal", "td-1").await;
    add_source(pool, fold, "spotify", "sp-1").await;
    exec(
        pool,
        format!(
            "INSERT INTO edition_provider_items (service_id, service_track_id, evidence_status)
             VALUES ({spotify}, 'sp-1', 'verified')"
        ),
    )
    .await;
    exec(
        pool,
        format!(
            "INSERT INTO edition_item_tracks (item_id, track_id, validation_status, provenance)
             SELECT id, {fold}, 'verified', 'sync' FROM edition_provider_items
             WHERE service_track_id = 'sp-1'"
        ),
    )
    .await;

    // La misma cuenta en las dos filas: la del destino sin «me gusta» y en
    // cuarentena, la plegada viva.
    exec(
        pool,
        format!(
            "INSERT INTO library_entries (account_id, track_id, added_at, is_liked, is_purchased)
             VALUES ({spotify_account}, {keep}, '2024-03-01T00:00:00Z', 0, 0)"
        ),
    )
    .await;
    add_entry(pool, spotify_account, fold, 0).await;
    add_entry(pool, tidal_account, keep, 0).await;
    let hidden = add_membership(pool, spotify_account, keep, "2024-03-01T00:00:00Z").await;
    exec(
        pool,
        format!("INSERT INTO sync_quarantine (membership_id) VALUES ({hidden})"),
    )
    .await;
    add_membership(pool, spotify_account, fold, "2023-01-01T00:00:00Z").await;
    add_playlist_row(pool, spotify_account, fold).await;
    add_download(pool, fold, "/fixtures/marea.flac").await;
    exec(
        pool,
        format!("INSERT INTO download_queue (track_id, status) VALUES ({fold}, 'queued')"),
    )
    .await;
    exec(
        pool,
        format!(
            "INSERT INTO playback_listens (listen_session_id, track_id) VALUES ('s-1', {fold})"
        ),
    )
    .await;
    exec(
        pool,
        format!(
            "INSERT INTO player_queue_entries (entry_id, track_id, position)
             VALUES ('q-1', {fold}, 0)"
        ),
    )
    .await;
    exec(
        pool,
        format!("INSERT INTO lyrics (track_id, format, content) VALUES ({fold}, 'lrc', 'la')"),
    )
    .await;
    exec(
        pool,
        format!(
            "INSERT INTO lyrics_versions (track_id, provider_id, format, content, content_hash,
                                          pinned_at)
             VALUES ({fold}, 'lrclib', 'lrc', 'la', '{hash}', '2024-01-01')",
            hash = "a".repeat(64)
        ),
    )
    .await;
    exec(
        pool,
        format!(
            "INSERT INTO track_credits (track_id, artist_id, role)
             SELECT {fold}, artist_id, 'composer' FROM track_artists WHERE track_id = {fold}"
        ),
    )
    .await;

    IdentityFixture {
        keep,
        fold,
        kept_album,
        favorite_album,
        spotify_account,
    }
}

async fn proposals(pool: &Pool<Sqlite>) -> Vec<MergeGroup> {
    let mut conn = pool.acquire().await.expect("conexión");
    find_merge_groups(&mut conn).await.expect("propuestas")
}

fn group(keep: i64, fold: i64) -> MergeGroup {
    MergeGroup {
        keep_track_id: keep,
        merge_track_ids: vec![fold],
    }
}

#[tokio::test]
async fn fusion_por_identidad_conserva_todas_las_relaciones_y_se_deshace() {
    let pool = migrated_pool().await;
    let f = seed_identity_pair(&pool).await;
    let (keep, fold) = (f.keep, f.fold);
    assert_eq!(proposals(&pool).await, vec![group(keep, fold)]);
    let before = full_snapshot(&pool).await;

    assert_eq!(
        merge_identity_groups(&pool, &[group(keep, fold)])
            .await
            .unwrap(),
        1
    );

    for table in [
        "track_sources",
        "library_entries",
        "library_memberships",
        "playlist_tracks",
        "downloads",
        "download_queue",
        "playback_listens",
        "player_queue_entries",
        "lyrics",
        "lyrics_versions",
    ] {
        let sql = format!("SELECT COUNT(*) FROM {table} WHERE track_id = ?");
        assert_eq!(count(&pool, &sql, fold).await, 0, "{table} en la plegada");
        assert!(
            count(&pool, &sql, keep).await > 0,
            "{table} en la que queda"
        );
    }
    // Favoritos y metadatos combinados.
    assert_eq!(
        count(
            &pool,
            "SELECT COUNT(*) FROM tracks WHERE id = ? AND is_favorite = 1 AND play_count = 2
               AND genre = 'Pop' AND favorite_at IS NOT NULL",
            keep
        )
        .await,
        1
    );
    // La pertenencia de la cuenta queda viva y con «me gusta».
    assert_eq!(
        count(
            &pool,
            "SELECT COUNT(*) FROM library_memberships m WHERE m.track_id = ?
               AND NOT EXISTS (SELECT 1 FROM sync_quarantine q WHERE q.membership_id = m.id)",
            keep
        )
        .await,
        1
    );
    let liked: i64 = sqlx::query_scalar(
        "SELECT is_liked FROM library_entries WHERE track_id = ? AND account_id = ?",
    )
    .bind(keep)
    .bind(f.spotify_account)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(liked, 1);
    assert_eq!(
        count(
            &pool,
            "SELECT COUNT(*) FROM track_credits WHERE track_id = ? AND role = 'composer'",
            keep
        )
        .await,
        1
    );
    // El ledger enlaza el ítem de Spotify solo con la que queda.
    let linked: Vec<i64> = sqlx::query_scalar(
        "SELECT l.track_id FROM edition_item_tracks l
         JOIN edition_provider_items i ON i.id = l.item_id
         WHERE i.service_track_id = 'sp-1'",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(linked, vec![keep]);
    assert!(proposals(&pool).await.is_empty());

    // Un sync posterior de la misma grabación no es ambiguo.
    let deezer = service_id(&pool, "deezer").await;
    let mut conn = pool.acquire().await.unwrap();
    let outcome = crate::services::track_identity::resolve_identity(
        &mut conn,
        &crate::services::track_identity::IdentityRequest {
            service_id: deezer,
            service_track_id: "dz-9",
            account_id: None,
            title: "Marea",
            artist: "Los Inventados",
            album: None,
            duration_ms: Some(200_000),
            isrc: None,
            explicit: None,
        },
    )
    .await
    .unwrap();
    drop(conn);
    assert!(
        matches!(
            outcome,
            crate::services::track_identity::IdentityOutcome::Linked { track_id, .. }
                if track_id == keep
        ),
        "{outcome:?}"
    );

    let merges = list_merges(&pool).await.unwrap();
    assert_eq!(merges.len(), 1);
    assert_eq!(merges[0].reason, "identity");
    undo_merge(&pool, merges[0].id).await.unwrap();
    for ((table, now), (_, then)) in full_snapshot(&pool).await.iter().zip(&before) {
        assert_eq!(now, then, "{table} tras deshacer");
    }
}

/// #742: la tarjeta del álbum favorito cuya fila se plegó sigue encontrando
/// la pista, también al descargar.
#[tokio::test]
async fn tras_fusionar_el_album_favorito_lista_y_descarga_la_pista() {
    use crate::download::jobs::{self, DownloadJobFilter, DownloadJobRequest};

    let pool = migrated_pool().await;
    let f = seed_identity_pair(&pool).await;
    // La descarga ya hecha no importa aquí: se cuenta lo que se encontraría.
    merge_identity_groups(&pool, &[group(f.keep, f.fold)])
        .await
        .unwrap();

    for album in [f.kept_album, f.favorite_album] {
        assert_eq!(
            crate::commands::library::album_release_track_ids(&pool, album)
                .await
                .unwrap(),
            vec![f.keep]
        );
        let request = DownloadJobRequest {
            kind: "album".into(),
            filter: DownloadJobFilter {
                album_id: Some(album),
                ..Default::default()
            },
            ..Default::default()
        };
        assert_eq!(jobs::estimate(&pool, &request).await.unwrap().total, 1);
        assert_eq!(
            jobs::resolve_candidate_ids(&pool, &request).await.unwrap(),
            vec![f.keep]
        );
    }
    // Y el lote de álbumes favoritos la incluye aunque no tuviera «me gusta».
    exec(
        &pool,
        "UPDATE tracks SET is_favorite = 0, favorite_at = NULL".to_string(),
    )
    .await;
    exec(&pool, "UPDATE library_entries SET is_liked = 0".to_string()).await;
    let favorites = DownloadJobRequest {
        kind: "favorites".into(),
        filter: DownloadJobFilter {
            item_type: Some("albums".into()),
            ..Default::default()
        },
        ..Default::default()
    };
    assert_eq!(
        jobs::resolve_candidate_ids(&pool, &favorites)
            .await
            .unwrap(),
        vec![f.keep]
    );
}

#[tokio::test]
async fn el_filtro_duplicates_muestra_las_fusiones_propuestas() {
    use crate::commands::library_query::{
        query_library, query_library_counts, DuplicatesFilter, LibraryQuery,
    };

    let pool = migrated_pool().await;
    let f = seed_identity_pair(&pool).await;
    // Una pista sin pareja no entra en el filtro.
    let lonely = seed_track(&pool, "Faro", "Los Inventados", None, None).await;
    add_entry(&pool, f.spotify_account, lonely, 0).await;
    let only = LibraryQuery {
        duplicates: Some(DuplicatesFilter::Only),
        ..Default::default()
    };

    let page = query_library(&pool, only.clone()).await.unwrap();
    let mut ids: Vec<i64> = page.tracks.iter().map(|track| track.id).collect();
    ids.sort_unstable();
    assert_eq!(ids, vec![f.keep, f.fold]);
    let counts = query_library_counts(&pool, LibraryQuery::default())
        .await
        .unwrap();
    assert_eq!(counts.duplicates, 2);

    merge_identity_groups(&pool, &[group(f.keep, f.fold)])
        .await
        .unwrap();
    assert_eq!(query_library(&pool, only).await.unwrap().total, 0);
    let all = query_library(&pool, LibraryQuery::default()).await.unwrap();
    assert_eq!(all.total, 2, "la plegada deja de listarse");
}

#[tokio::test]
async fn un_fallo_o_una_propuesta_caducada_no_dejan_la_bd_a_medias() {
    let pool = migrated_pool().await;
    let first = seed_identity_pair(&pool).await;
    let keep = seed_track(&pool, "Faro", "Los Inventados", Some("XXAAA0000002"), None).await;
    let fold = seed_track(&pool, "Faro", "Los Inventados", None, None).await;
    add_playlist_row(&pool, first.spotify_account, fold).await;
    let groups = [group(first.keep, first.fold), group(keep, fold)];
    let before = full_snapshot(&pool).await;

    // Un grupo que la puerta no propone invalida el lote entero.
    let err = merge_identity_groups(&pool, &[groups[0].clone(), group(first.keep, fold)])
        .await
        .unwrap_err();
    assert!(
        matches!(&err, TrackMergeError::Invalid(m) if m.contains("changed since the preview")),
        "{err:?}"
    );

    // El segundo grupo falla a mitad, con el primero ya aplicado.
    exec(
        &pool,
        format!(
            "CREATE TRIGGER fixture_boom BEFORE UPDATE OF track_id ON playlist_tracks
             WHEN OLD.track_id = {fold} BEGIN SELECT RAISE(ABORT, 'boom'); END"
        ),
    )
    .await;
    assert!(merge_identity_groups(&pool, &groups).await.is_err());

    assert!(list_merges(&pool).await.unwrap().is_empty());
    for ((table, now), (_, then)) in full_snapshot(&pool).await.iter().zip(&before) {
        assert_eq!(now, then, "{table}");
    }
}

#[tokio::test]
async fn upgrade_a_0148_conserva_las_fusiones_registradas() {
    let pool = pool_through(Some(147)).await;
    let (source, target) = seed_mixed(&pool).await;
    // La fusión tal como la escribió la versión anterior: el código de hoy no
    // corre nunca contra un esquema sin 0148.
    let moved: i64 = sqlx::query_scalar(
        "SELECT ts.id FROM track_sources ts JOIN services s ON s.id = ts.service_id
         WHERE ts.track_id = ? AND s.name = 'qobuz'",
    )
    .bind(source)
    .fetch_one(&pool)
    .await
    .unwrap();
    let snapshot = format!(
        "SELECT json_object('id', id, 'track_id', track_id, 'service_track_id', service_track_id)
         FROM track_sources WHERE id = {moved}"
    );
    let before: String = sqlx::query_scalar(&snapshot)
        .fetch_one(&pool)
        .await
        .unwrap();
    exec(
        &pool,
        format!("UPDATE track_sources SET track_id = {target} WHERE id = {moved}"),
    )
    .await;
    let after: String = sqlx::query_scalar(&snapshot)
        .fetch_one(&pool)
        .await
        .unwrap();
    let merge_id: i64 = sqlx::query_scalar(
        "INSERT INTO track_merges (source_track_id, target_track_id, reason, evidence_json)
         VALUES (?, ?, 'fingerprint', '{}') RETURNING id",
    )
    .bind(source)
    .bind(target)
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO track_merge_items (merge_id, table_name, row_id, action, before_json, after_json)
         VALUES (?, 'track_sources', ?, 'moved', ?, ?)",
    )
    .bind(merge_id)
    .bind(moved)
    .bind(&before)
    .bind(&after)
    .execute(&pool)
    .await
    .unwrap();
    let merge = list_merges(&pool).await.unwrap().remove(0);

    run_migrations(&pool, None).await;

    assert_eq!(list_merges(&pool).await.unwrap(), vec![merge.clone()]);
    let violations = sqlx::query("PRAGMA foreign_key_check")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert!(violations.is_empty());
    assert_eq!(undo_merge(&pool, merge.id).await.unwrap().status, "undone");
}

async fn same_song_proposals(pool: &Pool<Sqlite>) -> Vec<MergeGroup> {
    let mut conn = pool.acquire().await.expect("conexión");
    find_same_song_groups(&mut conn)
        .await
        .expect("propuestas «misma canción»")
}

/// #814: la canción que vive en un álbum y en su edición deluxe, con ISRC
/// distinto en cada uno, se propone; lo que es otra versión no.
#[tokio::test]
async fn la_misma_cancion_con_isrc_distinto_se_propone_y_las_versiones_no() {
    let pool = migrated_pool().await;
    let album = seed_track(&pool, "Perfect", "Fixture Band", Some("GBAHS1700001"), None).await;
    let deluxe = seed_track(&pool, "Perfect", "Fixture Band", Some("GBAHS1800002"), None).await;
    for (title, isrc) in [
        ("Perfect (Live)", "GBAHS1900003"),
        ("Perfect - Remix", "GBAHS1900004"),
        ("Perfect (Acoustic)", "GBAHS1900005"),
    ] {
        seed_track(&pool, title, "Fixture Band", Some(isrc), None).await;
    }
    // Otra duración (más de 2 s): otro corte.
    let longer = seed_track(&pool, "Perfect", "Fixture Band", Some("GBAHS1900006"), None).await;
    sqlx::query("UPDATE tracks SET duration_ms = 204000 WHERE id = ?")
        .bind(longer)
        .execute(&pool)
        .await
        .unwrap();
    // La clave fuerte sigue vacía: ningún ISRC repetido.
    assert!(list_clusters(&pool).await.unwrap().is_empty());
    assert!(
        proposals(&pool).await.is_empty(),
        "la regla de #779 no aplica: ambas tienen ISRC"
    );

    let groups = same_song_proposals(&pool).await;
    assert_eq!(groups.len(), 1, "{groups:?}");
    let mut members: Vec<i64> = std::iter::once(groups[0].keep_track_id)
        .chain(groups[0].merge_track_ids.iter().copied())
        .collect();
    members.sort_unstable();
    assert_eq!(members, vec![album, deluxe]);
}

#[tokio::test]
async fn fusionar_la_misma_cancion_une_las_fuentes_y_el_sync_no_resucita_la_fila_plegada() {
    use crate::services::track_identity::{
        resolve_identity, IdentityBasis, IdentityOutcome, IdentityRequest,
    };

    let pool = migrated_pool().await;
    let a = seed_track(&pool, "Perfect", "Fixture Band", Some("GBAHS1700001"), None).await;
    let b = seed_track(&pool, "Perfect", "Fixture Band", Some("GBAHS1800002"), None).await;
    add_source(&pool, a, "spotify", "sp-a").await;
    add_source(&pool, b, "tidal", "td-b").await;

    let groups = same_song_proposals(&pool).await;
    assert_eq!(groups.len(), 1);
    let (keep, fold) = (groups[0].keep_track_id, groups[0].merge_track_ids[0]);
    let fold_isrc: String = sqlx::query_scalar("SELECT isrc FROM tracks WHERE id = ?")
        .bind(fold)
        .fetch_one(&pool)
        .await
        .unwrap();

    assert_eq!(merge_identity_groups(&pool, &groups).await.unwrap(), 1);
    let sources: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM track_sources WHERE track_id = ?")
        .bind(keep)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        sources, 2,
        "las fuentes de los dos servicios cuelgan de una sola pista"
    );
    let merges = list_merges(&pool).await.unwrap();
    assert_eq!(merges.len(), 1);
    assert_eq!(merges[0].reason, "identity");
    assert!(
        merges[0].evidence_json.contains("same_song"),
        "{}",
        merges[0].evidence_json
    );
    // La fila plegada conserva su ISRC (para deshacer), pero ya no es pista.
    assert!(same_song_proposals(&pool).await.is_empty());

    // El siguiente sync trae el ISRC de la fila plegada con otro ítem del
    // proveedor: enlaza con la fila que quedó, no con la plegada.
    let spotify = service_id(&pool, "spotify").await;
    let mut conn = pool.acquire().await.unwrap();
    let outcome = resolve_identity(
        &mut conn,
        &IdentityRequest {
            service_id: spotify,
            service_track_id: "sp-fresh",
            account_id: None,
            title: "Perfect",
            artist: "Fixture Band",
            album: None,
            duration_ms: Some(200_000),
            isrc: Some(&fold_isrc.to_lowercase()),
            explicit: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        outcome,
        IdentityOutcome::Linked {
            track_id: keep,
            basis: IdentityBasis::Isrc
        }
    );
    drop(conn);

    assert_eq!(
        undo_merge(&pool, merges[0].id).await.unwrap().status,
        "undone"
    );
    assert_eq!(
        same_song_proposals(&pool).await.len(),
        1,
        "deshacer devuelve la propuesta"
    );
}

#[tokio::test]
async fn un_grupo_misma_cancion_inventado_o_caducado_se_rechaza_entero() {
    let pool = migrated_pool().await;
    let a = seed_track(&pool, "Perfect", "Fixture Band", Some("GBAHS1700001"), None).await;
    seed_track(&pool, "Perfect", "Fixture Band", Some("GBAHS1800002"), None).await;
    let live = seed_track(
        &pool,
        "Perfect (Live)",
        "Fixture Band",
        Some("GBAHS1900003"),
        None,
    )
    .await;

    let error = merge_identity_groups(&pool, &[group(a, live)])
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("changed since the preview"),
        "{error}"
    );
    let folded: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM track_merges")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(folded, 0);
}

/// S-64: la fusión manual arrastra lo mismo que una propuesta, y se deshace.
#[tokio::test]
async fn la_fusion_manual_mueve_escuchas_y_cola_de_descarga() {
    let pool = migrated_pool().await;
    let source = seed_track(&pool, "Marea", "Los Inventados", Some("XXAAA0000009"), None).await;
    let target = seed_track(
        &pool,
        "Marea",
        "Los Inventados",
        Some("XX-AAA-00-00009"),
        None,
    )
    .await;
    exec(
        &pool,
        format!(
            "INSERT INTO playback_listens (listen_session_id, track_id) VALUES ('s-1', {source})"
        ),
    )
    .await;
    exec(
        &pool,
        format!("INSERT INTO download_queue (track_id, status) VALUES ({source}, 'queued')"),
    )
    .await;
    exec(
        &pool,
        format!("UPDATE tracks SET play_count = 3 WHERE id = {source}"),
    )
    .await;

    let merge = merge_tracks(&pool, source, target).await.unwrap();

    let moved = "SELECT COUNT(*) FROM playback_listens WHERE track_id = ?";
    let queued = "SELECT COUNT(*) FROM download_queue WHERE track_id = ?";
    let plays = "SELECT play_count FROM tracks WHERE id = ?";
    assert_eq!(count(&pool, moved, target).await, 1);
    assert_eq!(count(&pool, queued, target).await, 1);
    assert_eq!(count(&pool, plays, target).await, 3);

    undo_merge(&pool, merge.id).await.unwrap();
    assert_eq!(count(&pool, moved, source).await, 1);
    assert_eq!(count(&pool, queued, source).await, 1);
    assert_eq!(count(&pool, plays, source).await, 3);
}

/// Par con el mismo ISRC para las pruebas de actividad entre fusión y deshacer.
async fn seed_isrc_pair(pool: &Pool<Sqlite>) -> (i64, i64) {
    let source = seed_track(pool, "Marea", "Los Inventados", Some("XXAAA0000009"), None).await;
    let target = seed_track(
        pool,
        "Marea",
        "Los Inventados",
        Some("XX-AAA-00-00009"),
        None,
    )
    .await;
    (source, target)
}

async fn text(pool: &Pool<Sqlite>, sql: String) -> String {
    sqlx::query_scalar(&sql)
        .fetch_one(pool)
        .await
        .expect("texto")
}

#[tokio::test]
async fn avanzar_la_cola_del_reproductor_no_impide_deshacer() {
    let pool = migrated_pool().await;
    let (source, target) = seed_isrc_pair(&pool).await;
    exec(
        &pool,
        format!(
            "INSERT INTO player_queue_entries (entry_id, track_id, kind, position)
             VALUES ('e-1', {source}, 'current', 0), ('e-2', {source}, 'pending', 0)"
        ),
    )
    .await;

    let merge = merge_tracks(&pool, source, target).await.unwrap();
    exec(
        &pool,
        "UPDATE player_queue_entries SET kind = 'history', position = 3 WHERE entry_id = 'e-1'"
            .into(),
    )
    .await;
    exec(
        &pool,
        "DELETE FROM player_queue_entries WHERE entry_id = 'e-2'".into(),
    )
    .await;
    undo_merge(&pool, merge.id).await.unwrap();

    let row = text(
        &pool,
        "SELECT group_concat(entry_id || ':' || track_id || ':' || kind || ':' || position)
         FROM player_queue_entries"
            .into(),
    )
    .await;
    assert_eq!(row, format!("e-1:{source}:history:3"));
}

#[tokio::test]
async fn terminar_la_descarga_encolada_no_impide_deshacer() {
    let pool = migrated_pool().await;
    let (source, target) = seed_isrc_pair(&pool).await;
    exec(
        &pool,
        format!("INSERT INTO download_queue (track_id, status) VALUES ({source}, 'queued')"),
    )
    .await;

    let merge = merge_tracks(&pool, source, target).await.unwrap();
    exec(
        &pool,
        "UPDATE download_queue SET status = 'complete', progress_percent = 100".into(),
    )
    .await;
    undo_merge(&pool, merge.id).await.unwrap();

    let row = text(
        &pool,
        "SELECT track_id || ':' || status FROM download_queue".into(),
    )
    .await;
    assert_eq!(row, format!("{source}:complete"));
}

#[tokio::test]
async fn deshacer_conserva_las_escuchas_posteriores_a_la_fusion() {
    let pool = migrated_pool().await;
    let (source, target) = seed_isrc_pair(&pool).await;
    exec(
        &pool,
        format!(
            "UPDATE tracks SET play_count = 3, last_played = '2024-01-01 00:00:00'
             WHERE id = {source}"
        ),
    )
    .await;

    let merge = merge_tracks(&pool, source, target).await.unwrap();
    exec(
        &pool,
        format!(
            "UPDATE tracks SET play_count = play_count + 2, last_played = '2025-01-01 00:00:00'
             WHERE id = {target}"
        ),
    )
    .await;
    undo_merge(&pool, merge.id).await.unwrap();

    let plays = |id: i64| {
        format!("SELECT play_count || '|' || ifnull(last_played, '') FROM tracks WHERE id = {id}")
    };
    assert_eq!(text(&pool, plays(source)).await, "3|2024-01-01 00:00:00");
    assert_eq!(text(&pool, plays(target)).await, "2|2025-01-01 00:00:00");
}

/// `favorito:decisiones` de una pista.
async fn favorite_state(pool: &Pool<Sqlite>, track_id: i64) -> String {
    text(
        pool,
        format!(
            "SELECT is_favorite || ':' || ifnull((
                 SELECT is_favorite || '/' || local_only || '@' || updated_at
                 FROM favorite_local_overrides
                 WHERE entity_type = 'track' AND entity_id = tracks.id), '-')
             FROM tracks WHERE id = {track_id}"
        ),
    )
    .await
}

async fn seed_choice(pool: &Pool<Sqlite>, track_id: i64, favorite: i64, at: &str) {
    exec(
        pool,
        format!(
            "INSERT INTO favorite_local_overrides
                 (entity_type, entity_id, is_favorite, local_only, updated_at)
             VALUES ('track', {track_id}, {favorite}, {favorite}, '{at}')"
        ),
    )
    .await;
    exec(
        pool,
        format!("UPDATE tracks SET is_favorite = {favorite} WHERE id = {track_id}"),
    )
    .await;
}

#[tokio::test]
async fn el_favorito_local_viaja_con_la_fusion_y_vuelve_al_deshacer() {
    let pool = migrated_pool().await;
    let (source, target) = seed_isrc_pair(&pool).await;
    seed_choice(&pool, source, 1, "2025-01-01 00:00:00").await;

    let merge = merge_tracks(&pool, source, target).await.unwrap();
    assert_eq!(
        favorite_state(&pool, target).await,
        "1:1/1@2025-01-01 00:00:00"
    );
    assert_eq!(favorite_state(&pool, source).await, "0:-");

    undo_merge(&pool, merge.id).await.unwrap();
    assert_eq!(
        favorite_state(&pool, source).await,
        "1:1/1@2025-01-01 00:00:00"
    );
    assert_eq!(favorite_state(&pool, target).await, "0:-");
}

#[tokio::test]
async fn entre_dos_decisiones_de_corazon_gana_la_mas_reciente() {
    let pool = migrated_pool().await;
    let (source, target) = seed_isrc_pair(&pool).await;
    seed_choice(&pool, source, 0, "2025-06-01 00:00:00").await;
    seed_choice(&pool, target, 1, "2025-01-01 00:00:00").await;

    let merge = merge_tracks(&pool, source, target).await.unwrap();
    assert_eq!(
        favorite_state(&pool, target).await,
        "0:0/0@2025-06-01 00:00:00"
    );

    undo_merge(&pool, merge.id).await.unwrap();
    assert_eq!(
        favorite_state(&pool, source).await,
        "0:0/0@2025-06-01 00:00:00"
    );
    assert_eq!(
        favorite_state(&pool, target).await,
        "1:1/1@2025-01-01 00:00:00"
    );
}

#[tokio::test]
async fn la_revision_de_descarga_sigue_a_la_pista_y_vuelve_al_deshacer() {
    let pool = migrated_pool().await;
    let (source, target) = seed_isrc_pair(&pool).await;
    exec(
        &pool,
        format!(
            "INSERT INTO download_reviews (queue_id, track_id, kind, title, artist, evidence,
                 quarantined_path, destination_path, download_result)
             VALUES (1, {source}, 'edition_variant', 'Marea', 'Los Inventados', 'e',
                 '/q', '/d', '{{}}')"
        ),
    )
    .await;
    let reviews = "SELECT COUNT(*) FROM download_reviews WHERE track_id = ?";

    let merge = merge_tracks(&pool, source, target).await.unwrap();
    assert_eq!(count(&pool, reviews, target).await, 1);

    undo_merge(&pool, merge.id).await.unwrap();
    assert_eq!(count(&pool, reviews, source).await, 1);
}

#[tokio::test]
async fn una_fusion_encadenada_con_reproducciones_bloquea_deshacer_la_anterior() {
    let pool = migrated_pool().await;
    let a = seed_track(&pool, "A", "X", None, Some("fp")).await;
    let b = seed_track(&pool, "B", "X", None, Some("fp")).await;
    let c = seed_track(&pool, "C", "X", None, Some("fp")).await;
    exec(
        &pool,
        format!(
            "UPDATE tracks SET play_count = 3, last_played = '2024-06-01 00:00:00' WHERE id = {a}"
        ),
    )
    .await;
    exec(
        &pool,
        format!(
            "UPDATE tracks SET play_count = 2, last_played = '2024-01-01 00:00:00' WHERE id = {b}"
        ),
    )
    .await;
    exec(
        &pool,
        format!(
            "UPDATE tracks SET play_count = 1, last_played = '2024-03-01 00:00:00' WHERE id = {c}"
        ),
    )
    .await;

    let first = merge_tracks(&pool, a, b).await.unwrap();
    let second = merge_tracks(&pool, b, c).await.unwrap();

    let expected = vec![format!("track {b} was merged into track {c} afterwards")];
    assert_eq!(undo_blockers(&pool, first.id).await.unwrap(), expected);
    let err = undo_merge(&pool, first.id).await.unwrap_err();
    assert!(
        matches!(&err, TrackMergeError::Conflict(reasons) if reasons == &expected),
        "{err:?}"
    );

    let plays = |id: i64| {
        format!("SELECT play_count || '|' || ifnull(last_played, '') FROM tracks WHERE id = {id}")
    };
    assert_eq!(text(&pool, plays(a)).await, "0|2024-06-01 00:00:00");
    assert_eq!(text(&pool, plays(b)).await, "0|2024-06-01 00:00:00");
    assert_eq!(text(&pool, plays(c)).await, "6|2024-06-01 00:00:00");

    undo_merge(&pool, second.id).await.unwrap();
    undo_merge(&pool, first.id).await.unwrap();
    assert_eq!(text(&pool, plays(a)).await, "3|2024-06-01 00:00:00");
    assert_eq!(text(&pool, plays(b)).await, "2|2024-01-01 00:00:00");
    assert_eq!(text(&pool, plays(c)).await, "1|2024-03-01 00:00:00");
}

#[tokio::test]
async fn una_fusion_encadenada_con_estado_arrastrado_bloquea_deshacer_la_anterior() {
    let pool = migrated_pool().await;
    let a = seed_track(&pool, "A", "X", None, Some("fp")).await;
    let b = seed_track(&pool, "B", "X", None, Some("fp")).await;
    let c = seed_track(&pool, "C", "X", None, Some("fp")).await;
    seed_choice(&pool, a, 1, "2025-01-01 00:00:00").await;
    exec(
        &pool,
        format!(
            "INSERT INTO download_reviews (queue_id, track_id, kind, title, artist, evidence,
                 quarantined_path, destination_path, download_result)
             VALUES (1, {a}, 'edition_variant', 'A', 'X', 'e', '/q', '/d', '{{}}')"
        ),
    )
    .await;
    exec(
        &pool,
        format!("UPDATE tracks SET is_favorite = 1 WHERE id = {b}"),
    )
    .await;

    let first = merge_tracks(&pool, a, b).await.unwrap();
    let second = merge_tracks(&pool, b, c).await.unwrap();

    let expected = vec![format!("track {b} was merged into track {c} afterwards")];
    assert_eq!(undo_blockers(&pool, first.id).await.unwrap(), expected);
    let err = undo_merge(&pool, first.id).await.unwrap_err();
    assert!(
        matches!(&err, TrackMergeError::Conflict(reasons) if reasons == &expected),
        "{err:?}"
    );

    let reviews = "SELECT COUNT(*) FROM download_reviews WHERE track_id = ?";
    assert_eq!(favorite_state(&pool, a).await, "0:-");
    assert_eq!(favorite_state(&pool, b).await, "0:-");
    assert_eq!(favorite_state(&pool, c).await, "1:1/1@2025-01-01 00:00:00");
    assert_eq!(count(&pool, reviews, a).await, 0);
    assert_eq!(count(&pool, reviews, b).await, 0);
    assert_eq!(count(&pool, reviews, c).await, 1);

    undo_merge(&pool, second.id).await.unwrap();
    undo_merge(&pool, first.id).await.unwrap();
    assert_eq!(favorite_state(&pool, a).await, "1:1/1@2025-01-01 00:00:00");
    assert_eq!(favorite_state(&pool, b).await, "1:-");
    assert_eq!(favorite_state(&pool, c).await, "0:-");
    assert_eq!(count(&pool, reviews, a).await, 1);
    assert_eq!(count(&pool, reviews, b).await, 0);
    assert_eq!(count(&pool, reviews, c).await, 0);
    let overrides: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM favorite_local_overrides WHERE entity_type = 'track'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(overrides, 1);
}

async fn read_identity_epoch(pool: &SqlitePool) -> i64 {
    sqlx::query_scalar("SELECT epoch FROM identity_duplicate_epoch WHERE id = 1")
        .fetch_one(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn identity_duplicates_cache_reuses_epoch_coalesces_and_invalidates_on_write() {
    use crate::commands::library_query::{
        query_library_cached, query_library_counts_cached, DuplicatesFilter, LibraryQuery,
    };
    use crate::services::identity_duplicates::IdentityDuplicatesCache;

    let pool = migrated_pool().await;
    let f = seed_identity_pair(&pool).await;
    let lonely = seed_track(&pool, "Faro", "Los Inventados", None, None).await;
    add_entry(&pool, f.spotify_account, lonely, 0).await;

    let cache = IdentityDuplicatesCache::default();

    // Concurrent calls for the same epoch coalesce into a single computation.
    let (r1, r2, r3) = tokio::join!(
        cache.get_or_compute(&pool),
        cache.get_or_compute(&pool),
        cache.get_or_compute(&pool),
    );
    assert_eq!(r1.unwrap().len(), 2);
    assert_eq!(r2.unwrap().len(), 2);
    assert_eq!(r3.unwrap().len(), 2);
    assert_eq!(cache.computation_count(), 1);

    // Repeated query_library_counts_cached and query_library_cached calls with
    // varying search text / filters reuse the cached IDs without recomputing.
    let c_all = query_library_counts_cached(&pool, &cache, LibraryQuery::default())
        .await
        .unwrap();
    assert_eq!(c_all.duplicates, 2);

    let c_search = query_library_counts_cached(
        &pool,
        &cache,
        LibraryQuery {
            text: Some("Faro".to_string()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(c_search.duplicates, 0);

    let c_fav = query_library_counts_cached(
        &pool,
        &cache,
        LibraryQuery {
            favorites_only: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(c_fav.duplicates, 1);

    let page_only = query_library_cached(
        &pool,
        &cache,
        LibraryQuery {
            duplicates: Some(DuplicatesFilter::Only),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(page_only.total, 2);
    assert_eq!(
        cache.computation_count(),
        1,
        "no catalog write occurred so find_merge_groups must run at most once"
    );

    // Merging invalidates the epoch and recomputes fresh duplicate counts.
    let epoch_before_merge = read_identity_epoch(&pool).await;
    merge_identity_groups(&pool, &[group(f.keep, f.fold)])
        .await
        .unwrap();
    assert!(read_identity_epoch(&pool).await > epoch_before_merge);

    let c_after = query_library_counts_cached(&pool, &cache, LibraryQuery::default())
        .await
        .unwrap();
    assert_eq!(c_after.duplicates, 0);
    assert_eq!(cache.computation_count(), 2);
}

#[tokio::test]
async fn identity_duplicate_epoch_triggers_cover_all_catalog_tables() {
    let pool = migrated_pool().await;
    let f = seed_identity_pair(&pool).await;

    let mut prev = read_identity_epoch(&pool).await;
    let mut bump = |label: &str, now: i64| {
        assert!(
            now > prev,
            "expected epoch to increment after {label}: before={prev}, after={now}"
        );
        prev = now;
    };

    // tracks: UPDATE
    exec(
        &pool,
        format!("UPDATE tracks SET title = title WHERE id = {}", f.keep),
    )
    .await;
    bump("tracks UPDATE", read_identity_epoch(&pool).await);

    // albums: INSERT / UPDATE / DELETE
    exec(
        &pool,
        "INSERT INTO albums (id, title) VALUES (9001, 'E1')".to_string(),
    )
    .await;
    bump("albums INSERT", read_identity_epoch(&pool).await);
    exec(
        &pool,
        "UPDATE albums SET title = 'E2' WHERE id = 9001".to_string(),
    )
    .await;
    bump("albums UPDATE", read_identity_epoch(&pool).await);
    exec(&pool, "DELETE FROM albums WHERE id = 9001".to_string()).await;
    bump("albums DELETE", read_identity_epoch(&pool).await);

    // artists: INSERT / UPDATE / DELETE
    exec(
        &pool,
        "INSERT INTO artists (id, name) VALUES (9002, 'EpochArtist')".to_string(),
    )
    .await;
    bump("artists INSERT", read_identity_epoch(&pool).await);
    exec(
        &pool,
        "UPDATE artists SET name = 'EpochArtist2' WHERE id = 9002".to_string(),
    )
    .await;
    bump("artists UPDATE", read_identity_epoch(&pool).await);

    // track_artists: INSERT / UPDATE / DELETE
    exec(
        &pool,
        format!(
            "INSERT INTO track_artists (track_id, artist_id, role) VALUES ({}, 9002, 'featured')",
            f.keep
        ),
    )
    .await;
    bump("track_artists INSERT", read_identity_epoch(&pool).await);
    exec(
        &pool,
        format!(
            "UPDATE track_artists SET role = 'remixer' WHERE track_id = {} AND artist_id = 9002",
            f.keep
        ),
    )
    .await;
    bump("track_artists UPDATE", read_identity_epoch(&pool).await);
    exec(
        &pool,
        format!(
            "DELETE FROM track_artists WHERE track_id = {} AND artist_id = 9002",
            f.keep
        ),
    )
    .await;
    bump("track_artists DELETE", read_identity_epoch(&pool).await);
    exec(&pool, "DELETE FROM artists WHERE id = 9002".to_string()).await;
    bump("artists DELETE", read_identity_epoch(&pool).await);

    // track_duplicate_dismissals: INSERT / UPDATE / DELETE
    let lo = f.keep.min(f.fold);
    let hi = f.keep.max(f.fold);
    exec(
        &pool,
        format!(
            "INSERT INTO track_duplicate_dismissals (track_id, linked_track_id, reason, key_value) \
             VALUES ({lo}, {hi}, 'isrc', 'epoch-test')"
        ),
    )
    .await;
    bump(
        "track_duplicate_dismissals INSERT",
        read_identity_epoch(&pool).await,
    );
    exec(
        &pool,
        format!(
            "UPDATE track_duplicate_dismissals SET undone_at = datetime('now') \
             WHERE track_id = {lo} AND linked_track_id = {hi}"
        ),
    )
    .await;
    bump(
        "track_duplicate_dismissals UPDATE",
        read_identity_epoch(&pool).await,
    );
    exec(
        &pool,
        format!(
            "DELETE FROM track_duplicate_dismissals WHERE track_id = {lo} AND linked_track_id = {hi}"
        ),
    )
    .await;
    bump(
        "track_duplicate_dismissals DELETE",
        read_identity_epoch(&pool).await,
    );

    // downloads: INSERT / UPDATE / DELETE
    exec(
        &pool,
        format!(
            "INSERT INTO downloads (track_id, file_path, file_format) \
             VALUES ({}, '/tmp/epoch-test.flac', 'FLAC')",
            f.keep
        ),
    )
    .await;
    bump("downloads INSERT", read_identity_epoch(&pool).await);
    exec(
        &pool,
        format!(
            "UPDATE downloads SET file_format = 'WAV' WHERE track_id = {}",
            f.keep
        ),
    )
    .await;
    bump("downloads UPDATE", read_identity_epoch(&pool).await);
    exec(
        &pool,
        format!("DELETE FROM downloads WHERE track_id = {}", f.keep),
    )
    .await;
    bump("downloads DELETE", read_identity_epoch(&pool).await);

    // track_sources: INSERT / UPDATE / DELETE
    exec(
        &pool,
        format!(
            "INSERT INTO track_sources (track_id, service_id, service_track_id) \
             VALUES ({}, 2, 'epoch-src-1')",
            f.keep
        ),
    )
    .await;
    bump("track_sources INSERT", read_identity_epoch(&pool).await);
    exec(
        &pool,
        format!(
            "UPDATE track_sources SET available = 0 WHERE track_id = {} AND service_track_id = 'epoch-src-1'",
            f.keep
        ),
    )
    .await;
    bump("track_sources UPDATE", read_identity_epoch(&pool).await);
    exec(
        &pool,
        format!(
            "DELETE FROM track_sources WHERE track_id = {} AND service_track_id = 'epoch-src-1'",
            f.keep
        ),
    )
    .await;
    bump("track_sources DELETE", read_identity_epoch(&pool).await);

    // library_memberships: INSERT / UPDATE / DELETE
    exec(
        &pool,
        format!(
            "INSERT INTO library_memberships (account_id, track_id, collection_type, collection_id) \
             VALUES ({}, {}, 'album', 'ep-alb-1')",
            f.spotify_account, f.keep
        ),
    )
    .await;
    bump(
        "library_memberships INSERT",
        read_identity_epoch(&pool).await,
    );
    exec(
        &pool,
        format!(
            "UPDATE library_memberships SET collection_id = 'ep-alb-2' \
             WHERE account_id = {} AND track_id = {} AND collection_type = 'album'",
            f.spotify_account, f.keep
        ),
    )
    .await;
    bump(
        "library_memberships UPDATE",
        read_identity_epoch(&pool).await,
    );
    exec(
        &pool,
        format!(
            "DELETE FROM library_memberships WHERE account_id = {} AND track_id = {} AND collection_type = 'album'",
            f.spotify_account, f.keep
        ),
    )
    .await;
    bump(
        "library_memberships DELETE",
        read_identity_epoch(&pool).await,
    );

    // track_merges: INSERT (via identity merge), UPDATE (via undo), and DELETE
    let applied = merge_identity_groups(&pool, &[group(f.keep, f.fold)])
        .await
        .unwrap();
    assert_eq!(applied, 1);
    bump("track_merges INSERT", read_identity_epoch(&pool).await);
    let merge_id = list_merges(&pool).await.unwrap()[0].id;
    undo_merge(&pool, merge_id).await.unwrap();
    bump("track_merges UPDATE", read_identity_epoch(&pool).await);
    exec(
        &pool,
        format!("DELETE FROM track_merges WHERE id = {merge_id}"),
    )
    .await;
    bump("track_merges DELETE", read_identity_epoch(&pool).await);
}

#[tokio::test]
async fn query_library_counts_include_duplicates_false_skips_find_merge_groups() {
    use crate::commands::library_query::{query_library_counts_cached, LibraryQuery};
    use crate::services::identity_duplicates::IdentityDuplicatesCache;

    // Default deserialization keeps include_duplicates = true for backward compatibility.
    let parsed_default: LibraryQuery = serde_json::from_str("{}").unwrap();
    assert!(parsed_default.include_duplicates);
    let parsed_false: LibraryQuery =
        serde_json::from_str(r#"{"includeDuplicates": false}"#).unwrap();
    assert!(!parsed_false.include_duplicates);

    let pool = migrated_pool().await;
    let f = seed_identity_pair(&pool).await;
    let lonely = seed_track(&pool, "Faro", "Los Inventados", None, None).await;
    add_entry(&pool, f.spotify_account, lonely, 0).await;

    let cache = IdentityDuplicatesCache::default();
    let counts = query_library_counts_cached(
        &pool,
        &cache,
        LibraryQuery {
            include_duplicates: false,
            ..Default::default()
        },
    )
    .await
    .unwrap();

    assert_eq!(counts.total, 3);
    assert_eq!(counts.duplicates, 0);
    assert_eq!(
        cache.computation_count(),
        0,
        "include_duplicates=false with duplicates=None must skip find_merge_groups"
    );
}
