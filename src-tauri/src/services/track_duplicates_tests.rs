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
async fn la_misma_huella_forma_un_grupo_y_otra_huella_no() {
    let pool = migrated_pool().await;
    let a = seed_track(&pool, "A", "X", None, Some("AQADtFmUaEk")).await;
    let b = seed_track(&pool, "B", "Y", None, Some(" AQADtFmUaEk")).await;
    // Igualdad exacta de la huella: las tolerancias son de #73.
    seed_track(&pool, "A", "X", None, Some("AQADtFmUaEl")).await;

    let clusters = list_clusters(&pool).await.unwrap();
    assert_eq!(clusters.len(), 1);
    assert_eq!(clusters[0].track_ids, vec![a, b]);
    assert_eq!(
        clusters[0].reasons,
        BTreeSet::from([DuplicateReason::Fingerprint])
    );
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
            ("track_sources", "absorbed"),
            ("library_entries", "absorbed"),
            ("sync_quarantine", "absorbed"),
            ("library_memberships", "absorbed"),
            ("downloads", "kept"),
        ]
        .map(|(t, a)| (t.to_string(), a.to_string()))
    );
    let item = |table: &str| {
        merge
            .items
            .iter()
            .find(|item| item.table_name == table)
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
    // El destino no se reescribe.
    let target_entry_row: (i64, i64) =
        sqlx::query_as("SELECT track_id, is_purchased FROM library_entries WHERE id = ?")
            .bind(target_entry)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(target_entry_row, (target, 0));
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
async fn deshacer_no_fuerza_si_una_fila_movida_cambio_despues() {
    let pool = migrated_pool().await;
    let (source, target) = seed_mixed(&pool).await;
    let merge = merge_tracks(&pool, source, target).await.unwrap();
    let moved_playlist_row = merge
        .items
        .iter()
        .find(|item| item.table_name == "playlist_tracks")
        .unwrap()
        .row_id;
    sqlx::query("UPDATE playlist_tracks SET position = 7 WHERE id = ?")
        .bind(moved_playlist_row)
        .execute(&pool)
        .await
        .unwrap();
    let after_change = library_snapshot(&pool).await;

    let blockers = undo_blockers(&pool, merge.id).await.unwrap();
    assert_eq!(
        blockers,
        vec![format!(
            "playlist_tracks {moved_playlist_row} changed after the merge"
        )]
    );
    let err = undo_merge(&pool, merge.id).await.unwrap_err();
    assert_eq!(err, TrackMergeError::Conflict(blockers));
    assert!(err.to_string().starts_with("Conflict: "));

    assert_eq!(library_snapshot(&pool).await, after_change, "nada cambia");
    let status: String = sqlx::query_scalar("SELECT status FROM track_merges WHERE id = ?")
        .bind(merge.id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(status, "applied");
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
async fn deshacer_no_fuerza_si_falta_una_pista() {
    let pool = migrated_pool().await;
    let target = seed_track(&pool, "Song", "Artist", None, Some("fp")).await;
    let source = seed_track(&pool, "Song", "Artist", None, Some("fp")).await;
    let merge = merge_tracks(&pool, source, target).await.unwrap();
    sqlx::query("DELETE FROM tracks WHERE id = ?")
        .bind(source)
        .execute(&pool)
        .await
        .unwrap();

    let blockers = undo_blockers(&pool, merge.id).await.unwrap();
    assert_eq!(blockers, vec![format!("track {source} no longer exists")]);
    assert!(matches!(
        undo_merge(&pool, merge.id).await,
        Err(TrackMergeError::Conflict(_))
    ));
    // El registro sobrevive al borrado de la pista: no tiene FK a `tracks`.
    assert_eq!(list_merges(&pool).await.unwrap().len(), 1);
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

    // Lo que movió la primera lo volvió a mover la segunda.
    let err = undo_merge(&pool, first.id).await.unwrap_err();
    assert!(
        matches!(&err, TrackMergeError::Conflict(r) if r.len() == 2),
        "{err:?}"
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
