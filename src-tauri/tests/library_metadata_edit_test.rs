//! Edición de metadatos por lotes — L06 (issue #456, spec #103).
//!
//! Fixture determinista sobre SQLite `:memory:` recién migrada. La costura
//! probada es el núcleo con el pool (`preview_library_action_inner` /
//! `run_library_action_inner`), no el comando de Tauri.
//!
//! Cobertura de los criterios del issue:
//! - solo se escriben los campos elegidos explícitamente;
//! - ISRC, MusicBrainz e ids de proveedor quedan intactos;
//! - la edición escribe el bloqueo manual de #80 (`enrichment_status`);
//! - la vista previa omite «sin campo que editar» y «campo bloqueado»;
//! - una contradicción material pendiente no se pisa a ciegas y conserva su
//!   rastro; elegir el valor del proveedor la resuelve;
//! - repetir la edición es idempotente;
//! - un bloque fallido se revierte entero y no impide el siguiente;
//! - los eventos siguen siendo agregados (uno por bloque y uno final).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;
use syncify_tauri_lib::commands::library_actions::{
    is_protected_metadata_field, preview_library_action_inner, run_library_action_inner,
    LibraryActionCallback, LibraryActionPreview, LibraryActionProgress, LibraryActionSummary,
    LibraryBatchAction, LibrarySelection,
};

async fn fresh_pool() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();
    pool
}

/// T1 y T2 comparten artista y álbum. T1 lleva todos los identificadores
/// protegidos y una fuente de proveedor para comprobar que la edición no los
/// toca.
async fn seed() -> SqlitePool {
    let pool = fresh_pool().await;
    sqlx::query("INSERT INTO artists (id, name) VALUES (1, 'Old Artist')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO albums (id, title) VALUES (1, 'Old Album')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO tracks \
         (id, title, album_id, release_year, isrc, musicbrainz_id, spotify_id, qobuz_id, \
          genre, record_label) VALUES \
         (1, 'Old Title', 1, 1999, 'ISRC-1', 'mb-1', 'sp-1', 'qb-1', 'Old Genre', 'Old Label'), \
         (2, 'Same Title', 1, 2000, 'ISRC-2', 'mb-2', 'sp-2', 'qb-2', 'Rock', 'Label 2')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO track_artists (track_id, artist_id, role) VALUES (1, 1, 'primary'), (2, 1, 'primary')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO track_sources \
         (track_id, service_id, service_track_id, format, available, availability_status) \
         VALUES (1, 2, 'qb-source-1', 'FLAC', 1, 'available')",
    )
    .execute(&pool)
    .await
    .unwrap();
    pool
}

fn edit_action(fields: &[(&str, Value)]) -> LibraryBatchAction {
    let fields: BTreeMap<String, Value> = fields
        .iter()
        .map(|(key, value)| ((*key).to_string(), value.clone()))
        .collect();
    LibraryBatchAction::EditMetadata { fields }
}

fn ids(ids: &[i64]) -> LibrarySelection {
    LibrarySelection::Ids { ids: ids.to_vec() }
}

fn noop_progress(_: &LibraryActionProgress) {}
fn noop_finished(_: &LibraryActionSummary) {}

async fn run_preview(
    pool: &SqlitePool,
    selection: &LibrarySelection,
    action: &LibraryBatchAction,
) -> LibraryActionPreview {
    preview_library_action_inner(pool, selection, action)
        .await
        .expect("preview")
}

async fn run_action(
    pool: &SqlitePool,
    selection: LibrarySelection,
    action: LibraryBatchAction,
    expected: Option<(i64, i64)>,
) -> LibraryActionSummary {
    let emitter = LibraryActionCallback(
        noop_progress as fn(&LibraryActionProgress),
        noop_finished as fn(&LibraryActionSummary),
    );
    run_library_action_inner(
        pool,
        selection,
        action,
        expected.map(|(total, _)| total),
        expected.map(|(_, eligible)| eligible),
        &emitter,
    )
    .await
    .expect("run")
}

fn omission_count(preview: &LibraryActionPreview, reason: &str) -> i64 {
    preview
        .omissions
        .iter()
        .find(|omission| omission.reason == reason)
        .map_or(0, |omission| omission.count)
}

#[test]
fn identificadores_protegidos_se_clasifican_en_una_sola_funcion() {
    for field in [
        "isrc",
        "ISRC",
        "musicbrainz_id",
        "musicbrainzId",
        "mbTrackId",
        "spotifyId",
        "qobuz_id",
        "serviceTrackId",
        "provider_id",
    ] {
        assert!(
            is_protected_metadata_field(field),
            "'{field}' debe estar protegido"
        );
    }
    for field in ["title", "artist", "albumName", "year", "genre", "label"] {
        assert!(
            !is_protected_metadata_field(field),
            "'{field}' no es un identificador"
        );
    }
}

#[tokio::test]
async fn solo_escribe_los_campos_elegidos_y_no_toca_identificadores() {
    let pool = seed().await;
    let action = edit_action(&[
        ("title", json!("New Title")),
        ("artist", json!("New Artist")),
        ("album", json!("New Album")),
        ("year", json!(2024)),
        ("genre", json!("New Genre")),
        ("label", json!("New Label")),
        ("trackNumber", json!(7)),
        ("discNumber", json!(2)),
        ("explicit", json!(true)),
        // Campos protegidos: se aceptan en el contrato y se ignoran.
        ("isrc", json!("HACKED-ISRC")),
        ("musicbrainzId", json!("HACKED-MB")),
        ("spotifyId", json!("HACKED-SP")),
        ("qobuzId", json!("HACKED-QB")),
        ("serviceTrackId", json!("HACKED-SERVICE")),
    ]);

    let preview = run_preview(&pool, &ids(&[1]), &action).await;
    assert_eq!(preview.action, "edit_metadata");
    assert_eq!(preview.total, 1);
    assert_eq!(preview.eligible, 1);
    assert_eq!(preview.omitted, 0);

    let summary = run_action(
        &pool,
        ids(&[1]),
        action,
        Some((preview.total, preview.eligible)),
    )
    .await;
    assert_eq!(summary.succeeded, 1);
    assert_eq!(summary.failed, 0);
    assert_eq!(summary.skipped, 0);
    assert!(!summary.recalculated);

    let (title, year, genre, label, track_number, disc_number, explicit, isrc, mb, spotify, qobuz): (
        String,
        Option<i32>,
        Option<String>,
        Option<String>,
        Option<i32>,
        Option<i32>,
        Option<i64>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
    ) = sqlx::query_as(
        "SELECT title, release_year, genre, record_label, track_number, disc_number, \
                explicit, isrc, musicbrainz_id, spotify_id, qobuz_id \
         FROM tracks WHERE id = 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(title, "New Title");
    assert_eq!(year, Some(2024));
    assert_eq!(genre.as_deref(), Some("New Genre"));
    assert_eq!(label.as_deref(), Some("New Label"));
    assert_eq!(track_number, Some(7));
    assert_eq!(disc_number, Some(2));
    assert_eq!(explicit, Some(1));
    assert_eq!(isrc.as_deref(), Some("ISRC-1"));
    assert_eq!(mb.as_deref(), Some("mb-1"));
    assert_eq!(spotify.as_deref(), Some("sp-1"));
    assert_eq!(qobuz.as_deref(), Some("qb-1"));

    let album: String = sqlx::query_scalar(
        "SELECT al.title FROM tracks t JOIN albums al ON al.id = t.album_id WHERE t.id = 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(album, "New Album");

    let primary_artists: Vec<(String, String)> = sqlx::query_as(
        "SELECT a.name, ta.role FROM track_artists ta JOIN artists a ON a.id = ta.artist_id \
         WHERE ta.track_id = 1 AND COALESCE(ta.role, 'primary') = 'primary'",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        primary_artists,
        vec![("New Artist".to_string(), "primary".to_string())]
    );

    let source_id: String =
        sqlx::query_scalar("SELECT service_track_id FROM track_sources WHERE track_id = 1")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(source_id, "qb-source-1");

    let status: String = sqlx::query_scalar("SELECT enrichment_status FROM tracks WHERE id = 1")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(status, "manual", "el bloqueo manual de #80 queda escrito");

    // Repetir no vuelve a escribir: todo es no_field_to_edit.
    let preview_again = run_preview(
        &pool,
        &ids(&[1]),
        &edit_action(&[
            ("title", json!("New Title")),
            ("artist", json!("New Artist")),
            ("album", json!("New Album")),
            ("year", json!(2024)),
            ("isrc", json!("HACKED-ISRC")),
        ]),
    )
    .await;
    assert_eq!(preview_again.eligible, 0);
    assert_eq!(omission_count(&preview_again, "no_field_to_edit"), 1);
    let second = run_action(
        &pool,
        ids(&[1]),
        edit_action(&[
            ("title", json!("New Title")),
            ("artist", json!("New Artist")),
            ("album", json!("New Album")),
            ("year", json!(2024)),
        ]),
        None,
    )
    .await;
    assert_eq!(second.succeeded, 0);
    assert_eq!(second.skipped, 1);
    let primary_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM track_artists \
         WHERE track_id = 1 AND COALESCE(role, 'primary') = 'primary'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(primary_count, 1, "repetir no duplica el artista primario");
}

#[tokio::test]
async fn la_vista_previa_explica_sin_campo_y_campo_bloqueado() {
    let pool = seed().await;

    let protected_only = run_preview(
        &pool,
        &ids(&[1, 2]),
        &edit_action(&[("isrc", json!("NOPE")), ("musicbrainzId", json!("NOPE"))]),
    )
    .await;
    assert_eq!(protected_only.eligible, 0);
    assert_eq!(omission_count(&protected_only, "locked_field"), 2);

    let empty = run_preview(&pool, &ids(&[1, 2]), &edit_action(&[])).await;
    assert_eq!(empty.eligible, 0);
    assert_eq!(omission_count(&empty, "no_field_to_edit"), 2);

    // `null` y texto en blanco son «no elegido», no un borrado.
    let blank = run_preview(
        &pool,
        &ids(&[1, 2]),
        &edit_action(&[("title", Value::Null), ("artist", json!("  "))]),
    )
    .await;
    assert_eq!(blank.eligible, 0);
    assert_eq!(omission_count(&blank, "no_field_to_edit"), 2);

    // El valor elegido ya es el actual: no hay nada que escribir.
    let unchanged = run_preview(
        &pool,
        &ids(&[2]),
        &edit_action(&[("title", json!("Same Title"))]),
    )
    .await;
    assert_eq!(unchanged.eligible, 0);
    assert_eq!(omission_count(&unchanged, "no_field_to_edit"), 1);

    // Un campo desconocido rechaza la acción entera, no se ignora en silencio.
    let error = preview_library_action_inner(
        &pool,
        &ids(&[1]),
        &edit_action(&[("no_such_field", json!("x"))]),
    )
    .await
    .expect_err("campo desconocido");
    assert!(error.contains("desconocido"), "{error}");
}

async fn seed_pending_review(pool: &SqlitePool) {
    sqlx::query(
        "INSERT INTO metadata_reviews \
         (track_id, field, service_id, service_track_id, local_value, provider_value) \
         VALUES (1, 'artist', 2, 'qb-source-1', 'Old Artist', 'Provider Artist')",
    )
    .execute(pool)
    .await
    .unwrap();
}

#[tokio::test]
async fn una_contradiccion_pendiente_no_se_pisa_y_conserva_su_rastro() {
    let pool = seed().await;
    seed_pending_review(&pool).await;

    // Una tercera versión no resuelve la contradicción: se omite.
    let third = edit_action(&[("artist", json!("Third Artist"))]);
    let preview = run_preview(&pool, &ids(&[1]), &third).await;
    assert_eq!(preview.eligible, 0);
    assert_eq!(omission_count(&preview, "metadata_review_pending"), 1);
    let summary = run_action(&pool, ids(&[1]), third, None).await;
    assert_eq!(summary.succeeded, 0);
    assert_eq!(summary.skipped, 1);
    let local_artist: String = sqlx::query_scalar(
        "SELECT a.name FROM track_artists ta JOIN artists a ON a.id = ta.artist_id \
         WHERE ta.track_id = 1 AND COALESCE(ta.role, 'primary') = 'primary'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(local_artist, "Old Artist");
    let status: String =
        sqlx::query_scalar("SELECT status FROM metadata_reviews WHERE track_id = 1")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(status, "pending", "la contradicción sigue revisable");

    // Un campo no material sí se puede editar sin tocar la revisión.
    let title = run_action(
        &pool,
        ids(&[1]),
        edit_action(&[("title", json!("Side Title"))]),
        None,
    )
    .await;
    assert_eq!(title.succeeded, 1);
    let pending: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM metadata_reviews WHERE status = 'pending'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(pending, 1);

    // Elegir exactamente el valor del proveedor sí resuelve, con rastro.
    let provider = edit_action(&[("artist", json!("Provider Artist"))]);
    let provider_preview = run_preview(&pool, &ids(&[1]), &provider).await;
    assert_eq!(provider_preview.eligible, 1);
    let resolved = run_action(
        &pool,
        ids(&[1]),
        provider,
        Some((provider_preview.total, provider_preview.eligible)),
    )
    .await;
    assert_eq!(resolved.succeeded, 1);
    assert_eq!(resolved.failed, 0);

    let resolved_artist: String = sqlx::query_scalar(
        "SELECT a.name FROM track_artists ta JOIN artists a ON a.id = ta.artist_id \
         WHERE ta.track_id = 1 AND COALESCE(ta.role, 'primary') = 'primary'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(resolved_artist, "Provider Artist");
    let (status, resolved_value, resolved_at): (String, Option<String>, Option<String>) =
        sqlx::query_as(
            "SELECT status, resolved_value, resolved_at FROM metadata_reviews WHERE track_id = 1",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(status, "resolved_provider");
    assert_eq!(resolved_value.as_deref(), Some("Provider Artist"));
    assert!(resolved_at.is_some(), "la decisión deja rastro");
    let manual: String = sqlx::query_scalar("SELECT enrichment_status FROM tracks WHERE id = 1")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(manual, "manual");
}

/// Fixture de 501 pistas para cortar en bloques de 500 + 1.
async fn seed_bulk_tracks() -> SqlitePool {
    let pool = fresh_pool().await;
    sqlx::query(
        "WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM seq WHERE n < 501) \
         INSERT INTO tracks (id, title, created_at) \
         SELECT n, 'Bulk ' || n, '2025-12-01T09:00:00Z' FROM seq",
    )
    .execute(&pool)
    .await
    .unwrap();
    pool
}

#[tokio::test]
async fn un_bloque_fallido_se_revierte_entero_y_los_eventos_siguen_agregados() {
    let pool = seed_bulk_tracks().await;
    sqlx::query(
        "CREATE TRIGGER force_edit_block_failure BEFORE UPDATE ON tracks \
         WHEN NEW.id = 250 \
         BEGIN SELECT RAISE(ABORT, 'forced edit block failure'); END",
    )
    .execute(&pool)
    .await
    .unwrap();

    let action = edit_action(&[("title", json!("Bulk Edited"))]);
    let preview = run_preview(&pool, &ids(&(1..=501).collect::<Vec<_>>()), &action).await;
    assert_eq!(preview.total, 501);
    assert_eq!(preview.eligible, 501);

    let progress = Arc::new(Mutex::new(Vec::new()));
    let finished = Arc::new(Mutex::new(Vec::new()));
    let progress_sink = Arc::clone(&progress);
    let finished_sink = Arc::clone(&finished);
    let emitter: LibraryActionCallback<_, _> = LibraryActionCallback(
        move |event: &LibraryActionProgress| {
            progress_sink.lock().unwrap().push(event.clone());
        },
        move |event: &LibraryActionSummary| {
            finished_sink.lock().unwrap().push(event.clone());
        },
    );

    let summary = run_library_action_inner(
        &pool,
        ids(&(1..=501).collect::<Vec<_>>()),
        action,
        Some(preview.total),
        Some(preview.eligible),
        &emitter,
    )
    .await
    .expect("run");

    assert_eq!(summary.total, 501);
    assert_eq!(summary.processed, 501);
    assert_eq!(summary.succeeded, 1, "el segundo bloque sí se ejecuta");
    assert_eq!(summary.failed, 500, "el primer bloque se revierte entero");
    assert_eq!(summary.blocks, 2);
    assert_eq!(summary.blocks_failed, 1);
    assert_eq!(summary.errors.len(), 1);
    assert_eq!(summary.errors[0].tracks, 500);

    let edited: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tracks WHERE title = 'Bulk Edited'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(edited, 1, "solo el bloque que no falló dejó su escritura");
    let manual: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM tracks WHERE enrichment_status = 'manual'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        manual, 1,
        "el bloque revertido tampoco deja el bloqueo manual"
    );
    let edited_id: i64 = sqlx::query_scalar("SELECT id FROM tracks WHERE title = 'Bulk Edited'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(edited_id, 501);

    let progress = progress.lock().unwrap();
    assert_eq!(progress.len(), 2, "un evento agregado por bloque");
    assert_eq!(progress[0].processed, 500);
    assert_eq!(progress[0].failed, 500);
    assert_eq!(progress[1].processed, 501);
    assert_eq!(progress[1].succeeded, 1);
    assert_eq!(progress[0].blocks_total, 2);
    assert_eq!(finished.lock().unwrap().len(), 1);
}
