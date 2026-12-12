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
use syncify_tauri_lib::services::mp4_writer::{apply_and_verify_mp4_tags, Mp4Metadata};
use syncify_tauri_lib::services::repair_guardrail::extract_audio_content_hash_from_bytes;
use syncify_tauri_lib::services::tag_writer::{apply_flac_tags, FlacMetadata};

const MIGRATOR: Migrator = sqlx::migrate!("./migrations");
const MBID: &str = "5441c29d-3602-4898-b1a1-b77fa23b8e50";
const ALBUM_MBID: &str = "9a1b2c3d-4e5f-4a6b-8c7d-0e1f2a3b4c5d";
const ARTIST_MBID: &str = "5b11f4ce-a62d-471e-81fc-a69a8278c7da";
const ALBUMARTIST_MBID: &str = "b95ce3ff-3d05-4e87-9e01-c97b66af13d4";
const RELEASE_GROUP_MBID: &str = "6a1b2c3d-4e5f-4a6b-8c7d-1e2f3a4b5c6d";
const WORK_MBID: &str = "7b2c3d4e-5f60-4b7c-9d8e-2f3a4b5c6d7e";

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

/// #857: los cuatro IDs que el re-etiquetado no leía (artista, artista del
/// álbum, release group y obra) con los valores que dejó el enriquecimiento.
async fn seed_musicbrainz_links(db: &SqlitePool, track_id: i64) {
    let (album_id, artist_id): (i64, i64) = sqlx::query_as(
        "SELECT t.album_id, ta.artist_id FROM tracks t
         JOIN track_artists ta ON ta.track_id = t.id WHERE t.id = ?",
    )
    .bind(track_id)
    .fetch_one(db)
    .await
    .unwrap();
    sqlx::query("UPDATE artists SET musicbrainz_id = ? WHERE id = ?")
        .bind(ARTIST_MBID)
        .bind(artist_id)
        .execute(db)
        .await
        .unwrap();
    let album_artist_id: i64 = sqlx::query_scalar(
        "INSERT INTO artists (name, musicbrainz_id) VALUES ('Brian Eno', ?) RETURNING id",
    )
    .bind(ALBUMARTIST_MBID)
    .fetch_one(db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (?, ?, 1)")
        .bind(album_id)
        .bind(album_artist_id)
        .execute(db)
        .await
        .unwrap();
    sqlx::query("UPDATE albums SET musicbrainz_release_group_id = ? WHERE id = ?")
        .bind(RELEASE_GROUP_MBID)
        .bind(album_id)
        .execute(db)
        .await
        .unwrap();
    sqlx::query("UPDATE tracks SET musicbrainz_work_id = ? WHERE id = ?")
        .bind(WORK_MBID)
        .bind(track_id)
        .execute(db)
        .await
        .unwrap();
}

#[tokio::test]
async fn the_four_remaining_musicbrainz_ids_reach_the_flac() {
    let db = migrated_db().await;
    let (_dir, path) = temp_flac(&[]);
    let seeded = seed_track(
        &db,
        &path,
        TrackSeed {
            mbid: Some(MBID),
            ..Default::default()
        },
    )
    .await;
    seed_musicbrainz_links(&db, seeded.track_id).await;
    let audio_before = audio_hash(&path);

    let RetagOutcome::Written { fields } = retag_file_from_db(&db, seeded.track_id).await.unwrap()
    else {
        panic!("expected the tags to be written");
    };
    for field in [
        "musicbrainz_artist_id",
        "musicbrainz_albumartist_id",
        "musicbrainz_release_group_id",
        "musicbrainz_work_id",
    ] {
        assert!(fields.contains(&field), "falta {field}: {fields:?}");
    }

    assert_eq!(
        comment(&path, "MUSICBRAINZ_ARTISTID"),
        Some(vec![ARTIST_MBID.to_string()])
    );
    assert_eq!(
        comment(&path, "MUSICBRAINZ_ALBUMARTISTID"),
        Some(vec![ALBUMARTIST_MBID.to_string()])
    );
    assert_eq!(
        comment(&path, "MUSICBRAINZ_RELEASEGROUPID"),
        Some(vec![RELEASE_GROUP_MBID.to_string()])
    );
    assert_eq!(
        comment(&path, "MUSICBRAINZ_WORKID"),
        Some(vec![WORK_MBID.to_string()])
    );
    assert_eq!(audio_hash(&path), audio_before);

    // Idempotente: con los cuatro ya escritos no queda nada que hacer.
    assert_eq!(
        retag_file_from_db(&db, seeded.track_id).await.unwrap(),
        RetagOutcome::AlreadyUpToDate
    );
}

#[tokio::test]
async fn existing_artist_ids_and_the_musicbrainz_ids_setting_are_respected() {
    let db = migrated_db().await;
    let (_dir, path) = temp_flac(&[("MUSICBRAINZ_ARTISTID", "de-la-descarga")]);
    let seeded = seed_track(&db, &path, TrackSeed::default()).await;
    seed_musicbrainz_links(&db, seeded.track_id).await;

    retag_file_from_db(&db, seeded.track_id).await.unwrap();
    assert_eq!(
        comment(&path, "MUSICBRAINZ_ARTISTID"),
        Some(vec!["de-la-descarga".to_string()]),
        "lo que el fichero ya tiene no se pisa"
    );
    assert_eq!(
        comment(&path, "MUSICBRAINZ_WORKID"),
        Some(vec![WORK_MBID.to_string()])
    );

    // Con `write_musicbrainz_ids` apagado no se escribe ninguno (BD aparte:
    // el sembrado reutiliza nombres y MBIDs únicos).
    let db_off = migrated_db().await;
    let (_dir_off, path_off) = temp_flac(&[]);
    let off = seed_track(&db_off, &path_off, TrackSeed::default()).await;
    seed_musicbrainz_links(&db_off, off.track_id).await;
    sqlx::query("UPDATE metadata_preferences SET write_musicbrainz_ids = 0")
        .execute(&db_off)
        .await
        .unwrap();
    retag_file_from_db(&db_off, off.track_id).await.unwrap();
    for key in [
        "MUSICBRAINZ_ARTISTID",
        "MUSICBRAINZ_ALBUMARTISTID",
        "MUSICBRAINZ_RELEASEGROUPID",
        "MUSICBRAINZ_WORKID",
    ] {
        assert_eq!(comment(&path_off, key), None, "{key} con el ajuste apagado");
    }
}

#[tokio::test]
async fn the_remaining_musicbrainz_ids_reach_the_m4a_too() {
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
    let seeded = seed_track(&db, &path, TrackSeed::default()).await;
    sqlx::query("UPDATE downloads SET file_format = 'AAC' WHERE track_id = ?")
        .bind(seeded.track_id)
        .execute(&db)
        .await
        .unwrap();
    seed_musicbrainz_links(&db, seeded.track_id).await;

    assert!(matches!(
        retag_file_from_db(&db, seeded.track_id).await.unwrap(),
        RetagOutcome::Written { .. }
    ));

    let tag = mp4ameta::Tag::read_from_path(&path).unwrap();
    for (name, expected) in [
        ("MusicBrainz Artist Id", ARTIST_MBID),
        ("MusicBrainz Album Artist Id", ALBUMARTIST_MBID),
        ("MusicBrainz Release Group Id", RELEASE_GROUP_MBID),
        ("MusicBrainz Work Id", WORK_MBID),
    ] {
        let ident = mp4ameta::FreeformIdent::new_static("com.apple.iTunes", name);
        assert_eq!(tag.strings_of(&ident).next(), Some(expected), "{name}");
    }
}

// ---------------------------------------------------------------------------
// #857 — las descargas de Tidal llevan los créditos por rol.
//
// La respuesta de `tracks/{id}/credits` es un fixture (sin red): se convierte en
// la cadena de créditos del proveedor y el escritor FLAC y el de M4A la reparten
// en `PRODUCER`, `MIXER`, `ENGINEER`, `LYRICIST`, … sobre ficheros desechables.
// ---------------------------------------------------------------------------

/// Respuesta de `GET /v1/tracks/{id}/credits` (nombres inventados).
fn tidal_credits_response() -> serde_json::Value {
    serde_json::json!([
        {"type": "Producer", "contributors": [{"name": "Ana Prueba", "id": 1}]},
        {"type": "Mixing Engineer", "contributors": [{"name": "Beto Ejemplo", "id": 2}]},
        {"type": "Mastering Engineer", "contributors": [{"name": "Beto Ejemplo", "id": 2}]},
        {"type": "Engineer", "contributors": [{"name": "Carla Muestra", "id": 3}]},
        {"type": "Lyricist", "contributors": [{"name": "Dario Falso", "id": 4}]},
        {"type": "Composer", "contributors": [{"name": "Dario Falso", "id": 4}]},
        {"type": "Arranger", "contributors": [{"name": "Eva Dato", "id": 5}]},
        {"type": "Remixer", "contributors": [{"name": "Gael Otro", "id": 6}]},
        {"type": "Vocals", "contributors": [{"name": "Ana Prueba", "id": 1}]},
        {"type": "Guitar", "contributors": [{"name": "Hugo Tercero", "id": 7}]}
    ])
}

fn credit_values(values: &[&str]) -> Option<Vec<String>> {
    Some(values.iter().map(|s| s.to_string()).collect())
}

fn make_credits_m4a(path: &Path) {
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
        .arg(path)
        .output();
    assert!(
        matches!(&made, Ok(out) if out.status.success()),
        "ffmpeg no disponible o no pudo crear el M4A de prueba: el test no puede pasar sin su fixture"
    );
}

fn credit_atom(tag: &mp4ameta::Tag, name: &'static str) -> Vec<String> {
    let ident = mp4ameta::FreeformIdent::new_static("com.apple.iTunes", name);
    tag.strings_of(&ident).map(str::to_string).collect()
}

#[test]
fn a_tidal_flac_carries_the_per_role_credits() {
    let credits = syncify_core_domain::credit_string_from_tidal_json(&tidal_credits_response());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("01 - Heroes.flac");
    write_flac(&path, &[]);

    // Lo que hace el pipeline: créditos en `performers` y, sin compositor del
    // proveedor, el de los créditos en `composer`.
    let meta = FlacMetadata {
        title: "Heroes".into(),
        artist: "Ana Prueba".into(),
        album: "Heroes".into(),
        performers: Some(credits.clone()),
        composer: syncify_core_domain::composer_from_credit_string(&credits),
        ..Default::default()
    };
    apply_flac_tags(&path, &meta).unwrap();

    assert_eq!(comment(&path, "PRODUCER"), credit_values(&["Ana Prueba"]));
    assert_eq!(comment(&path, "MIXER"), credit_values(&["Beto Ejemplo"]));
    assert_eq!(
        comment(&path, "ENGINEER"),
        credit_values(&["Beto Ejemplo", "Carla Muestra"])
    );
    assert_eq!(comment(&path, "LYRICIST"), credit_values(&["Dario Falso"]));
    assert_eq!(comment(&path, "COMPOSER"), credit_values(&["Dario Falso"]));
    assert_eq!(comment(&path, "ARRANGER"), credit_values(&["Eva Dato"]));
    assert_eq!(comment(&path, "REMIXER"), credit_values(&["Gael Otro"]));
    assert_eq!(
        comment(&path, "PERFORMER"),
        credit_values(&["Ana Prueba (vocals)", "Hugo Tercero (guitar)"])
    );
}

#[test]
fn a_tidal_flac_without_credits_keeps_the_artist_as_performer() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("01 - Heroes.flac");
    write_flac(&path, &[]);
    let meta = FlacMetadata {
        title: "Heroes".into(),
        artist: "Ana Prueba".into(),
        album: "Heroes".into(),
        performers: Some("Ana Prueba".into()),
        ..Default::default()
    };
    apply_flac_tags(&path, &meta).unwrap();
    assert_eq!(comment(&path, "PERFORMER"), credit_values(&["Ana Prueba"]));
    assert_eq!(comment(&path, "PRODUCER"), None);
}

#[test]
fn a_tidal_m4a_carries_the_per_role_credits() {
    let credits = syncify_core_domain::credit_string_from_tidal_json(&tidal_credits_response());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("01 - Heroes.m4a");
    make_credits_m4a(&path);

    let meta = Mp4Metadata {
        title: "Heroes".into(),
        artist: "Ana Prueba".into(),
        album: "Heroes".into(),
        performer: Some("Ana Prueba".into()),
        credits: Some(credits),
        ..Default::default()
    };
    apply_and_verify_mp4_tags(&path, &meta).unwrap();

    let tag = mp4ameta::Tag::read_from_path(&path).unwrap();
    assert_eq!(credit_atom(&tag, "PRODUCER"), vec!["Ana Prueba"]);
    assert_eq!(credit_atom(&tag, "MIXER"), vec!["Beto Ejemplo"]);
    assert_eq!(
        credit_atom(&tag, "ENGINEER"),
        vec!["Beto Ejemplo", "Carla Muestra"]
    );
    assert_eq!(credit_atom(&tag, "LYRICIST"), vec!["Dario Falso"]);
    assert_eq!(credit_atom(&tag, "ARRANGER"), vec!["Eva Dato"]);
    assert_eq!(credit_atom(&tag, "REMIXER"), vec!["Gael Otro"]);
    assert_eq!(
        credit_atom(&tag, "PERFORMER"),
        vec!["Ana Prueba (vocals)", "Hugo Tercero (guitar)"]
    );
    // Sin compositor del proveedor, `©wrt` sale de los créditos.
    assert_eq!(tag.composers().collect::<Vec<_>>(), vec!["Dario Falso"]);
}

#[test]
fn the_provider_composer_wins_over_the_credits_in_the_m4a() {
    let credits = syncify_core_domain::credit_string_from_tidal_json(&tidal_credits_response());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("01 - Heroes.m4a");
    make_credits_m4a(&path);
    let meta = Mp4Metadata {
        title: "Heroes".into(),
        artist: "Ana Prueba".into(),
        album: "Heroes".into(),
        composer: Some("Otro Compositor".into()),
        credits: Some(credits),
        ..Default::default()
    };
    apply_and_verify_mp4_tags(&path, &meta).unwrap();
    let tag = mp4ameta::Tag::read_from_path(&path).unwrap();
    assert_eq!(tag.composers().collect::<Vec<_>>(), vec!["Otro Compositor"]);
}

#[test]
fn an_m4a_without_credits_keeps_only_the_plain_performer() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("01 - Heroes.m4a");
    make_credits_m4a(&path);
    let meta = Mp4Metadata {
        title: "Heroes".into(),
        artist: "Ana Prueba".into(),
        album: "Heroes".into(),
        performer: Some("Ana Prueba".into()),
        credits: None,
        ..Default::default()
    };
    apply_and_verify_mp4_tags(&path, &meta).unwrap();
    let tag = mp4ameta::Tag::read_from_path(&path).unwrap();
    assert_eq!(credit_atom(&tag, "PERFORMER"), vec!["Ana Prueba"]);
    assert!(credit_atom(&tag, "PRODUCER").is_empty());
    assert!(credit_atom(&tag, "MIXER").is_empty());
}

#[test]
fn retagging_an_m4a_replaces_the_previous_role_atoms() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("01 - Heroes.m4a");
    make_credits_m4a(&path);
    let first = Mp4Metadata {
        title: "Heroes".into(),
        artist: "Ana Prueba".into(),
        album: "Heroes".into(),
        credits: Some("Ana Prueba, Producer - Beto Ejemplo, Remixer".into()),
        ..Default::default()
    };
    apply_and_verify_mp4_tags(&path, &first).unwrap();
    let second = Mp4Metadata {
        credits: Some("Carla Muestra, Producer - Dario Falso, Mixer".into()),
        ..first.clone()
    };
    apply_and_verify_mp4_tags(&path, &second).unwrap();

    let tag = mp4ameta::Tag::read_from_path(&path).unwrap();
    assert_eq!(credit_atom(&tag, "PRODUCER"), vec!["Carla Muestra"]);
    assert_eq!(credit_atom(&tag, "MIXER"), vec!["Dario Falso"]);
    assert!(
        credit_atom(&tag, "REMIXER").is_empty(),
        "el remixer anterior no sobrevive"
    );
}
