//! #673 — el enriquecimiento escribe en el fichero lo que deja en la BD.
//!
//! Antes: `enrich_single_track` actualizaba `tracks` y el fichero se quedaba como lo
//! trajo la descarga (género 93/100 en BD y 21/100 en ficheros). Estos tests usan ficheros
//! FLAC/M4A desechables en un directorio temporal, el esquema real (migraciones) y, para
//! el recorrido completo, la caché persistente de MusicBrainz sembrada (sin red).

use sqlx::migrate::Migrator;
use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;
use std::path::{Path, PathBuf};
use syncify_tauri_lib::services::enriched_file_tags::{
    refresh_download_completeness, retag_file_from_db, RetagOutcome,
};
use syncify_tauri_lib::services::incremental_enrichment::{
    EnrichmentMode, IncrementalEnrichmentService,
};
use syncify_tauri_lib::services::repair_guardrail::extract_audio_content_hash_from_bytes;

const MIGRATOR: Migrator = sqlx::migrate!("./migrations");
const MBID: &str = "5441c29d-3602-4898-b1a1-b77fa23b8e50";
const ALBUM_MBID: &str = "9a1b2c3d-4e5f-4a6b-8c7d-0e1f2a3b4c5d";

/// FLAC mínimo válido (STREAMINFO + un comentario TITLE) seguido de «tramas» falsas:
/// sirven para comprobar que el audio no se toca.
fn write_flac(path: &Path, extra_comments: &[(&str, &str)]) {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"fLaC");
    bytes.extend_from_slice(&[0x00, 0x00, 0x00, 0x22]); // STREAMINFO (no último), 34 bytes
    bytes.extend_from_slice(&[0x10, 0x00, 0x10, 0x00]); // tamaños de bloque mín/máx
    bytes.extend_from_slice(&[0; 6]); // tamaños de trama mín/máx
    bytes.extend_from_slice(&[0x0A, 0xC4, 0x42, 0xF0]); // 44,1 kHz, 2 canales, 16 bits
    bytes.extend_from_slice(&[0; 4]); // total de muestras
    bytes.extend_from_slice(&[0; 16]); // MD5
                                       // VORBIS_COMMENT (último bloque).
    let mut vc = Vec::new();
    let vendor = b"test";
    vc.extend_from_slice(&(vendor.len() as u32).to_le_bytes());
    vc.extend_from_slice(vendor);
    let mut comments = vec![("TITLE", "Heroes")];
    comments.extend_from_slice(extra_comments);
    vc.extend_from_slice(&(comments.len() as u32).to_le_bytes());
    for (k, v) in &comments {
        let entry = format!("{k}={v}");
        vc.extend_from_slice(&(entry.len() as u32).to_le_bytes());
        vc.extend_from_slice(entry.as_bytes());
    }
    bytes.push(0x80 | 4);
    bytes.extend_from_slice(&(vc.len() as u32).to_be_bytes()[1..]);
    bytes.extend_from_slice(&vc);
    bytes.extend_from_slice(&[
        0xFF, 0xF8, 0x69, 0x18, 0xDE, 0xAD, 0xBE, 0xEF, 1, 2, 3, 4, 5, 6,
    ]);
    std::fs::write(path, bytes).unwrap();
}

fn comment(path: &Path, key: &str) -> Option<Vec<String>> {
    let tag = metaflac::Tag::read_from_path(path).unwrap();
    tag.vorbis_comments()
        .and_then(|v| v.get(key).map(|vals| vals.to_vec()))
}

fn audio_hash(path: &Path) -> String {
    extract_audio_content_hash_from_bytes(&std::fs::read(path).unwrap()).unwrap()
}

async fn migrated_db() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    MIGRATOR.run(&pool).await.expect("migraciones reales");
    pool
}

struct Seeded {
    track_id: i64,
}

#[derive(Default)]
struct TrackSeed<'a> {
    isrc: Option<&'a str>,
    mbid: Option<&'a str>,
    year: Option<i32>,
    genre: Option<&'a str>,
    label: Option<&'a str>,
    bpm: Option<f64>,
    key: Option<&'a str>,
    replaygain: Option<(&'a str, &'a str)>,
    service: &'a str,
}

async fn seed_track(db: &SqlitePool, file: &Path, seed: TrackSeed<'_>) -> Seeded {
    let artist_id: i64 =
        sqlx::query_scalar("INSERT INTO artists (name) VALUES ('David Bowie') RETURNING id")
            .fetch_one(db)
            .await
            .unwrap();
    let album_id: i64 = sqlx::query_scalar(
        "INSERT INTO albums (title, musicbrainz_id) VALUES ('Heroes', ?) RETURNING id",
    )
    .bind(ALBUM_MBID)
    .fetch_one(db)
    .await
    .unwrap();
    let track_id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, album_id, track_number, isrc, musicbrainz_id, release_year,
                             genre, record_label, bpm, musical_key,
                             replaygain_track_gain, replaygain_track_peak)
         VALUES ('Heroes', ?, 1, ?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(album_id)
    .bind(seed.isrc)
    .bind(seed.mbid)
    .bind(seed.year)
    .bind(seed.genre)
    .bind(seed.label)
    .bind(seed.bpm)
    .bind(seed.key)
    .bind(seed.replaygain.map(|r| r.0))
    .bind(seed.replaygain.map(|r| r.1))
    .fetch_one(db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')")
        .bind(track_id)
        .bind(artist_id)
        .execute(db)
        .await
        .unwrap();
    let service = if seed.service.is_empty() {
        "tidal"
    } else {
        seed.service
    };
    sqlx::query(
        "INSERT INTO downloads (track_id, file_path, file_format, file_hash, metadata_completeness,
                                effective_service)
         VALUES (?, ?, 'FLAC', 'stale-hash', 100, ?)",
    )
    .bind(track_id)
    .bind(file.to_string_lossy().as_ref())
    .bind(service)
    .execute(db)
    .await
    .unwrap();
    Seeded { track_id }
}

fn temp_flac(extra: &[(&str, &str)]) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("01 - Heroes.flac");
    write_flac(&path, extra);
    (dir, path)
}

fn leftovers(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains("syncify-retag"))
        .collect()
}

#[tokio::test]
async fn the_db_values_reach_the_flac_and_the_audio_is_untouched() {
    let db = migrated_db().await;
    let (dir, path) = temp_flac(&[]);
    let audio_before = audio_hash(&path);
    let seeded = seed_track(
        &db,
        &path,
        TrackSeed {
            isrc: Some("GBAYE7700001"),
            mbid: Some(MBID),
            year: Some(1977),
            genre: Some("Rock"),
            label: Some("RCA"),
            bpm: Some(112.4),
            key: Some("D"),
            replaygain: Some(("-7.20 dB", "0.988220")),
            ..Default::default()
        },
    )
    .await;

    let outcome = retag_file_from_db(&db, seeded.track_id).await.unwrap();
    let RetagOutcome::Written { fields } = outcome else {
        panic!("expected the tags to be written, got {outcome:?}");
    };
    assert!(fields.contains(&"genre") && fields.contains(&"label"));

    assert_eq!(comment(&path, "GENRE"), Some(vec!["Rock".to_string()]));
    assert_eq!(comment(&path, "LABEL"), Some(vec!["RCA".to_string()]));
    assert_eq!(
        comment(&path, "MUSICBRAINZ_TRACKID"),
        Some(vec![MBID.to_string()])
    );
    assert_eq!(
        comment(&path, "MUSICBRAINZ_ALBUMID"),
        Some(vec![ALBUM_MBID.to_string()])
    );
    assert_eq!(
        comment(&path, "ISRC"),
        Some(vec!["GBAYE7700001".to_string()])
    );
    assert_eq!(comment(&path, "YEAR"), Some(vec!["1977".to_string()]));
    assert_eq!(comment(&path, "BPM"), Some(vec!["112".to_string()]));
    assert_eq!(
        comment(&path, "REPLAYGAIN_TRACK_GAIN"),
        Some(vec!["-7.20 dB".to_string()])
    );
    assert_eq!(
        comment(&path, "REPLAYGAIN_TRACK_PEAK"),
        Some(vec!["0.988220".to_string()])
    );
    // Lo que ya tenía el fichero se conserva y el audio no cambia ni un bit.
    assert_eq!(comment(&path, "TITLE"), Some(vec!["Heroes".to_string()]));
    assert_eq!(audio_hash(&path), audio_before);
    assert!(leftovers(dir.path()).is_empty(), "no queda copia temporal");

    // El ledger describe el fichero nuevo.
    let (hash, size): (String, i64) =
        sqlx::query_as("SELECT file_hash, file_size_bytes FROM downloads WHERE track_id = ?")
            .bind(seeded.track_id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_ne!(hash, "stale-hash");
    assert_eq!(size as u64, std::fs::metadata(&path).unwrap().len());

    // Idempotente: una segunda pasada no tiene nada que escribir.
    assert_eq!(
        retag_file_from_db(&db, seeded.track_id).await.unwrap(),
        RetagOutcome::AlreadyUpToDate
    );
}

#[tokio::test]
async fn values_the_file_already_has_are_not_overwritten() {
    let db = migrated_db().await;
    let (_dir, path) = temp_flac(&[("GENRE", "Alternative"), ("GENRE", "Indie")]);
    let seeded = seed_track(
        &db,
        &path,
        TrackSeed {
            genre: Some("Rock"),
            label: Some("RCA"),
            ..Default::default()
        },
    )
    .await;

    retag_file_from_db(&db, seeded.track_id).await.unwrap();

    assert_eq!(
        comment(&path, "GENRE"),
        Some(vec!["Alternative".to_string(), "Indie".to_string()]),
        "el género multivalor del proveedor no se degrada al primario de la BD"
    );
    assert_eq!(comment(&path, "LABEL"), Some(vec!["RCA".to_string()]));
}

#[tokio::test]
async fn sentinel_mbids_are_never_written() {
    let db = migrated_db().await;
    let (_dir, path) = temp_flac(&[]);
    let seeded = seed_track(
        &db,
        &path,
        TrackSeed {
            mbid: Some("NOT_FOUND"),
            genre: Some("Rock"),
            ..Default::default()
        },
    )
    .await;
    retag_file_from_db(&db, seeded.track_id).await.unwrap();
    assert_eq!(comment(&path, "MUSICBRAINZ_TRACKID"), None);
    assert_eq!(comment(&path, "GENRE"), Some(vec!["Rock".to_string()]));
}

#[tokio::test]
async fn the_setting_off_leaves_the_file_byte_identical() {
    let db = migrated_db().await;
    let (_dir, path) = temp_flac(&[]);
    let before = std::fs::read(&path).unwrap();
    let seeded = seed_track(
        &db,
        &path,
        TrackSeed {
            genre: Some("Rock"),
            ..Default::default()
        },
    )
    .await;
    sqlx::query("UPDATE metadata_preferences SET write_enriched_tags_to_downloads = 0")
        .execute(&db)
        .await
        .unwrap();

    assert_eq!(
        retag_file_from_db(&db, seeded.track_id).await.unwrap(),
        RetagOutcome::Skipped("disabled")
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[tokio::test]
async fn external_files_need_their_own_setting() {
    let db = migrated_db().await;
    let (_dir, path) = temp_flac(&[]);
    let before = std::fs::read(&path).unwrap();
    let seeded = seed_track(
        &db,
        &path,
        TrackSeed {
            genre: Some("Rock"),
            service: "local",
            ..Default::default()
        },
    )
    .await;

    // Fábrica: descargas sí, externos no.
    assert_eq!(
        retag_file_from_db(&db, seeded.track_id).await.unwrap(),
        RetagOutcome::Skipped("external_disabled")
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);

    sqlx::query("UPDATE metadata_preferences SET write_enriched_tags_to_external = 1")
        .execute(&db)
        .await
        .unwrap();
    assert!(matches!(
        retag_file_from_db(&db, seeded.track_id).await.unwrap(),
        RetagOutcome::Written { .. }
    ));
    assert_eq!(comment(&path, "GENRE"), Some(vec!["Rock".to_string()]));
}

#[tokio::test]
async fn write_flags_still_filter_what_is_emitted() {
    let db = migrated_db().await;
    let (_dir, path) = temp_flac(&[]);
    let seeded = seed_track(
        &db,
        &path,
        TrackSeed {
            mbid: Some(MBID),
            label: Some("RCA"),
            genre: Some("Rock"),
            ..Default::default()
        },
    )
    .await;
    sqlx::query("UPDATE metadata_preferences SET write_label = 0, write_musicbrainz_ids = 0")
        .execute(&db)
        .await
        .unwrap();
    retag_file_from_db(&db, seeded.track_id).await.unwrap();
    assert_eq!(comment(&path, "LABEL"), None);
    assert_eq!(comment(&path, "MUSICBRAINZ_TRACKID"), None);
    assert_eq!(comment(&path, "GENRE"), Some(vec!["Rock".to_string()]));
}

#[tokio::test]
async fn a_file_that_cannot_be_tagged_stays_exactly_as_it_was() {
    let db = migrated_db().await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("01 - Heroes.flac");
    std::fs::write(&path, b"this is not a flac stream at all").unwrap();
    let seeded = seed_track(
        &db,
        &path,
        TrackSeed {
            genre: Some("Rock"),
            ..Default::default()
        },
    )
    .await;

    assert!(retag_file_from_db(&db, seeded.track_id).await.is_err());
    assert_eq!(
        std::fs::read(&path).unwrap(),
        b"this is not a flac stream at all"
    );
    assert!(leftovers(dir.path()).is_empty());
}

#[tokio::test]
async fn m4a_gets_the_enriched_tags_too() {
    let db = migrated_db().await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("01 - Heroes.m4a");
    let made = std::process::Command::new("ffmpeg")
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=1",
            "-c:a",
            "aac",
            "-f",
            "mp4",
        ])
        .arg(&path)
        .output();
    assert!(
        matches!(&made, Ok(out) if out.status.success()),
        "ffmpeg no disponible o no pudo crear el M4A de prueba: el test no puede pasar sin su fixture"
    );
    let seeded = seed_track(
        &db,
        &path,
        TrackSeed {
            mbid: Some(MBID),
            year: Some(1977),
            genre: Some("Rock"),
            label: Some("RCA"),
            ..Default::default()
        },
    )
    .await;
    sqlx::query("UPDATE downloads SET file_format = 'AAC' WHERE track_id = ?")
        .bind(seeded.track_id)
        .execute(&db)
        .await
        .unwrap();
    let audio_before = audio_hash(&path);

    assert!(matches!(
        retag_file_from_db(&db, seeded.track_id).await.unwrap(),
        RetagOutcome::Written { .. }
    ));

    let tag = mp4ameta::Tag::read_from_path(&path).unwrap();
    assert_eq!(tag.genre(), Some("Rock"));
    assert_eq!(tag.year(), Some("1977"));
    let label = mp4ameta::FreeformIdent::new_static("com.apple.iTunes", "LABEL");
    assert_eq!(tag.strings_of(&label).next(), Some("RCA"));
    let mbid = mp4ameta::FreeformIdent::new_static("com.apple.iTunes", "MusicBrainz Track Id");
    assert_eq!(tag.strings_of(&mbid).next(), Some(MBID));
    assert_eq!(audio_hash(&path), audio_before);
}

#[tokio::test]
async fn the_enrichment_run_writes_what_musicbrainz_gave_to_the_file() {
    const ISRC: &str = "GBAYE7700099";
    let db = migrated_db().await;
    let (_dir, path) = temp_flac(&[]);
    // BPM y tonalidad presentes: el recorrido no necesita analizar audio.
    let seeded = seed_track(
        &db,
        &path,
        TrackSeed {
            isrc: Some(ISRC),
            bpm: Some(112.0),
            key: Some("D"),
            ..Default::default()
        },
    )
    .await;

    // La caché persistente de MusicBrainz evita la red: es la misma que lee el cliente.
    let recording = serde_json::json!({
        "id": MBID,
        "title": "Heroes",
        "releases": [{
            "id": ALBUM_MBID,
            "title": "Heroes",
            "date": "1977-10-14",
            "label-info": [{"label": {"id": null, "name": "RCA"}}]
        }]
    });
    sqlx::query("INSERT INTO mb_query_cache (cache_key, kind, payload) VALUES (?, 'isrc', ?)")
        .bind(format!("isrc:{ISRC}"))
        .bind(recording.to_string())
        .execute(&db)
        .await
        .unwrap();

    let service = IncrementalEnrichmentService::with_db(db.clone());
    let summary = service
        .run_enrichment(
            &db,
            EnrichmentMode::Selection,
            Some(vec![seeded.track_id]),
            |_| {},
        )
        .await
        .unwrap();
    assert_eq!(summary.modified_tracks, 1, "{:?}", summary.items);

    // La BD ya lo tenía (antes de #673 el recorrido terminaba aquí)...
    let (db_mbid, db_label, db_year): (Option<String>, Option<String>, Option<i32>) =
        sqlx::query_as(
            "SELECT musicbrainz_id, record_label, release_year FROM tracks WHERE id = ?",
        )
        .bind(seeded.track_id)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(db_mbid.as_deref(), Some(MBID));
    assert_eq!(db_label.as_deref(), Some("RCA"));
    assert_eq!(db_year, Some(1977));

    // ...y ahora el fichero también.
    assert_eq!(
        comment(&path, "MUSICBRAINZ_TRACKID"),
        Some(vec![MBID.to_string()])
    );
    assert_eq!(comment(&path, "LABEL"), Some(vec!["RCA".to_string()]));
    assert_eq!(comment(&path, "YEAR"), Some(vec!["1977".to_string()]));

    // `metadata_completeness` ya no es el 100 binario de la descarga.
    let completeness: i64 =
        sqlx::query_scalar("SELECT metadata_completeness FROM downloads WHERE track_id = ?")
            .bind(seeded.track_id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert!(
        (1..100).contains(&completeness),
        "sin género ni portada la completitud no puede ser 100 (fue {completeness})"
    );
}

#[tokio::test]
async fn completeness_is_measured_and_local_imports_keep_their_scan_score() {
    let db = migrated_db().await;
    let (_dir, path) = temp_flac(&[]);
    let full = seed_track(
        &db,
        &path,
        TrackSeed {
            isrc: Some("GBAYE7700001"),
            mbid: Some(MBID),
            year: Some(1977),
            genre: Some("Rock"),
            ..Default::default()
        },
    )
    .await;
    refresh_download_completeness(&db, full.track_id)
        .await
        .unwrap();
    let measured: i64 =
        sqlx::query_scalar("SELECT metadata_completeness FROM downloads WHERE track_id = ?")
            .bind(full.track_id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert!(
        (80..100).contains(&measured),
        "faltaba la portada: {measured}"
    );

    sqlx::query("UPDATE downloads SET effective_service = 'local', metadata_completeness = 42")
        .execute(&db)
        .await
        .unwrap();
    refresh_download_completeness(&db, full.track_id)
        .await
        .unwrap();
    let kept: i64 =
        sqlx::query_scalar("SELECT metadata_completeness FROM downloads WHERE track_id = ?")
            .bind(full.track_id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(kept, 42);
}
