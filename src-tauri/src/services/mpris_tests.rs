//! #133 (P02) — capa MPRIS con estado simulado.
//!
//! No arranca D-Bus ni audio: construye el estado compartido del servicio,
//! publica transporte/pista/modos como lo hace el ticker y comprueba el
//! `Snapshot` que decide `PropertiesChanged` y los metadatos que se resuelven
//! desde la biblioteca. Las acciones de transporte se prueban en
//! `player_control_tests.rs` con el motor simulado.
#![cfg(any(target_os = "linux", target_os = "windows"))]

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::{lock_shared, MprisService, NowPlaying, PlaybackStatus, Shared, Snapshot};
use crate::commands::library::fetch_track_metadata;

fn test_service() -> MprisService {
    MprisService {
        shared: Arc::new(Mutex::new(Shared::default())),
        stop: Arc::new(AtomicBool::new(false)),
    }
}

fn snapshot(service: &MprisService) -> Snapshot {
    Snapshot::from(&*lock_shared(&service.shared))
}

async fn memory_pool() -> sqlx::SqlitePool {
    let pool = crate::db::test_migrated_memory_pool().await;
    pool
}

#[tokio::test]
async fn cambiar_de_pista_limpia_los_metadatos_anteriores() {
    let service = test_service();
    let app = tauri::test::mock_app();
    {
        let mut state = lock_shared(&service.shared);
        state.metadata.track_id = Some(1);
        state.metadata.title = Some("Anterior".to_string());
        state.metadata.artist = Some("Artista".to_string());
    }

    service.update_playback(
        app.handle(),
        PlaybackStatus::Playing,
        Duration::ZERO,
        Some(NowPlaying {
            track_id: 2,
            duration: Some(Duration::from_secs(10)),
        }),
    );

    let state = lock_shared(&service.shared);
    assert_eq!(state.metadata.track_id, Some(2));
    assert_eq!(
        state.metadata.title, None,
        "no se hereda el título anterior"
    );
    assert_eq!(state.metadata.artist, None);
    assert_eq!(state.metadata.duration_us, Some(10_000_000));
}

#[tokio::test]
async fn apply_track_metadata_rellena_la_pista_vigente_y_ignora_la_vieja() {
    let db = memory_pool().await;
    let track_id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, duration_ms) VALUES ('Canción', 123456) RETURNING id",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    let metadata = fetch_track_metadata(&db, track_id).await.unwrap();

    let service = test_service();
    {
        let mut state = lock_shared(&service.shared);
        state.metadata.track_id = Some(track_id);
    }
    service.apply_track_metadata(track_id, &metadata);
    {
        let state = lock_shared(&service.shared);
        assert_eq!(state.metadata.title.as_deref(), Some("Canción"));
        assert_eq!(state.metadata.duration_us, Some(123_456_000));
    }

    // Una consulta lenta de una pista ya sustituida no pisa la nueva.
    service.apply_track_metadata(track_id + 1, &metadata);
    let state = lock_shared(&service.shared);
    assert_eq!(state.metadata.track_id, Some(track_id));
    assert_eq!(state.metadata.title.as_deref(), Some("Canción"));
}

#[tokio::test]
async fn el_snapshot_solo_cambia_con_lo_que_mpris_publica() {
    let service = test_service();
    let before = snapshot(&service);

    service.update_playback(
        tauri::test::mock_app().handle(),
        PlaybackStatus::Paused,
        Duration::from_secs(3),
        None,
    );
    let paused = snapshot(&service);
    assert_ne!(before, paused, "PlaybackStatus viaja en el diff");

    // La posición NO entra en el snapshot: los clientes la consultan aparte.
    service.update_playback(
        tauri::test::mock_app().handle(),
        PlaybackStatus::Paused,
        Duration::from_secs(9),
        None,
    );
    assert_eq!(paused, snapshot(&service));

    service.update_modes(true, "all");
    assert_ne!(paused, snapshot(&service));
}

// ── #644 punto 4: MPRIS anuncia solo lo posible ──────────────────────────

use super::{queue_has_next, Capabilities};
use crate::commands::playback_queue::{PlaybackQueueEntryDto, PlaybackQueueSnapshot};

fn entry(id: &str, kind: &str) -> PlaybackQueueEntryDto {
    PlaybackQueueEntryDto {
        entry_id: id.to_string(),
        track_id: 1,
        service_id: None,
        service_track_id: None,
        kind: kind.to_string(),
        position: 0,
        promotion_error: None,
    }
}

fn queue(pending: usize, repeat: &str) -> PlaybackQueueSnapshot {
    PlaybackQueueSnapshot {
        pending: (0..pending)
            .map(|i| entry(&format!("p{i}"), "pending"))
            .collect(),
        history: Vec::new(),
        current: Some(entry("cur", "current")),
        position_sec: 0.0,
        shuffle: false,
        repeat: repeat.to_string(),
        volume: 1.0,
        muted: false,
    }
}

#[test]
fn sin_pista_cargada_no_se_anuncia_nada_aunque_la_cola_tenga_siguiente() {
    let service = test_service();
    service.apply_queue_navigation(true);

    assert_eq!(
        snapshot(&service).capabilities,
        Capabilities {
            can_play: false,
            can_pause: false,
            can_go_next: false,
            can_go_previous: false,
            can_seek: false,
        },
        "CanPlay/CanPause/CanGoNext/CanGoPrevious/CanSeek en false sin pista"
    );
}

#[tokio::test]
async fn con_pista_can_go_next_sigue_a_la_cola_y_el_resto_se_anuncia() {
    let service = test_service();
    let app = tauri::test::mock_app();
    service.update_playback(
        app.handle(),
        PlaybackStatus::Playing,
        Duration::ZERO,
        Some(NowPlaying {
            track_id: 7,
            duration: Some(Duration::from_secs(10)),
        }),
    );

    // Cola sin siguiente: se puede reproducir, pausar, volver y buscar, no saltar.
    service.apply_queue_navigation(false);
    let caps = snapshot(&service).capabilities;
    assert!(caps.can_play && caps.can_pause && caps.can_go_previous && caps.can_seek);
    assert!(
        !caps.can_go_next,
        "sin siguiente en la cola, Next no se anuncia"
    );

    service.apply_queue_navigation(true);
    assert!(snapshot(&service).capabilities.can_go_next);
}

#[tokio::test]
async fn el_cambio_de_capacidades_dispara_properties_changed() {
    let service = test_service();
    let app = tauri::test::mock_app();
    let sin_pista = snapshot(&service);

    service.update_playback(
        app.handle(),
        PlaybackStatus::Stopped,
        Duration::ZERO,
        Some(NowPlaying {
            track_id: 7,
            duration: None,
        }),
    );
    let con_pista = snapshot(&service);
    assert_ne!(sin_pista.capabilities, con_pista.capabilities);

    // Cargada la pista y con el mismo estado de transporte, solo cambia la
    // cola: el snapshot debe distinguirlo para emitir `CanGoNext`.
    service.apply_queue_navigation(true);
    assert_ne!(con_pista, snapshot(&service));

    // Al quedarse sin pista vuelve a todo-falso.
    service.update_playback(app.handle(), PlaybackStatus::Stopped, Duration::ZERO, None);
    assert_eq!(snapshot(&service).capabilities, Capabilities::default());
}

#[test]
fn can_go_next_coincide_con_lo_que_haria_un_next_manual() {
    assert!(queue_has_next(&queue(2, "off")), "hay pendientes");
    assert!(
        !queue_has_next(&queue(0, "off")),
        "cola agotada, repeat off"
    );
    assert!(
        !queue_has_next(&queue(0, "one")),
        "un next manual no repite la actual con repeat one"
    );
    assert!(
        queue_has_next(&queue(0, "all")),
        "repeat all reconstruye el ciclo"
    );
}

// ── Windows SMTC / souvlaki: mapeo de eventos multimedia a BackendAction ──

use super::{map_media_command, MediaCommand, SeekDir, DEFAULT_SEEK_STEP_US};
use crate::services::player_control::BackendAction;

#[test]
fn media_command_mapea_acciones_de_transporte_basicas() {
    assert_eq!(
        map_media_command(MediaCommand::Play, None),
        Some(BackendAction::Play)
    );
    assert_eq!(
        map_media_command(MediaCommand::Pause, None),
        Some(BackendAction::Pause)
    );
    assert_eq!(
        map_media_command(MediaCommand::Toggle, None),
        Some(BackendAction::PlayPause)
    );
    assert_eq!(
        map_media_command(MediaCommand::Stop, None),
        Some(BackendAction::Stop)
    );
    assert_eq!(
        map_media_command(MediaCommand::Next, None),
        Some(BackendAction::Next)
    );
    assert_eq!(
        map_media_command(MediaCommand::Previous, None),
        Some(BackendAction::Previous)
    );
}

#[test]
fn media_command_mapea_seek_relativo() {
    assert_eq!(
        map_media_command(MediaCommand::Seek(SeekDir::Forward), Some(42)),
        Some(BackendAction::SeekByMicros(DEFAULT_SEEK_STEP_US))
    );
    assert_eq!(
        map_media_command(MediaCommand::Seek(SeekDir::Backward), Some(42)),
        Some(BackendAction::SeekByMicros(-DEFAULT_SEEK_STEP_US))
    );
    assert_eq!(
        map_media_command(
            MediaCommand::SeekBy(SeekDir::Forward, Duration::from_secs(15)),
            Some(42),
        ),
        Some(BackendAction::SeekByMicros(15_000_000))
    );
    assert_eq!(
        map_media_command(
            MediaCommand::SeekBy(SeekDir::Backward, Duration::from_millis(2500)),
            Some(42),
        ),
        Some(BackendAction::SeekByMicros(-2_500_000))
    );
}

#[test]
fn media_command_set_position_requiere_pista_cargada() {
    assert_eq!(
        map_media_command(MediaCommand::SetPosition(Duration::from_secs(30)), None),
        None,
        "sin pista cargada SetPosition se ignora"
    );
    assert_eq!(
        map_media_command(
            MediaCommand::SetPosition(Duration::from_millis(12_345)),
            Some(99),
        ),
        Some(BackendAction::SetPositionMicros {
            track_id: 99,
            position_us: 12_345_000,
        })
    );
}

/// Carpeta de álbum absoluta en la plataforma del test, con espacio y tilde.
#[cfg(windows)]
const ALBUM_DIR: &str = r"C:\Mi música\Album";
#[cfg(not(windows))]
const ALBUM_DIR: &str = "/Mi música/Album";

#[test]
fn smtc_receives_the_native_path_of_a_local_cover() {
    let cover = std::path::Path::new(ALBUM_DIR).join("cover.jpg");
    let url = reqwest::Url::from_file_path(&cover).unwrap().to_string();
    assert!(url.contains("%20"), "{url}");

    assert_eq!(
        super::smtc_cover_url(&url),
        format!("file://{}", cover.display())
    );
    let remote = "https://cdn.example/a%20b.jpg";
    assert_eq!(super::smtc_cover_url(remote), remote);
}

#[test]
fn resolve_static_art_url_prefers_static_cover_and_never_emits_animated_webp() {
    let mut meta = crate::commands::library::TrackMetadata {
        track_id: 1,
        title: "Song".to_string(),
        artist_name: Some("Artist".to_string()),
        artist_id: Some(1),
        album_name: Some("Album".to_string()),
        album_id: Some(1),
        duration_ms: Some(180_000),
        track_number: Some(1),
        disc_number: Some(1),
        isrc: None,
        explicit: None,
        genre: None,
        bpm: None,
        musical_key: None,
        release_year: None,
        musicbrainz_id: None,
        cover_art_url: None,
        file_path: None,
        imported_from: None,
        downloaded_from: None,
        tempo_confidence: None,
        tempo_source: None,
        display_title: None,
        source_title: None,
        file_disambiguator: None,
        album_artist: None,
        label: None,
        upc: None,
        release_date: None,
        total_tracks: None,
        total_discs: None,
        album_musicbrainz_id: None,
        musicbrainz_release_id: None,
        file_format: None,
        file_size_bytes: None,
        bit_depth: None,
        sample_rate: None,
        downloaded_at: None,
        animated_cover_path: Some(format!("{ALBUM_DIR}/cover.webp")),
        hd_cover_path: Some(format!("{ALBUM_DIR}/cover.jpg")),
        booklet_path: None,
        is_favorite: false,
        sources: None,
    };

    // Offline track without remote cover_art_url falls back to static file:// cover.jpg.
    let local_url = super::resolve_static_art_url(&meta).expect("must resolve static local file");
    assert!(local_url.starts_with("file://"));
    assert!(local_url.ends_with("/Mi%20m%C3%BAsica/Album/cover.jpg"));

    // Animated .webp URLs are ignored in favour of static local cover.
    meta.cover_art_url = Some("https://cdn.example/cover.webp".to_string());
    let fallback_url = super::resolve_static_art_url(&meta).unwrap();
    assert!(fallback_url.ends_with("/Mi%20m%C3%BAsica/Album/cover.jpg"));

    // Static HTTPS cover URL is preferred when present.
    meta.cover_art_url = Some("https://cdn.example/cover.jpg".to_string());
    assert_eq!(
        super::resolve_static_art_url(&meta).as_deref(),
        Some("https://cdn.example/cover.jpg")
    );
}
