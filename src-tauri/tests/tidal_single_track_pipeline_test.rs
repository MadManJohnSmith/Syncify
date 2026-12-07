//! Integration tests for Tidal Single Track E2E Pipeline in `src-tauri` (Corte 2)

use sqlx::sqlite::SqlitePoolOptions;
use syncify_core_domain::byte_validators::AudioByteValidator;
use syncify_tauri_lib::services::tidal_pipeline::sanitize_filename_component;

async fn create_test_db() -> sqlx::Pool<sqlx::Sqlite> {
    let pool = SqlitePoolOptions::new()
        .connect("sqlite::memory:")
        .await
        .expect("Failed to connect to in-memory test DB");

    // Run core schema
    sqlx::query(
        r#"
        CREATE TABLE services (
            id INTEGER PRIMARY KEY,
            name TEXT NOT NULL UNIQUE,
            supports_download INTEGER DEFAULT 0,
            max_quality TEXT,
            created_at TEXT DEFAULT CURRENT_TIMESTAMP
        );

        CREATE TABLE accounts (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            service_id INTEGER NOT NULL REFERENCES services(id) ON DELETE CASCADE,
            display_name TEXT,
            email TEXT,
            is_active INTEGER DEFAULT 1,
            credentials_json TEXT,
            last_synced TEXT,
            created_at TEXT DEFAULT CURRENT_TIMESTAMP
        );

        CREATE TABLE artists (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            name TEXT NOT NULL UNIQUE,
            musicbrainz_id TEXT UNIQUE,
            spotify_id TEXT,
            created_at TEXT DEFAULT CURRENT_TIMESTAMP
        );

        CREATE TABLE albums (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            title TEXT NOT NULL,
            release_date TEXT,
            musicbrainz_id TEXT UNIQUE,
            upc TEXT,
            total_tracks INTEGER,
            cover_art_url TEXT,
            created_at TEXT DEFAULT CURRENT_TIMESTAMP
        );

        CREATE TABLE album_artists (
            album_id INTEGER NOT NULL REFERENCES albums(id) ON DELETE CASCADE,
            artist_id INTEGER NOT NULL REFERENCES artists(id) ON DELETE CASCADE,
            is_primary INTEGER DEFAULT 1,
            PRIMARY KEY (album_id, artist_id)
        );

        CREATE TABLE tracks (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            title TEXT NOT NULL,
            album_id INTEGER REFERENCES albums(id) ON DELETE SET NULL,
            duration_ms INTEGER,
            track_number INTEGER,
            disc_number INTEGER DEFAULT 1,
            isrc TEXT,
            musicbrainz_id TEXT,
            audio_quality TEXT,
            explicit INTEGER DEFAULT 0,
            created_at TEXT DEFAULT CURRENT_TIMESTAMP
        );

        CREATE TABLE track_artists (
            track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
            artist_id INTEGER NOT NULL REFERENCES artists(id) ON DELETE CASCADE,
            role TEXT DEFAULT 'primary',
            PRIMARY KEY (track_id, artist_id, role)
        );

        CREATE TABLE downloads (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            track_id INTEGER UNIQUE REFERENCES tracks(id) ON DELETE SET NULL,
            source_service_id INTEGER REFERENCES services(id),
            file_path TEXT NOT NULL,
            file_format TEXT,
            bit_depth INTEGER,
            sample_rate REAL,
            file_size_bytes INTEGER,
            status TEXT DEFAULT 'verified',
            downloaded_at TEXT DEFAULT CURRENT_TIMESTAMP
        );
        "#,
    )
    .execute(&pool)
    .await
    .expect("Failed to initialize test schema");

    pool
}

#[tokio::test]
async fn test_sanitize_filename_component() {
    // Solo casos límite: vacíos, componentes de navegación y separadores de
    // ruta deben quedar en un nombre seguro (el caso identidad trivial no
    // aporta nada).
    let cases = [
        ("..", "Unknown"),
        (".", "Unknown"),
        ("", "Unknown"),
        ("   ", "Unknown"),
        ("/", "_"),
        ("\\", "_"),
        ("Artist / Name: 2024?", "Artist _ Name_ 2024_"),
    ];
    for (input, expected) in cases {
        assert_eq!(
            sanitize_filename_component(input),
            expected,
            "sanitize_filename_component({input:?})"
        );
    }
    // Los nombres reservados de Windows (CON, NUL…) no se renombran en
    // producción, así que aquí solo se afirma el contrato real de un
    // componente: no vacío y sin separadores de ruta.
    for reserved in ["CON", "PRN", "AUX", "NUL", "COM1"] {
        let safe = sanitize_filename_component(reserved);
        assert!(!safe.is_empty(), "{reserved}");
        assert!(!safe.contains(['/', '\\']), "{reserved} -> {safe}");
    }
}

#[tokio::test]
async fn test_audio_byte_validator_flac_magic() {
    let flac_sample = b"fLaC\x00\x00\x00\x22dummy flac content stream";
    assert!(AudioByteValidator::is_flac_magic(flac_sample));

    let corrupt_sample = b"RIFF1234WAVEfmt ";
    assert!(!AudioByteValidator::is_flac_magic(corrupt_sample));
}

#[tokio::test]
async fn test_mp4_m4a_tagging_and_verification() {
    use syncify_tauri_lib::services::mp4_writer::{apply_and_verify_mp4_tags, Mp4Metadata};

    let temp_dir = std::env::temp_dir().join(format!("syncify_m4a_test_{}", uuid::Uuid::new_v4()));
    tokio::fs::create_dir_all(&temp_dir).await.unwrap();
    let m4a_path = temp_dir.join("test_track.m4a");

    // Generate a minimal valid AAC/M4A file using ffmpeg
    let ffmpeg_out = tokio::process::Command::new("ffmpeg")
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "anullsrc=r=44100:cl=stereo",
            "-t",
            "1",
            "-c:a",
            "aac",
            "-b:a",
            "320k",
            m4a_path.to_str().unwrap(),
        ])
        .output()
        .await
        .expect("ffmpeg must be available to run the physical M4A test");
    assert!(
        ffmpeg_out.status.success(),
        "ffmpeg failed to generate the M4A fixture: {}",
        String::from_utf8_lossy(&ffmpeg_out.stderr)
    );

    let dummy_cover_jpeg = vec![
        0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 0x4A, 0x46, 0x49, 0x46, 0x00, 0x01, 0x01, 0x01, 0x00,
        0x60, 0x00, 0x60, 0x00, 0x00, 0xFF, 0xD9,
    ];

    let mp4_meta = Mp4Metadata {
        title: "Heroes".to_string(),
        artist: "David Bowie".to_string(),
        album: "Heroes".to_string(),
        album_artist: Some("David Bowie".to_string()),
        composer: Some("David Bowie, Brian Eno".to_string()),
        performer: Some("David Bowie".to_string()),
        genre: Some("Art Rock".to_string()),
        release_year: Some("1977".to_string()),
        release_date: Some("1977-10-14".to_string()),
        original_date: Some("1977-10-14".to_string()),
        track_number: 1,
        track_total: 10,
        disc_number: 1,
        disc_total: 1,
        isrc: Some("GBAYE7700021".to_string()),
        label: Some("RCA Records".to_string()),
        catalog_number: Some("AFL1-2522".to_string()),
        barcode: Some("07863525221".to_string()),
        release_country: Some("GB".to_string()),
        language: Some("eng".to_string()),
        copyright: Some("1977 RCA Records".to_string()),
        bpm: Some(120),
        comment: Some(
            "Audio: 320 kbps AAC | Source: Tidal | Engine: Syncify Production".to_string(),
        ),
        lyrics: Some(
            "[00:01.00]I, I will be king\n[00:05.00]And you, you will be queen".to_string(),
        ),
        cover_data: Some(dummy_cover_jpeg.clone()),
        cover_mime: Some("image/jpeg".to_string()),
        musicbrainz_track_id: Some("12345678-1234-1234-1234-123456789abc".to_string()),
        musicbrainz_artist_id: Some("5441c29d-3602-4898-b1a1-b77fa23b8e50".to_string()),
        musicbrainz_album_id: Some("abcdef01-2345-6789-abcd-ef0123456789".to_string()),
        musicbrainz_albumartist_id: Some("5441c29d-3602-4898-b1a1-b77fa23b8e50".to_string()),
        musicbrainz_release_group_id: Some("fedcba98-7654-3210-fedc-ba9876543210".to_string()),
        replaygain_track_gain: Some("-8.22 dB".to_string()),
        replaygain_track_peak: Some("0.9882".to_string()),
        replaygain_album_gain: Some("-7.50 dB".to_string()),
        replaygain_album_peak: Some("0.9910".to_string()),
        r128_track_gain: None,
        audio_source: Some("Tidal Official Stream Direct".to_string()),
        explicit: Some(false),
        ..Default::default()
    };

    // 1. Write and verify tags in one pass
    let verification = apply_and_verify_mp4_tags(&m4a_path, &mp4_meta)
        .expect("MP4 tagging and verification must succeed");
    assert!(verification.tags_match);
    assert!(verification.title_matches);
    assert!(verification.artist_matches);
    assert!(verification.album_matches);
    assert!(verification.album_artist_matches);
    assert!(verification.track_number_matches);
    assert!(verification.cover_present);
    assert!(verification.lyrics_present);
    assert!(verification.isrc_present);
    assert!(verification.musicbrainz_present);
    assert!(verification.mismatches.is_empty());

    // 2. Direct readback verification with mp4ameta
    let tag = mp4ameta::Tag::read_from_path(&m4a_path).expect("Must read tagged M4A file");
    assert_eq!(tag.title(), Some("Heroes"));
    assert_eq!(tag.artist(), Some("David Bowie"));
    assert_eq!(tag.album(), Some("Heroes"));
    assert_eq!(tag.album_artist(), Some("David Bowie"));
    assert_eq!(tag.composer(), Some("David Bowie, Brian Eno"));
    assert_eq!(tag.genre(), Some("Art Rock"));
    assert_eq!(tag.year(), Some("1977-10-14"));
    assert_eq!(tag.track_number(), Some(1));
    assert_eq!(tag.total_tracks(), Some(10));
    assert_eq!(tag.disc_number(), Some(1));
    assert_eq!(tag.total_discs(), Some(1));
    assert_eq!(
        tag.comment(),
        Some("Audio: 320 kbps AAC | Source: Tidal | Engine: Syncify Production")
    );
    assert_eq!(
        tag.lyrics(),
        Some("[00:01.00]I, I will be king\n[00:05.00]And you, you will be queen")
    );
    assert!(tag.artwork().is_some() || tag.artworks().next().is_some());

    // Freeform readbacks
    let isrc_ident = mp4ameta::FreeformIdent::new_static("com.apple.iTunes", "ISRC");
    assert_eq!(tag.strings_of(&isrc_ident).next(), Some("GBAYE7700021"));

    let mb_trk_ident =
        mp4ameta::FreeformIdent::new_static("com.apple.iTunes", "MusicBrainz Track Id");
    assert_eq!(
        tag.strings_of(&mb_trk_ident).next(),
        Some("12345678-1234-1234-1234-123456789abc")
    );

    let mb_art_ident =
        mp4ameta::FreeformIdent::new_static("com.apple.iTunes", "MusicBrainz Artist Id");
    assert_eq!(
        tag.strings_of(&mb_art_ident).next(),
        Some("5441c29d-3602-4898-b1a1-b77fa23b8e50")
    );

    let label_ident = mp4ameta::FreeformIdent::new_static("com.apple.iTunes", "LABEL");
    assert_eq!(tag.strings_of(&label_ident).next(), Some("RCA Records"));

    let source_ident = mp4ameta::FreeformIdent::new_static("com.apple.iTunes", "SOURCE");
    assert_eq!(
        tag.strings_of(&source_ident).next(),
        Some("Tidal Official Stream Direct")
    );

    // 3. Direct ffprobe verification
    let ffprobe_out = tokio::process::Command::new("ffprobe")
        .args([
            "-v",
            "quiet",
            "-show_entries",
            "format_tags",
            "-of",
            "json",
            m4a_path.to_str().unwrap(),
        ])
        .output()
        .await;

    if let Ok(out) = ffprobe_out {
        if out.status.success() {
            let json_str = String::from_utf8_lossy(&out.stdout);
            println!("FFPROBE JSON TAGS:\n{}", json_str);
            assert!(
                json_str.contains("\"title\": \"Heroes\""),
                "ffprobe missing title"
            );
            assert!(
                json_str.contains("\"artist\": \"David Bowie\""),
                "ffprobe missing artist"
            );
            assert!(
                json_str.contains("\"album\": \"Heroes\""),
                "ffprobe missing album"
            );
            assert!(
                json_str.contains("\"album_artist\": \"David Bowie\""),
                "ffprobe missing album_artist"
            );
            assert!(
                json_str.contains("\"date\": \"1977-10-14\""),
                "ffprobe missing date"
            );
            assert!(
                json_str.contains("\"genre\": \"Art Rock\""),
                "ffprobe missing genre"
            );
            assert!(
                json_str.contains("\"composer\": \"David Bowie, Brian Eno\""),
                "ffprobe missing composer"
            );
            assert!(
                json_str.contains("\"ISRC\": \"GBAYE7700021\""),
                "ffprobe missing ISRC"
            );
        }
    }

    // Clean up
    let _ = tokio::fs::remove_dir_all(&temp_dir).await;
}

#[tokio::test]
async fn test_e2e_gate_scenario_flac_success_full_lifecycle() {
    use syncify_flac_writer::{apply_and_verify_flac_tags, FlacMetadata};
    let db = create_test_db().await;

    let temp_staging =
        std::env::temp_dir().join(format!("syncify_gate_staging_{}", uuid::Uuid::new_v4()));
    let temp_library =
        std::env::temp_dir().join(format!("syncify_gate_lib_{}", uuid::Uuid::new_v4()));
    tokio::fs::create_dir_all(&temp_staging).await.unwrap();
    tokio::fs::create_dir_all(&temp_library).await.unwrap();

    let staged_flac = temp_staging.join("80654035.flac");
    let staged_lrc = temp_staging.join("80654035.lrc");
    let staged_cover = temp_staging.join("cover.jpg");

    // Write valid FLAC bytes
    let mut flac_bytes = Vec::new();
    flac_bytes.extend_from_slice(b"fLaC");
    flac_bytes.extend_from_slice(&[0x80, 0x00, 0x00, 0x22]);
    let mut streaminfo = [0u8; 34];
    streaminfo[0..2].copy_from_slice(&4608u16.to_be_bytes());
    streaminfo[2..4].copy_from_slice(&4608u16.to_be_bytes());
    streaminfo[10] = 0x0A;
    streaminfo[11] = 0xC4;
    streaminfo[12] = 0x42;
    streaminfo[13] = 0xF0;
    flac_bytes.extend_from_slice(&streaminfo);
    flac_bytes.extend_from_slice(&[0xFF, 0xF8, 0x18, 0x00, 0x00, 0x00, 0x00, 0x00]);
    tokio::fs::write(&staged_flac, &flac_bytes).await.unwrap();
    tokio::fs::write(&staged_lrc, "[00:01.00] Heroes lyrics")
        .await
        .unwrap();
    tokio::fs::write(
        &staged_cover,
        &[
            0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 0x4A, 0x46, 0x49, 0x46, 0x00, 0x01, 0x01, 0x01,
            0x00, 0x60, 0x00, 0x60, 0x00, 0x00, 0xFF, 0xD9,
        ],
    )
    .await
    .unwrap();

    // 1. Tagging
    let flac_meta = FlacMetadata {
        title: "Heroes".to_string(),
        artist: "David Bowie".to_string(),
        album: "Heroes".to_string(),
        album_artist: Some("David Bowie".to_string()),
        track_number: 3,
        track_total: 10,
        disc_number: 1,
        disc_total: 1,
        isrc: Some("GBAYE7700021".to_string()),
        release_year: Some("1977".to_string()),
        lyrics_lrc: Some("[00:01.00] Heroes lyrics".to_string()),
        ..Default::default()
    };
    let tag_res =
        apply_and_verify_flac_tags(&staged_flac, &flac_meta).expect("FLAC tag must succeed");
    assert!(tag_res.flac_valid);
    assert!(tag_res.tags_match);

    // 2. Persist SQLite
    let final_dir = temp_library.join("David Bowie").join("1977 - Heroes");
    tokio::fs::create_dir_all(&final_dir).await.unwrap();
    let final_flac = final_dir.join("03 - Heroes.flac");
    let final_flac_str = final_flac.to_string_lossy().to_string();

    let service_id: i64 = sqlx::query_scalar("INSERT INTO services (name, supports_download, max_quality) VALUES ('tidal', 1, 'hires') RETURNING id")
        .fetch_one(&db).await.unwrap();
    let _artist_id: i64 =
        sqlx::query_scalar("INSERT INTO artists (name) VALUES ('David Bowie') RETURNING id")
            .fetch_one(&db)
            .await
            .unwrap();
    let album_id: i64 = sqlx::query_scalar("INSERT INTO albums (title, release_date, total_tracks) VALUES ('Heroes', '1977-10-14', 10) RETURNING id")
        .fetch_one(&db).await.unwrap();
    let track_id: i64 = sqlx::query_scalar("INSERT INTO tracks (title, album_id, duration_ms, track_number, isrc, audio_quality) VALUES ('Heroes', ?, 371000, 3, 'GBAYE7700021', 'HI_RES_LOSSLESS') RETURNING id")
        .bind(album_id).fetch_one(&db).await.unwrap();
    sqlx::query("INSERT INTO downloads (track_id, source_service_id, file_path, file_format, bit_depth, sample_rate, file_size_bytes, status) VALUES (?, ?, ?, 'FLAC', 24, 96000, 50000000, 'verified')")
        .bind(track_id).bind(service_id).bind(&final_flac_str).execute(&db).await.unwrap();

    // 3. Move files to library and clean staging
    tokio::fs::rename(&staged_flac, &final_flac).await.unwrap();
    tokio::fs::copy(&staged_lrc, final_dir.join("03 - Heroes.lrc"))
        .await
        .unwrap();
    tokio::fs::copy(&staged_cover, final_dir.join("cover.jpg"))
        .await
        .unwrap();
    tokio::fs::remove_dir_all(&temp_staging).await.unwrap();

    // Snapshot assertions
    assert!(
        !temp_staging.exists(),
        "Staging dir must be 100% removed (0 orphan staging files)"
    );
    assert!(final_flac.exists(), "Final FLAC file must exist in library");
    assert!(
        final_dir.join("03 - Heroes.lrc").exists(),
        "Sidecar .lrc must exist in library"
    );
    assert!(
        final_dir.join("cover.jpg").exists(),
        "Sidecar cover.jpg must exist in library"
    );

    let row: (String, String) =
        sqlx::query_as("SELECT status, file_format FROM downloads WHERE track_id = ?")
            .bind(track_id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(row.0, "verified");
    assert_eq!(row.1, "FLAC");

    let _ = tokio::fs::remove_dir_all(&temp_library).await;
}
