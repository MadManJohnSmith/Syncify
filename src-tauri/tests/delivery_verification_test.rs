//! D05 (#117): verificación de entrega y fallback de calidad.
//!
//! Cubre los criterios de aceptación del ticket sobre la base real de
//! migraciones y sin red:
//!
//! 1. Un fichero truncado (duración fuera de la tolerancia de ±2 s) no pasa
//!    el gate ni se marca `complete`.
//! 2. Tags o portada inválidos no pasan el gate.
//! 3. La calidad pedida no disponible bajo política estricta
//!    (`allow_fallback=false` o `fallback_action='skip'`) rechaza la entrega;
//!    con fallback permitido `mark_complete` completa y declara la caída.
//! 4. El ledger guarda la calidad FÍSICA (inspección del fichero), no la
//!    anunciada por el proveedor, y atribuye la entrega a la cuenta del
//!    `ProviderDelivery` (`downloads.account_id`).
//! 5. Una decisión `RejectedQuality` de la política compartida no se
//!    promociona a `complete` (defensa en `mark_complete`).
//! 6. SoundCloud 128 está en el piso por proveedor: se acepta, se declara y
//!    nunca se etiqueta lossless.
//! 7. El gate corre ANTES de `mark_complete`: `verify_then_complete` es la
//!    costura que usa `process_download_internal` y el test la ejerce por
//!    comportamiento (#338; antes era una guardia de cadenas sobre el fuente).
//! 8. #338: un FLAC/M4A no vacío que el lector no puede parsear falla cerrado
//!    (lector ausente ≠ lectura fallida) y un rechazo no deja el fichero
//!    promovido sin dueño ni la fila que la propia entrega (Tidal,
//!    `tidal_pipeline` §9) escribió antes del gate.

use std::path::Path;

use syncify_core_domain::quality::{
    classify_audio_tier, is_below_provider_floor, provider_lossy_floor_kbps, AudioTier,
    QualityPolicy,
};
use syncify_tauri_lib::download::progress::DownloadResult;
use syncify_tauri_lib::download::verification::ExpectedDelivery;
use syncify_tauri_lib::services::operation_recovery::{DownloadJournal, DownloadJournalParams};
use syncify_tauri_lib::worker::{CompletionOutcome, DownloadWorker, DownloadWorkerState};
use tempfile::TempDir;

async fn migrated_pool(dir: &TempDir, name: &str) -> sqlx::SqlitePool {
    let db_path = dir.path().join(name);
    syncify_tauri_lib::db::test_migrated_file_pool(&db_path).await
}

/// FLAC sintético completo: STREAMINFO con duración exacta, tags correctos y
/// portada PNG frontal. Es la entrega que pasa el gate entero.
fn write_verified_flac(path: &Path, total_samples: u64) {
    let mut flac_bytes = Vec::new();
    flac_bytes.extend_from_slice(b"fLaC");
    flac_bytes.extend_from_slice(&[0x80, 0x00, 0x00, 0x22]);
    let mut streaminfo = [0u8; 34];
    let block_size = (total_samples.min(65535)) as u16;
    streaminfo[0..2].copy_from_slice(&block_size.to_be_bytes());
    streaminfo[2..4].copy_from_slice(&block_size.to_be_bytes());
    // sample_rate (20 bits) = 44100, channels-1 (3 bits) = 1, bps-1 (5 bits) = 15
    streaminfo[10] = 0x0A;
    streaminfo[11] = 0xC4;
    streaminfo[12] = 0x42;
    streaminfo[13] = 0xF0;
    // total_samples: 36 bits; el nibble bajo del byte 13 ya vale 0.
    streaminfo[14..18]
        .copy_from_slice(&(u32::try_from(total_samples).unwrap_or(u32::MAX)).to_be_bytes());
    flac_bytes.extend_from_slice(&streaminfo);
    flac_bytes.extend_from_slice(&[0xFF, 0xF8, 0x18, 0x00, 0x00, 0x00, 0x00, 0x00]);
    std::fs::write(path, &flac_bytes).unwrap();

    // Se lee el tag del fichero sintético (que trae el STREAMINFO) para que
    // la reescritura de metaflac lo conserve: sin STREAMINFO el inspector no
    // puede leer la duración y el gate pierde su evidencia.
    let mut tag = metaflac::Tag::read_from_path(path).unwrap();
    assert!(
        tag.get_streaminfo().is_some(),
        "el fichero sintético trae STREAMINFO"
    );
    let vc = tag.vorbis_comments_mut();
    vc.set("TITLE", vec!["Verified Track"]);
    vc.set("ARTIST", vec!["Verified Artist"]);
    vc.set("ALBUM", vec!["Verified Album"]);
    vc.set("TRACKNUMBER", vec!["3"]);
    vc.set("DISCNUMBER", vec!["1"]);
    tag.add_picture(
        "image/png",
        metaflac::block::PictureType::CoverFront,
        vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13],
    );
    tag.write_to_path(path).unwrap();
}

/// #627: FLAC sintético con la identidad de release que declara el ítem
/// entregado (título, álbum, pista, disco e ISRC). Sin ffmpeg ni fixtures
/// externos.
fn write_verified_flac_with_identity(
    path: &Path,
    title: &str,
    album: &str,
    track_number: &str,
    disc_number: &str,
    isrc: &str,
) {
    write_verified_flac(path, 200 * 44_100);
    let mut tag = metaflac::Tag::read_from_path(path).unwrap();
    let vc = tag.vorbis_comments_mut();
    vc.set("TITLE", vec![title]);
    vc.set("ARTIST", vec!["Radiohead"]);
    vc.set("ALBUM", vec![album]);
    vc.set("TRACKNUMBER", vec![track_number]);
    vc.set("DISCNUMBER", vec![disc_number]);
    vc.set("ISRC", vec![isrc]);
    tag.write_to_path(path).unwrap();
}

fn expected_delivery(catalog_duration_ms: i64) -> ExpectedDelivery {
    ExpectedDelivery {
        title: "Verified Track".to_string(),
        artist: "Verified Artist".to_string(),
        album: Some("Verified Album".to_string()),
        track_number: Some(3),
        disc_number: Some(1),
        isrc: None,
        catalog_duration_ms: Some(catalog_duration_ms),
    }
}

/// Fila de cola `downloading` con calidad pedida, cuenta resuelta y política
/// de fallback de la seed. Devuelve el queue_id.
async fn seed_downloading_row(
    pool: &sqlx::SqlitePool,
    dir: &TempDir,
    allow_fallback: i64,
    requested_quality: &str,
) -> (i64, i64) {
    sqlx::query("INSERT INTO services (id, name) VALUES (1, 'qobuz') ON CONFLICT(id) DO NOTHING")
        .execute(pool)
        .await
        .unwrap();
    // Dos cuentas reales del servicio: la 9 es la resuelta en la seed y la 7
    // es la que el ProviderDelivery declara como entregadora.
    for (id, email) in [(7, "delivered@example.test"), (9, "resolved@example.test")] {
        sqlx::query("INSERT INTO accounts (id, service_id, display_name, email, is_active) VALUES (?, 1, ?, ?, 1)")
            .bind(id)
            .bind(email)
            .bind(email)
            .execute(pool)
            .await
            .unwrap();
    }
    let track_id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, duration_ms, isrc) VALUES ('Verified Track', ?, 'USAAA2000003') RETURNING id",
    )
    .bind(200_000i64)
    .fetch_one(pool)
    .await
    .unwrap();
    let queue_id: i64 = sqlx::query_scalar(
        "INSERT INTO download_queue (track_id, status, progress_percent, allow_fallback, requested_quality, resolved_account_id) VALUES (?, 'downloading', 90.0, ?, ?, 9) RETURNING id",
    )
    .bind(track_id)
    .bind(allow_fallback)
    .bind(requested_quality)
    .fetch_one(pool)
    .await
    .unwrap();
    let file = dir.path().join("delivered.flac");
    write_verified_flac(&file, 200 * 44_100);
    (queue_id, track_id)
}

async fn queue_status(pool: &sqlx::SqlitePool, queue_id: i64) -> String {
    sqlx::query_scalar("SELECT status FROM download_queue WHERE id = ?")
        .bind(queue_id)
        .fetch_one(pool)
        .await
        .expect("queue row exists")
}

async fn ledger_row(
    pool: &sqlx::SqlitePool,
    track_id: i64,
) -> Option<(String, i32, i32, Option<i64>)> {
    sqlx::query_as(
        "SELECT effective_quality, bit_depth, sample_rate, account_id FROM downloads WHERE track_id = ?",
    )
    .bind(track_id)
    .fetch_optional(pool)
    .await
    .unwrap()
}

/// Fila de `downloads` tal como la escribe `tidal_pipeline` §9: `INSERT ...
/// ON CONFLICT(track_id)`, confirmada antes de que el worker corra el gate.
async fn seed_pipeline_ledger_row(pool: &sqlx::SqlitePool, track_id: i64, path: &Path) {
    sqlx::query(
        "INSERT INTO downloads (track_id, source_service_id, file_path, file_format, \
         bit_depth, sample_rate, file_size_bytes, metadata_completeness, requested_quality, \
         effective_quality, requested_format, effective_format, quality_decision, \
         provider_fallback_used, quality_fallback_used) \
         VALUES (?, 1, ?, 'FLAC', 24, 96000, 4096, 100, 'hires', \
         'FLAC 24-bit / 96.0kHz', 'FLAC', 'FLAC', 'CompletedExactQuality', 0, 0)",
    )
    .bind(track_id)
    .bind(path.to_string_lossy().to_string())
    .execute(pool)
    .await
    .unwrap();
}

/// Prueba de propiedad que la producción fija antes del gate: el journal de la
/// descarga (`DownloadJournal::start` + `checkpoint_promoted`, worker.rs) deja
/// `entity_id = queue_id` y `expected_output_path` con la ruta promovida.
async fn seed_delivery_journal(
    pool: &sqlx::SqlitePool,
    queue_id: i64,
    track_id: i64,
    dir: &TempDir,
    path: &Path,
) {
    let journal = DownloadJournal::start(
        pool,
        &DownloadJournalParams {
            operation_id: format!("op-gate-{queue_id}"),
            queue_id,
            track_id,
            provider: Some("tidal".to_string()),
            input_identity: None,
            output_dir: dir.path().to_string_lossy().to_string(),
            allow_fallback: false,
        },
    )
    .await
    .expect("el journal de la entrega abre");
    journal
        .checkpoint_promoted(&path.to_string_lossy(), None)
        .await;
}

/// Nombres de los ficheros que la limpieza de un rechazo conserva en la
/// cuarentena hermana del directorio de la entrega.
fn quarantined_files(parent: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(parent.join(".syncify-quarantine")) else {
        return Vec::new();
    };
    entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .collect()
}

fn delivered_result(file: &Path) -> DownloadResult {
    DownloadResult {
        file_path: file.to_string_lossy().to_string(),
        bit_depth: 24,
        sample_rate: 96_000,
        title: "Verified Track".to_string(),
        artist: "Verified Artist".to_string(),
        album: "Verified Album".to_string(),
        service: "qobuz".to_string(),
        effective_service: Some("qobuz".to_string()),
        account_id: Some(7),
        ..Default::default()
    }
}

/// AC «Un fichero truncado (duración fuera de tolerancia) no se marca
/// `complete`»: el gate rechaza y la fila no se promociona.
#[tokio::test]
async fn truncated_duration_fails_the_gate_and_never_completes() {
    let dir = TempDir::new().unwrap();
    let pool = migrated_pool(&dir, "truncated.db").await;
    let (queue_id, track_id) = seed_downloading_row(&pool, &dir, 1, "hires").await;
    let worker = DownloadWorker::new(pool.clone(), DownloadWorkerState::new(1));

    // Físico 197 s frente a catálogo 200 s: fuera de la tolerancia ±2 s.
    let truncated = dir.path().join("truncated.flac");
    write_verified_flac(&truncated, 197 * 44_100);
    let res = delivered_result(&truncated);

    let verdict = worker
        .verify_delivery_before_complete(
            queue_id,
            &res,
            expected_delivery(200_000),
            true,
            false,
            0.0,
        )
        .await;
    let reason = verdict.expect_err("el truncado debe fallar el gate");
    assert!(
        reason.contains("duration out of tolerance"),
        "motivo: {reason}"
    );

    // La fila sigue `downloading` y el ledger no se ha escrito: el worker no
    // marca `complete` tras un gate en fallo.
    assert_eq!(queue_status(&pool, queue_id).await, "downloading");
    assert!(ledger_row(&pool, track_id).await.is_none(), "sin ledger");
}

/// AC «Tags o portada inválidos no se marcan `complete`».
#[tokio::test]
async fn invalid_tags_or_cover_fail_the_gate() {
    let dir = TempDir::new().unwrap();
    let pool = migrated_pool(&dir, "tags.db").await;
    let (queue_id, _track_id) = seed_downloading_row(&pool, &dir, 1, "hires").await;
    let worker = DownloadWorker::new(pool.clone(), DownloadWorkerState::new(1));

    // Fichero sin tags: título, artista y álbum faltan; portada sin pedir.
    let bare = dir.path().join("bare.flac");
    write_verified_flac(&bare, 200 * 44_100);
    let mut tag = metaflac::Tag::read_from_path(&bare).unwrap();
    for key in ["TITLE", "ARTIST", "ALBUM", "TRACKNUMBER", "DISCNUMBER"] {
        tag.vorbis_comments_mut().remove(key);
    }
    tag.remove_picture_type(metaflac::block::PictureType::CoverFront);
    tag.write_to_path(&bare).unwrap();
    let res = delivered_result(&bare);

    let reason = worker
        .verify_delivery_before_complete(
            queue_id,
            &res,
            expected_delivery(200_000),
            false,
            false,
            0.0,
        )
        .await
        .expect_err("sin tags el gate debe fallar");
    assert!(reason.contains("tag 'title' missing"), "motivo: {reason}");
    assert!(reason.contains("tag 'artist' missing"), "motivo: {reason}");

    // Portada corrupta (sin magia de imagen) con incrustación pedida: fallo.
    let bad_cover = dir.path().join("bad_cover.flac");
    std::fs::copy(&bare, &bad_cover).unwrap();
    let mut tag = metaflac::Tag::read_from_path(&bad_cover).unwrap();
    let vc = tag.vorbis_comments_mut();
    vc.set("TITLE", vec!["Verified Track"]);
    vc.set("ARTIST", vec!["Verified Artist"]);
    vc.set("ALBUM", vec!["Verified Album"]);
    vc.set("TRACKNUMBER", vec!["3"]);
    vc.set("DISCNUMBER", vec!["1"]);
    tag.remove_picture_type(metaflac::block::PictureType::CoverFront);
    tag.add_picture(
        "image/jpeg",
        metaflac::block::PictureType::CoverFront,
        b"GIF89a-not-an-image".to_vec(),
    );
    tag.write_to_path(&bad_cover).unwrap();

    let reason = worker
        .verify_delivery_before_complete(
            queue_id,
            &delivered_result(&bad_cover),
            expected_delivery(200_000),
            true,
            false,
            0.0,
        )
        .await
        .expect_err("portada inválida con embed_artwork debe fallar");
    assert!(reason.contains("cover art missing"), "motivo: {reason}");

    // La misma portada inválida sin pedir incrustación no falla por portada.
    let verdict = worker
        .verify_delivery_before_complete(
            queue_id,
            &delivered_result(&bad_cover),
            expected_delivery(200_000),
            false,
            false,
            0.0,
        )
        .await;
    assert!(
        verdict.is_ok(),
        "sin embed_artwork la portada no se exige: {:?}",
        verdict.err()
    );
}

/// AC «Calidad pedida no disponible con `allow_fallback=false` falla»: el
/// gate rechaza la entrega física por debajo de lo pedido bajo política
/// estricta. El ajuste `fallback_action='skip'` alimenta el mismo flag.
#[tokio::test]
async fn strict_policy_rejects_shortfall_before_complete() {
    let dir = TempDir::new().unwrap();
    let pool = migrated_pool(&dir, "strict.db").await;
    // allow_fallback=0: la fila bloqueada es política estricta por sí misma.
    let (queue_id, track_id) = seed_downloading_row(&pool, &dir, 0, "hires").await;
    let worker = DownloadWorker::new(pool.clone(), DownloadWorkerState::new(1));

    let file = dir.path().join("delivered.flac");
    let res = delivered_result(&file);
    // El fichero entregado es FLAC CD (16/44.1) y se pidió hires.
    let reason = worker
        .verify_delivery_before_complete(
            queue_id,
            &res,
            expected_delivery(200_000),
            true,
            true, // política estricta: fallback_action='skip' o job sin fallback
            0.0,
        )
        .await
        .expect_err("shortfall bajo política estricta debe rechazar");
    assert!(
        reason.contains("RejectedQuality"),
        "el rechazo es de calidad: {reason}"
    );
    assert!(reason.contains("hires"), "declara lo pedido: {reason}");
    assert!(queue_status(&pool, queue_id).await == "downloading");
    assert!(ledger_row(&pool, track_id).await.is_none(), "sin ledger");

    // El mismo gate sin política estricta deja pasar la entrega: mark_complete
    // completará y declarará la caída (ver test siguiente).
    let verdict = worker
        .verify_delivery_before_complete(
            queue_id,
            &res,
            expected_delivery(200_000),
            true,
            false,
            0.0,
        )
        .await;
    assert!(verdict.is_ok(), "{:?}", verdict.err());
}

/// #657: con un techo por debajo de Hi-Res la fila conserva
/// `requested_quality = HI_RES_LOSSLESS` (procedencia y shortfall de
/// `mark_complete`) pero despacha la etiqueta recortada (`effective_quality`).
/// El gate estricto debe exigir esa etiqueta; comparar con la petición original
/// rechazaría la entrega que el propio techo pidió.
#[tokio::test]
async fn strict_gate_uses_the_ceiling_clamped_quality() {
    let dir = TempDir::new().unwrap();
    let pool = migrated_pool(&dir, "ceiling-clamped.db").await;
    let (queue_id, _track_id) = seed_downloading_row(&pool, &dir, 0, "HI_RES_LOSSLESS").await;
    let worker = DownloadWorker::new(pool.clone(), DownloadWorkerState::new(1));

    // Lo que persiste `resolve_effective_download_quality` con techo lossless.
    sqlx::query("UPDATE download_queue SET effective_quality = 'LOSSLESS' WHERE id = ?")
        .bind(queue_id)
        .execute(&pool)
        .await
        .unwrap();

    let file = dir.path().join("delivered.flac");
    let res = delivered_result(&file); // el físico es FLAC 16/44.1
    let verdict = worker
        .verify_delivery_before_complete(
            queue_id,
            &res,
            expected_delivery(200_000),
            true,
            true,
            0.0,
        )
        .await;
    assert!(
        verdict.is_ok(),
        "bajo techo lossless el FLAC 16-bit es lo despachado: {:?}",
        verdict.err()
    );

    // Sin techo (sin etiqueta despachada) la petición Hi-Res sigue siendo
    // estricta: el mismo fichero 16-bit se rechaza.
    sqlx::query("UPDATE download_queue SET effective_quality = NULL WHERE id = ?")
        .bind(queue_id)
        .execute(&pool)
        .await
        .unwrap();
    let reason = worker
        .verify_delivery_before_complete(
            queue_id,
            &res,
            expected_delivery(200_000),
            true,
            true,
            0.0,
        )
        .await
        .expect_err("sin techo, Hi-Res exige Hi-Res");
    assert!(
        reason.contains("RejectedQuality"),
        "el rechazo es de calidad: {reason}"
    );
}

/// #657: el intento actual manda sobre la etiqueta guardada en la fila. Tras un
/// intento legacy fallido bajo techo lossless la fila conserva
/// `effective_quality = LOSSLESS`; si el retry, ya con el techo subido, despacha
/// Hi-Res por plan, el gate debe juzgar con la decisión de este intento y no con
/// la etiqueta vieja (que aceptaría el FLAC CD que la petición actual rechaza).
#[tokio::test]
async fn strict_gate_uses_the_current_attempt_quality_over_stale_storage() {
    let dir = TempDir::new().unwrap();
    let pool = migrated_pool(&dir, "stale-dispatched.db").await;
    let (queue_id, _track_id) = seed_downloading_row(&pool, &dir, 0, "HI_RES_LOSSLESS").await;
    let worker = DownloadWorker::new(pool.clone(), DownloadWorkerState::new(1));

    // Etiqueta de un intento anterior que el retry no borró.
    sqlx::query("UPDATE download_queue SET effective_quality = 'LOSSLESS' WHERE id = ?")
        .bind(queue_id)
        .execute(&pool)
        .await
        .unwrap();

    // El fichero es FLAC 16/44.1; la decisión de este intento se evaluó con
    // la etiqueta despachada Hi-Res.
    let file = dir.path().join("delivered.flac");
    let mut res = delivered_result(&file);
    res.quality_decision = Some(QualityPolicy::evaluate_stream_resolution(
        "HI_RES_LOSSLESS",
        "lossless",
        "FLAC",
        16,
        44100.0,
        "qobuz",
        "qobuz",
        true,
        false,
        320,
    ));
    let reason = worker
        .verify_delivery_before_complete(
            queue_id,
            &res,
            expected_delivery(200_000),
            true,
            true,
            0.0,
        )
        .await
        .expect_err("el intento actual pidió Hi-Res: el FLAC CD no vale");
    assert!(
        reason.contains("RejectedQuality"),
        "el rechazo es de calidad: {reason}"
    );

    // Y al revés: una etiqueta vieja Hi-Res no puede rechazar un intento actual
    // despachado como lossless.
    sqlx::query("UPDATE download_queue SET effective_quality = 'HI_RES_LOSSLESS' WHERE id = ?")
        .bind(queue_id)
        .execute(&pool)
        .await
        .unwrap();
    let mut res = delivered_result(&file);
    res.quality_decision = Some(QualityPolicy::evaluate_stream_resolution(
        "LOSSLESS", "lossless", "FLAC", 16, 44100.0, "qobuz", "qobuz", true, false, 320,
    ));
    let verdict = worker
        .verify_delivery_before_complete(
            queue_id,
            &res,
            expected_delivery(200_000),
            true,
            true,
            0.0,
        )
        .await;
    assert!(
        verdict.is_ok(),
        "el intento actual despachó lossless: {:?}",
        verdict.err()
    );
}

/// #698: una fila creada por un plan resuelto puede tener
/// `requested_quality = NULL`. Antes el gate estricto tomaba entonces
/// «lossless» como referencia aunque el intento despachara Hi-Res, y un FLAC
/// 16-bit pasaba. Sin petición guardada manda la calidad del intento actual.
#[tokio::test]
async fn strict_gate_without_stored_request_uses_the_current_attempt_quality() {
    let dir = TempDir::new().unwrap();
    let pool = migrated_pool(&dir, "null-requested.db").await;
    let (queue_id, _track_id) = seed_downloading_row(&pool, &dir, 0, "HI_RES_LOSSLESS").await;
    let worker = DownloadWorker::new(pool.clone(), DownloadWorkerState::new(1));
    sqlx::query(
        "UPDATE download_queue SET requested_quality = NULL, effective_quality = NULL WHERE id = ?",
    )
    .bind(queue_id)
    .execute(&pool)
    .await
    .unwrap();

    let file = dir.path().join("delivered.flac");
    let mut res = delivered_result(&file); // el físico es FLAC 16/44.1
    res.quality_decision = Some(QualityPolicy::evaluate_stream_resolution(
        "HI_RES_LOSSLESS",
        "lossless",
        "FLAC",
        16,
        44100.0,
        "qobuz",
        "qobuz",
        true,
        false,
        320,
    ));
    let reason = worker
        .verify_delivery_before_complete(
            queue_id,
            &res,
            expected_delivery(200_000),
            true,
            true,
            0.0,
        )
        .await
        .expect_err("el intento despachó Hi-Res: el FLAC 16-bit no vale");
    assert!(
        reason.contains("RejectedQuality") && reason.contains("HI_RES_LOSSLESS"),
        "el rechazo es de calidad contra lo despachado: {reason}"
    );

    // Sin petición guardada ni decisión del intento, la etiqueta despachada de
    // la fila es la referencia.
    sqlx::query("UPDATE download_queue SET effective_quality = 'HI_RES_LOSSLESS' WHERE id = ?")
        .bind(queue_id)
        .execute(&pool)
        .await
        .unwrap();
    let res = delivered_result(&file);
    let reason = worker
        .verify_delivery_before_complete(
            queue_id,
            &res,
            expected_delivery(200_000),
            true,
            true,
            0.0,
        )
        .await
        .expect_err("la fila despachó Hi-Res: el FLAC 16-bit no vale");
    assert!(reason.contains("RejectedQuality"), "{reason}");
}

/// AC «con `true` completa y declara la caída» y «El ledger guarda la calidad
/// física, no la anunciada»: shortfall declarado con `quality_fallback_used`
/// y métricas del fichero, no del proveedor.
#[tokio::test]
async fn shortfall_completes_declared_with_physical_quality_in_ledger() {
    let dir = TempDir::new().unwrap();
    let pool = migrated_pool(&dir, "shortfall.db").await;
    let (queue_id, track_id) = seed_downloading_row(&pool, &dir, 1, "hires").await;
    let worker = DownloadWorker::new(pool.clone(), DownloadWorkerState::new(1));

    let file = dir.path().join("delivered.flac");
    // El proveedor ANUNCIA 24/96 pero el fichero es FLAC CD 16/44.1.
    let res = delivered_result(&file);
    worker.mark_complete(queue_id, &res).await;

    assert_eq!(queue_status(&pool, queue_id).await, "complete");
    let decision: (String, Option<i64>, Option<String>) = sqlx::query_as(
        "SELECT quality_decision, quality_fallback_used, decision_reason FROM download_queue WHERE id = ?",
    )
    .bind(queue_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        decision.0, "CompletedWithQualityShortfall",
        "la caída hires→CD se declara"
    );
    assert_eq!(decision.1, Some(1), "quality_fallback_used = 1");
    let reason = decision.2.expect("el shortfall declara el motivo");
    assert!(reason.contains("Quality shortfall"), "motivo: {reason}");

    // El ledger guarda la calidad FÍSICA (16-bit/44.1kHz), no la anunciada.
    let ledger = ledger_row(&pool, track_id).await.expect("ledger escrito");
    assert!(
        ledger.0.contains("16-bit"),
        "calidad física, no anunciada: {}",
        ledger.0
    );
    assert_eq!(ledger.1, 16, "bit_depth físico");
    assert_eq!(ledger.2, 44_100, "sample_rate físico");
}

/// AC «`downloads.account_id` coincide con la cuenta del `ProviderDelivery`».
#[tokio::test]
async fn ledger_accounts_the_delivering_account() {
    let dir = TempDir::new().unwrap();
    let pool = migrated_pool(&dir, "account.db").await;
    let (queue_id, track_id) = seed_downloading_row(&pool, &dir, 1, "lossless").await;
    let worker = DownloadWorker::new(pool.clone(), DownloadWorkerState::new(1));

    // La entrega declara la cuenta 7 (la cuenta que SIRVIÓ, puede diferir de la
    // resuelta 9 de la seed).
    let file = dir.path().join("delivered.flac");
    let res = delivered_result(&file);
    assert_eq!(res.account_id, Some(7));
    worker.mark_complete(queue_id, &res).await;

    let ledger = ledger_row(&pool, track_id).await.expect("ledger escrito");
    assert_eq!(ledger.3, Some(7), "la cuenta de la entrega manda");

    // Sin cuenta en la entrega, el `resolved_account_id` de la fila es el
    // fallback (rutas que no pasan por el gateway). La fila vuelve a
    // `downloading` porque `mark_complete` solo promociona filas que posee.
    sqlx::query("DELETE FROM downloads WHERE track_id = ?")
        .bind(track_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE download_queue SET status = 'downloading' WHERE id = ?")
        .bind(queue_id)
        .execute(&pool)
        .await
        .unwrap();
    let mut res_without_account = delivered_result(&file);
    res_without_account.account_id = None;
    worker.mark_complete(queue_id, &res_without_account).await;
    let ledger = ledger_row(&pool, track_id).await.expect("ledger escrito");
    assert_eq!(ledger.3, Some(9), "fallback al resolved_account_id");
}

/// Una decisión `RejectedQuality` de la política compartida no se promociona
/// a `complete` ni escribe el ledger (defensa en `mark_complete`).
#[tokio::test]
async fn rejected_quality_decision_never_completes() {
    let dir = TempDir::new().unwrap();
    let pool = migrated_pool(&dir, "rejected.db").await;
    let (queue_id, track_id) = seed_downloading_row(&pool, &dir, 1, "lossless").await;
    let worker = DownloadWorker::new(pool.clone(), DownloadWorkerState::new(1));

    let file = dir.path().join("delivered.flac");
    let mut res = delivered_result(&file);
    res.quality_decision = Some(
        syncify_core_domain::quality::QualityPolicy::evaluate_stream_resolution(
            "lossless",
            "MP3 128kbps",
            "MP3",
            16,
            44_100.0,
            "qobuz",
            "qobuz",
            true,
            false,
            320,
        ),
    );
    assert!(res.quality_decision.as_ref().unwrap().reason.is_some());
    worker.mark_complete(queue_id, &res).await;

    assert_eq!(queue_status(&pool, queue_id).await, "failed");
    let error: String = sqlx::query_scalar("SELECT error_message FROM download_queue WHERE id = ?")
        .bind(queue_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(
        error.contains("RejectedQuality"),
        "el fallo declara el rechazo de calidad: {error}"
    );
    assert!(ledger_row(&pool, track_id).await.is_none(), "sin ledger");
}

/// Un AAC por debajo del piso de Tidal no pasa el gate aunque los tags y la
/// duración cuadren.
#[tokio::test]
async fn an_aac_below_the_provider_floor_is_rejected_by_the_gate() {
    let dir = TempDir::new().unwrap();
    let pool = migrated_pool(&dir, "aac-floor.db").await;
    let (queue_id, _) = seed_downloading_row(&pool, &dir, 1, "lossless").await;
    let worker = DownloadWorker::new(pool, DownloadWorkerState::new(1));
    let file = dir.path().join("delivered.flac");
    write_verified_flac(&file, 200 * 44_100);
    let gate = |bitrate: &'static str| {
        let mut res = delivered_result(&file);
        res.quality_decision = Some(
            syncify_core_domain::quality::QualityPolicy::evaluate_stream_resolution(
                "lossless",
                bitrate,
                "AAC",
                16,
                44_100.0,
                "tidal",
                "tidal",
                false,
                true,
                provider_lossy_floor_kbps("tidal", false),
            ),
        );
        let worker = &worker;
        async move {
            worker
                .verify_delivery_before_complete(
                    queue_id,
                    &res,
                    expected_delivery(200_000),
                    true,
                    false,
                    0.0,
                )
                .await
        }
    };

    let reason = gate("AAC 112kbps")
        .await
        .expect_err("112 kbps no llega al piso");
    assert!(
        reason.contains("below the minimum allowed floor of 320 kbps"),
        "{reason}"
    );
    gate("AAC 320kbps").await.expect("el piso justo sí pasa");
}

/// AC «SoundCloud 128 se acepta y se declara; nunca se etiqueta lossless»:
/// el piso por proveedor consume la matriz, y un MP3 128 es lossy.
#[tokio::test]
async fn soundcloud_128_is_accepted_and_never_lossless() {
    // La matriz del piso por proveedor.
    assert_eq!(provider_lossy_floor_kbps("soundcloud", false), 128);
    // 128 kbps está EN el piso de SoundCloud, no por debajo.
    assert!(!is_below_provider_floor(
        "soundcloud",
        false,
        Some(128),
        None
    ));
    assert!(is_below_provider_floor("soundcloud", false, Some(96), None));
    // Un MP3 128 jamás se etiqueta lossless, ni en la clasificación física
    // ni en el tier canónico.
    assert_eq!(
        syncify_tauri_lib::download::audio_inspector::classify_physical_audio_quality(
            16, 44_100, "MP3"
        ),
        "lossy"
    );
    assert_eq!(
        classify_audio_tier(None, None, Some(128), Some("MP3")),
        AudioTier::Lossy
    );

    // La política compartida acepta el MP3 128 de SoundCloud como fallback
    // declarado cuando el piso del proveedor manda (el test de dominio cubre
    // el rechazo con el piso 320 legacy).
    let decision = syncify_core_domain::quality::QualityPolicy::evaluate_stream_resolution(
        "lossless",
        "MP3 128kbps",
        "MP3",
        16,
        44_100.0,
        "soundcloud",
        "soundcloud",
        false,
        true,
        provider_lossy_floor_kbps("soundcloud", false),
    );
    assert_eq!(
        decision.decision,
        syncify_core_domain::quality::QualityDecisionKind::CompletedWithQualityFallback
    );
    assert!(decision.quality_fallback_used);
}

/// #338: el orden gate → `mark_complete` se verifica por comportamiento, no
/// buscando cadenas en el fuente. `verify_then_complete` es la misma costura
/// que usa `process_download_internal`: un rechazo del gate deja la fila en
/// `downloading`, sin ledger, y borra el fichero promovido sin dueño; una
/// entrega válida sí promociona.
#[tokio::test]
async fn gate_runs_before_mark_complete_and_cleans_rejected_promotion() {
    let dir = TempDir::new().unwrap();
    let pool = migrated_pool(&dir, "order.db").await;
    let (queue_id, track_id) = seed_downloading_row(&pool, &dir, 1, "hires").await;
    let worker = DownloadWorker::new(pool.clone(), DownloadWorkerState::new(1));

    // Físico 197 s frente a catálogo 200 s: el gate rechaza.
    let rejected = dir.path().join("rejected.flac");
    write_verified_flac(&rejected, 197 * 44_100);
    let reason = worker
        .verify_then_complete(
            queue_id,
            &delivered_result(&rejected),
            expected_delivery(200_000),
            true,
            false,
            0.0,
        )
        .await
        .expect_err("el gate debe rechazar antes de mark_complete");
    assert!(
        reason.contains("duration out of tolerance"),
        "motivo: {reason}"
    );
    assert_eq!(
        queue_status(&pool, queue_id).await,
        "downloading",
        "un rechazo no promociona la fila"
    );
    assert!(ledger_row(&pool, track_id).await.is_none(), "sin ledger");
    assert!(
        !rejected.exists(),
        "el fichero promovido rechazado no puede quedar sin dueño"
    );

    // La misma costura con una entrega válida promociona y escribe el ledger.
    let accepted = dir.path().join("accepted.flac");
    write_verified_flac(&accepted, 200 * 44_100);
    worker
        .verify_then_complete(
            queue_id,
            &delivered_result(&accepted),
            expected_delivery(200_000),
            true,
            false,
            0.0,
        )
        .await
        .expect("una entrega verificada completa");
    assert_eq!(queue_status(&pool, queue_id).await, "complete");
    assert!(
        ledger_row(&pool, track_id).await.is_some(),
        "ledger escrito"
    );
}

/// #609: si el UPDATE de completado falla por bloqueo de SQLite, la fila vuelve
/// a la cola y `verify_then_complete` no puede devolver el camino de éxito: el
/// llamador confirmaría el journal como «download complete» y correría la
/// continuación de éxito sobre una entrega que no se registró.
#[tokio::test]
async fn db_lock_on_completion_requeues_and_reports_it() {
    let dir = TempDir::new().unwrap();
    let pool = migrated_pool(&dir, "completion-lock.db").await;
    let (queue_id, track_id) = seed_downloading_row(&pool, &dir, 1, "lossless").await;
    let worker = DownloadWorker::new(pool.clone(), DownloadWorkerState::new(1));
    let file = dir.path().join("locked-completion.flac");
    write_verified_flac(&file, 200 * 44_100);

    // Bloqueo determinista sin permisos de fichero (el CI corre como root): el
    // UPDATE a `complete` falla como SQLite bloqueada y el reencolado a
    // `queued` no dispara el trigger.
    sqlx::query(
        "CREATE TRIGGER fail_complete_on_db_lock BEFORE UPDATE ON download_queue \
         WHEN NEW.status = 'complete' \
         BEGIN SELECT RAISE(ABORT, 'database is locked'); END",
    )
    .execute(&pool)
    .await
    .expect("trigger de bloqueo");

    let (_, outcome) = worker
        .verify_then_complete(
            queue_id,
            &delivered_result(&file),
            expected_delivery(200_000),
            true,
            false,
            0.0,
        )
        .await
        .expect("un bloqueo al completar no es un rechazo de la entrega");

    let CompletionOutcome::Requeued(message) = outcome else {
        panic!("el bloqueo debe reencolar y propagarse, obtuve {outcome:?}");
    };
    assert!(!message.is_empty(), "el mensaje de usuario se propaga");
    assert_eq!(queue_status(&pool, queue_id).await, "queued");
    let (stored_message, next_attempt): (Option<String>, Option<String>) =
        sqlx::query_as("SELECT error_message, next_attempt_at FROM download_queue WHERE id = ?")
            .bind(queue_id)
            .fetch_one(&pool)
            .await
            .expect("leer la fila reencolada");
    assert_eq!(stored_message.as_deref(), Some(message));
    assert!(next_attempt.is_some(), "el claim la retoma más tarde");
    assert!(
        ledger_row(&pool, track_id).await.is_none(),
        "sin ledger: la entrega no se registró"
    );
}

/// DLX-03: el gate devuelve la instantánea física y worker la reutiliza para
/// calidad estricta y ledger. El resultado anunciado es 24/96, pero el fichero
/// real es 16/44.1 y debe mandar en la persistencia.
#[tokio::test]
async fn verified_snapshot_is_reused_for_strict_quality_and_ledger() {
    let dir = TempDir::new().unwrap();
    let pool = migrated_pool(&dir, "snapshot-reuse.db").await;
    let (queue_id, track_id) = seed_downloading_row(&pool, &dir, 1, "lossless").await;
    let worker = DownloadWorker::new(pool.clone(), DownloadWorkerState::new(1));
    let file = dir.path().join("snapshot.flac");
    write_verified_flac(&file, 200 * 44_100);
    let mut result = delivered_result(&file);
    result.physical_audio = Some(
        syncify_tauri_lib::download::audio_inspector::inspect_physical_audio_file(&file)
            .expect("instantánea física previa"),
    );

    let verified = worker
        .verify_then_complete(
            queue_id,
            &result,
            expected_delivery(200_000),
            true,
            true,
            0.0,
        )
        .await
        .expect("entrega válida bajo política lossless");
    assert_eq!(verified.0.parser_reads, 1, "solo se releen los tags");
    assert_eq!(queue_status(&pool, queue_id).await, "complete");
    let ledger = ledger_row(&pool, track_id).await.expect("ledger escrito");
    assert_eq!(ledger.1, 16, "bit depth físico");
    assert_eq!(ledger.2, 44_100, "sample rate físico");
}

/// #338 AC: un FLAC o M4A no vacío que el lector no puede parsear no se marca
/// `complete` (antes el gate lo trataba como «formato sin lector»).
#[tokio::test]
async fn unreadable_flac_and_m4a_never_complete() {
    let dir = TempDir::new().unwrap();

    for (name, bytes) in [
        ("corrupt.flac", b"fLaC-not-a-parseable-tag-chain".as_slice()),
        ("corrupt.m4a", b"not-an-mp4-container".as_slice()),
    ] {
        let pool = migrated_pool(&dir, &format!("unreadable-{name}.db")).await;
        let worker = DownloadWorker::new(pool.clone(), DownloadWorkerState::new(1));
        let (queue_id, track_id) = seed_downloading_row(&pool, &dir, 1, "lossless").await;
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();

        let reason = worker
            .verify_then_complete(
                queue_id,
                &delivered_result(&path),
                expected_delivery(200_000),
                false,
                false,
                0.0,
            )
            .await
            .expect_err("un fichero ilegible con lector debe fallar cerrado");
        assert!(
            reason.contains("tags unreadable in a format that declares a reader"),
            "{name}: motivo: {reason}"
        );
        assert_eq!(queue_status(&pool, queue_id).await, "downloading");
        assert!(
            ledger_row(&pool, track_id).await.is_none(),
            "{name}: sin ledger"
        );
        assert!(!path.exists(), "{name}: sin fichero huérfano");
    }
}

/// FLAC con bloque de tags correcto pero sin STREAMINFO: los tags se dejan
/// leer, la cabecera de audio no. `inspect_physical_audio_file` no puede dar
/// métricas de este fichero.
fn write_tagged_flac_without_streaminfo(path: &Path) {
    let mut tag = metaflac::Tag::new();
    let vc = tag.vorbis_comments_mut();
    vc.set("TITLE", vec!["Verified Track"]);
    vc.set("ARTIST", vec!["Verified Artist"]);
    vc.set("ALBUM", vec!["Verified Album"]);
    vc.set("TRACKNUMBER", vec!["3"]);
    vc.set("DISCNUMBER", vec!["1"]);
    tag.write_to_path(path).unwrap();
    assert!(
        metaflac::Tag::read_from_path(path)
            .unwrap()
            .get_streaminfo()
            .is_none(),
        "el fixture no debe traer STREAMINFO"
    );
}

/// #338 AC: bajo política estricta, una reinspección física fallida NO se
/// sustituye por la calidad anunciada por el proveedor. Antes del cierre, el
/// gate caía a `bit_depth`/`sample_rate` declarados (24-bit/96 kHz → hires) y
/// un fichero sin métricas físicas se promocionaba como pérdida.
#[tokio::test]
async fn strict_policy_never_trusts_declared_values_when_inspection_fails() {
    let dir = TempDir::new().unwrap();
    let pool = migrated_pool(&dir, "strict-inspection.db").await;
    let (queue_id, track_id) = seed_downloading_row(&pool, &dir, 0, "lossless").await;
    let worker = DownloadWorker::new(pool.clone(), DownloadWorkerState::new(1));

    let path = dir.path().join("no-streaminfo.flac");
    write_tagged_flac_without_streaminfo(&path);
    let res = delivered_result(&path);

    // Sin política estricta, la falta de métricas físicas sigue siendo falta
    // de evidencia: el gate físico no inventa un fallo.
    worker
        .verify_delivery_before_complete(
            queue_id,
            &res,
            expected_delivery(200_000),
            false,
            false,
            0.0,
        )
        .await
        .expect("sin strict, la falta de métricas no es un fallo");

    let reason = worker
        .verify_delivery_before_complete(
            queue_id,
            &res,
            expected_delivery(200_000),
            false,
            true,
            0.0,
        )
        .await
        .expect_err("la política estricta no puede confiar en lo anunciado");
    assert!(
        reason.contains("strict quality policy does not trust declared values"),
        "motivo: {reason}"
    );
    assert_eq!(queue_status(&pool, queue_id).await, "downloading");
    assert!(ledger_row(&pool, track_id).await.is_none(), "sin ledger");
}

/// #338: sin prueba de propiedad, la limpieza no destruye una entrega ajena.
/// El journal de esta descarga no declara el path (no hay entrega registrada
/// que lo escribiera), así que una fila de otra pista conserva fila y fichero.
#[tokio::test]
async fn rejected_delivery_keeps_a_path_the_ledger_already_owns() {
    let dir = TempDir::new().unwrap();
    let pool = migrated_pool(&dir, "owned-path.db").await;
    let (queue_id, _queue_track) = seed_downloading_row(&pool, &dir, 1, "hires").await;
    let worker = DownloadWorker::new(pool.clone(), DownloadWorkerState::new(1));

    let path = dir.path().join("owned.flac");
    write_verified_flac(&path, 197 * 44_100);
    let other_track: i64 =
        sqlx::query_scalar("INSERT INTO tracks (title) VALUES ('Other Track') RETURNING id")
            .fetch_one(&pool)
            .await
            .unwrap();
    seed_pipeline_ledger_row(&pool, other_track, &path).await;

    let reason = worker
        .verify_then_complete(
            queue_id,
            &delivered_result(&path),
            expected_delivery(200_000),
            true,
            false,
            0.0,
        )
        .await
        .expect_err("el gate rechaza la duración fuera de tolerancia");
    assert!(
        reason.contains("duration out of tolerance"),
        "motivo: {reason}"
    );
    assert!(
        path.exists(),
        "sin prueba de que la entrega escribió el path, la limpieza no lo toca"
    );
    assert!(
        ledger_row(&pool, other_track).await.is_some(),
        "la fila de la otra pista sigue siendo suya"
    );
    assert!(
        quarantined_files(dir.path()).is_empty(),
        "no se aparta un fichero que no consta como entrega de esta cola"
    );
}

/// #338 (revisión de #356): la ruta real de Tidal escribe la fila del ledger
/// en `tidal_pipeline` §9 y hace commit ANTES de que el worker ejecute el
/// gate. El journal de la descarga (`entity_id = queue_id`) ya declara el path
/// promovido, así que la fila es de la propia entrega: si el gate la rechaza,
/// la fila y el fichero no pueden quedar en la biblioteca mientras la cola se
/// marca `failed`.
#[tokio::test]
async fn rejected_delivery_removes_the_pipeline_row_of_the_same_delivery() {
    let dir = TempDir::new().unwrap();
    let pool = migrated_pool(&dir, "pipeline-row.db").await;
    let (queue_id, track_id) = seed_downloading_row(&pool, &dir, 1, "hires").await;
    let worker = DownloadWorker::new(pool.clone(), DownloadWorkerState::new(1));

    let path = dir.path().join("pipeline-owned.flac");
    write_verified_flac(&path, 197 * 44_100);

    seed_pipeline_ledger_row(&pool, track_id, &path).await;
    seed_delivery_journal(&pool, queue_id, track_id, &dir, &path).await;
    assert!(
        ledger_row(&pool, track_id).await.is_some(),
        "fixture: la fila de la propia entrega ya existe cuando corre el gate"
    );

    let reason = worker
        .verify_then_complete(
            queue_id,
            &delivered_result(&path),
            expected_delivery(200_000),
            true,
            false,
            0.0,
        )
        .await
        .expect_err("el gate rechaza la duración fuera de tolerancia");
    assert!(
        reason.contains("duration out of tolerance"),
        "motivo: {reason}"
    );

    assert!(
        ledger_row(&pool, track_id).await.is_none(),
        "la fila escrita por la propia entrega no puede sobrevivir al rechazo"
    );
    assert!(
        !path.exists(),
        "el fichero rechazado no puede quedar en la ruta de la biblioteca"
    );
    assert_eq!(
        quarantined_files(dir.path()).len(),
        1,
        "el audio rechazado se conserva en cuarentena explícita, no se destruye"
    );
    assert_eq!(
        queue_status(&pool, queue_id).await,
        "downloading",
        "el gate no promociona la fila; el llamador la marca failed"
    );
}

/// #338 (revisión de #356): `tidal_pipeline` rechaza el hint por mismatch de
/// identidad y resuelve por `track_sources`/ISRC/artista+título, o crea una
/// pista nueva. La fila que escribe §9 puede llevar un `track_id` DIVERGENTE
/// al de la cola, así que la propiedad no puede comparar `track_id`: es el
/// journal de la entrega (`expected_output_path`) quien prueba que el path lo
/// escribió esta descarga.
#[tokio::test]
async fn rejected_delivery_removes_a_pipeline_row_with_a_diverged_track_id() {
    let dir = TempDir::new().unwrap();
    let pool = migrated_pool(&dir, "pipeline-diverged.db").await;
    let (queue_id, queue_track) = seed_downloading_row(&pool, &dir, 1, "hires").await;
    let worker = DownloadWorker::new(pool.clone(), DownloadWorkerState::new(1));

    let path = dir.path().join("diverged-owned.flac");
    write_verified_flac(&path, 197 * 44_100);

    let diverged_track: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title) VALUES ('Verified Track (Remaster)') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_ne!(
        diverged_track, queue_track,
        "fixture: la fila de §9 describe otra pista canónica"
    );
    seed_pipeline_ledger_row(&pool, diverged_track, &path).await;
    seed_delivery_journal(&pool, queue_id, queue_track, &dir, &path).await;

    let reason = worker
        .verify_then_complete(
            queue_id,
            &delivered_result(&path),
            expected_delivery(200_000),
            true,
            false,
            0.0,
        )
        .await
        .expect_err("el gate rechaza la duración fuera de tolerancia");
    assert!(
        reason.contains("duration out of tolerance"),
        "motivo: {reason}"
    );

    assert!(
        ledger_row(&pool, diverged_track).await.is_none(),
        "la fila de la entrega se retira aunque su track_id diverja del de la cola"
    );
    assert!(
        ledger_row(&pool, queue_track).await.is_none(),
        "el rechazo no deja ledger para el track de la cola"
    );
    assert!(
        !path.exists(),
        "el fichero rechazado no puede quedar en la ruta de la biblioteca"
    );
    assert_eq!(
        quarantined_files(dir.path()).len(),
        1,
        "el audio rechazado se conserva en cuarentena explícita"
    );
}

/// #338: sin entrada de journal que declare el path, una fila con `track_id`
/// divergente es indistinguible de la entrega de otra pista; el rechazo
/// conserva fila y fichero (no se destruye evidencia ajena).
#[tokio::test]
async fn rejected_delivery_keeps_a_diverged_row_no_journal_claims() {
    let dir = TempDir::new().unwrap();
    let pool = migrated_pool(&dir, "diverged-no-journal.db").await;
    let (queue_id, queue_track) = seed_downloading_row(&pool, &dir, 1, "hires").await;
    let worker = DownloadWorker::new(pool.clone(), DownloadWorkerState::new(1));

    let path = dir.path().join("diverged-unclaimed.flac");
    write_verified_flac(&path, 197 * 44_100);

    let diverged_track: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title) VALUES ('Another Canonical Track') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    seed_pipeline_ledger_row(&pool, diverged_track, &path).await;

    let reason = worker
        .verify_then_complete(
            queue_id,
            &delivered_result(&path),
            expected_delivery(200_000),
            true,
            false,
            0.0,
        )
        .await
        .expect_err("el gate rechaza la duración fuera de tolerancia");
    assert!(
        reason.contains("duration out of tolerance"),
        "motivo: {reason}"
    );

    assert!(
        ledger_row(&pool, diverged_track).await.is_some(),
        "sin journal no se puede atribuir la fila a esta entrega"
    );
    assert!(
        path.exists(),
        "tampoco se toca un fichero sin prueba de autoría"
    );
    assert!(ledger_row(&pool, queue_track).await.is_none());
    assert!(quarantined_files(dir.path()).is_empty());
}

/// #627: el catálogo sitúa la grabación en una recopilación, pero el ítem
/// entregado es su versión de álbum (mismo ISRC y título calificado). El gate
/// acepta la entrega: álbum, pista y disco del catálogo no son gates entre
/// releases distintos (ED-03). El worker toma el ISRC del `DownloadResult`,
/// que el adaptador rellena con los metadatos del ítem de la API.
#[tokio::test]
async fn album_version_of_a_compilation_recording_completes() {
    let dir = TempDir::new().unwrap();
    let pool = migrated_pool(&dir, "compilation-album.db").await;
    let (queue_id, track_id) = seed_downloading_row(&pool, &dir, 1, "lossless").await;
    let worker = DownloadWorker::new(pool.clone(), DownloadWorkerState::new(1));

    let path = dir.path().join("kid-a.flac");
    write_verified_flac_with_identity(
        &path,
        "Everything In Its Right Place",
        "Kid A",
        "8",
        "1",
        "GBAYE0000001",
    );
    let mut res = delivered_result(&path);
    res.title = "Everything In Its Right Place".to_string();
    res.artist = "Radiohead".to_string();
    res.album = "Kid A".to_string();
    res.isrc = Some("GBAYE0000001".to_string());
    res.item_isrc = res.isrc.clone();

    let expected = ExpectedDelivery {
        title: "Everything In Its Right Place".to_string(),
        artist: "Radiohead".to_string(),
        album: Some("The Best Of".to_string()),
        track_number: Some(11),
        disc_number: Some(2),
        isrc: Some("GBAYE0000001".to_string()),
        catalog_duration_ms: Some(200_000),
    };

    let (_, outcome) = worker
        .verify_then_complete(queue_id, &res, expected, true, false, 0.0)
        .await
        .expect("la versión de álbum de la misma grabación completa");
    assert_eq!(outcome, CompletionOutcome::Completed);
    assert_eq!(queue_status(&pool, queue_id).await, "complete");
    assert!(
        ledger_row(&pool, track_id).await.is_some(),
        "ledger escrito"
    );
}

/// #627/ED-04: mismo ISRC pero el título calificado del catálogo nombra un
/// directo y el fichero no. No se acepta ni se rechaza en silencio: la fila
/// queda en revisión (conflicto de identidad), el audio se conserva en
/// cuarentena y no hay reintento automático.
#[tokio::test]
async fn title_qualifier_conflict_goes_to_review_without_retry() {
    let dir = TempDir::new().unwrap();
    let pool = migrated_pool(&dir, "title-review.db").await;
    let (queue_id, track_id) = seed_downloading_row(&pool, &dir, 1, "lossless").await;
    let worker = DownloadWorker::new(pool.clone(), DownloadWorkerState::new(1));

    let path = dir.path().join("true-love-waits.flac");
    write_verified_flac_with_identity(
        &path,
        "True Love Waits",
        "I Might Be Wrong",
        "4",
        "1",
        "GBAYE0100002",
    );
    let mut res = delivered_result(&path);
    res.title = "True Love Waits".to_string();
    res.artist = "Radiohead".to_string();
    res.album = "I Might Be Wrong".to_string();
    res.isrc = Some("GBAYE0100002".to_string());
    res.item_isrc = res.isrc.clone();

    let expected = ExpectedDelivery {
        title: "True Love Waits - Live at Oslo Spektrum, Oslo, Norway, 9/9/2001".to_string(),
        artist: "Radiohead".to_string(),
        album: Some("The Best Of".to_string()),
        track_number: Some(4),
        disc_number: Some(1),
        isrc: Some("GBAYE0100002".to_string()),
        catalog_duration_ms: Some(200_000),
    };

    // Ruta real de Tidal: la fila del ledger y el journal ya existen cuando
    // corre el gate; el rechazo debe retirar la fila y conservar el audio.
    seed_pipeline_ledger_row(&pool, track_id, &path).await;
    seed_delivery_journal(&pool, queue_id, track_id, &dir, &path).await;

    let reason = worker
        .verify_then_complete(queue_id, &res, expected, true, false, 0.0)
        .await
        .expect_err("un choque de calificador debe ir a revisión");
    assert!(
        reason.contains("IdentityConflict"),
        "la revisión se clasifica como conflicto de identidad: {reason}"
    );
    assert!(
        reason.contains("True Love Waits") && reason.contains("Live at Oslo Spektrum"),
        "la evidencia conserva las dos versiones del título: {reason}"
    );
    assert!(
        reason.contains("quarantined"),
        "el audio revisable se conserva en cuarentena: {reason}"
    );

    worker
        .mark_permanent_failure(
            queue_id,
            "failed",
            &format!("DeliveryVerificationFailed: {reason}"),
        )
        .await;

    let row: (String, Option<String>, Option<String>, Option<String>, i64) = sqlx::query_as(
        "SELECT status, failure_class, quality_decision, next_attempt_at, retry_count \
         FROM download_queue WHERE id = ?",
    )
    .bind(queue_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(row.0, "failed");
    assert_eq!(row.1.as_deref(), Some("identity_conflict"));
    assert_eq!(row.2.as_deref(), Some("AmbiguousSource"));
    assert!(row.3.is_none(), "sin reintento automático en bucle");
    assert_eq!(row.4, 1, "un solo intento registrado");
    assert!(
        ledger_row(&pool, track_id).await.is_none(),
        "la fila de la propia entrega se retira antes de la revisión"
    );
    assert_eq!(
        quarantined_files(dir.path()).len(),
        1,
        "el audio queda en cuarentena para la revisión"
    );
}

/// #664: el ISRC que solo viene de la petición no acredita la grabación. Sin el
/// que reporta la API del proveedor, el gate no relaja álbum, pista ni disco.
#[tokio::test]
async fn an_isrc_copied_from_the_request_does_not_prove_the_delivery() {
    let dir = TempDir::new().unwrap();
    let pool = migrated_pool(&dir, "tautology.db").await;
    let (queue_id, _) = seed_downloading_row(&pool, &dir, 1, "lossless").await;
    let worker = DownloadWorker::new(pool.clone(), DownloadWorkerState::new(1));

    let path = dir.path().join("kid-a.flac");
    write_verified_flac_with_identity(
        &path,
        "Everything In Its Right Place",
        "Kid A",
        "8",
        "1",
        "GBAYE0000001",
    );
    let mut res = delivered_result(&path);
    res.title = "Everything In Its Right Place".to_string();
    res.artist = "Radiohead".to_string();
    res.album = "Kid A".to_string();
    res.isrc = Some("GBAYE0000001".to_string());

    let expected = ExpectedDelivery {
        title: "Everything In Its Right Place".to_string(),
        artist: "Radiohead".to_string(),
        album: Some("The Best Of".to_string()),
        track_number: Some(11),
        disc_number: Some(2),
        isrc: Some("GBAYE0000001".to_string()),
        catalog_duration_ms: Some(200_000),
    };

    let rejection = worker
        .verify_then_complete(queue_id, &res, expected, true, false, 0.0)
        .await
        .expect_err("sin ISRC del ítem el álbum entregado no coincide");
    assert!(rejection.contains("album"), "{rejection}");
    assert_ne!(queue_status(&pool, queue_id).await, "complete");
}
